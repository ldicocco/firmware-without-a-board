//! The BMM150 magnetometer, from Bosch's datasheet (BST-BMM150-DS001, section 5,
//! "Register map") and the compensation of Bosch's BMM150 Sensor API
//! (`bmm150.c`, the floating-point `compensate_x`, `compensate_y` and
//! `compensate_z`).

use crate::Error;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::i2c::I2c;

/// The ESP-Mosaico's two BMM150s; the part answers from 0x10 to 0x13.
pub const MOSAICO_ADDRESSES: [u8; 2] = [0x11, 0x12];
const CHIP_ID: u8 = 0x32;

mod register {
    /// Readable only once the sensor is out of suspend.
    pub const CHIP_ID: u8 = 0x40;
    /// DATA_X, DATA_Y, DATA_Z and RHALL, little-endian, from here on.
    pub const DATA: u8 = 0x42;
    pub const POWER: u8 = 0x4b;
    pub const OP_MODE: u8 = 0x4c;
    /// The factory trim values, 0x5D to 0x71.
    pub const TRIM: u8 = 0x5d;
}

/// The raw values that mean an axis overflowed (the API's `BMM150_OVERFLOW_*`).
const OVERFLOW_XY: i16 = -4096;
const OVERFLOW_Z: i16 = -16384;

// ANCHOR: trim
/// Each part's factory calibration, which the compensation needs.
#[derive(Clone, Copy, Debug, Default)]
struct Trim {
    x1: i8,
    y1: i8,
    x2: i8,
    y2: i8,
    z1: u16,
    z2: i16,
    z3: i16,
    z4: i16,
    xy1: u8,
    xy2: i8,
    xyz1: u16,
}

impl From<[u8; 21]> for Trim {
    /// From the registers 0x5D to 0x71, read in one go.
    fn from(r: [u8; 21]) -> Self {
        let at = |register: u8| usize::from(register - register::TRIM);
        let u16_at =
            |register| u16::from_le_bytes([r[at(register)], r[at(register) + 1]]);
        let i16_at = |register| u16_at(register).cast_signed();
        Self {
            x1: r[at(0x5d)].cast_signed(),
            y1: r[at(0x5e)].cast_signed(),
            z4: i16_at(0x62),
            x2: r[at(0x64)].cast_signed(),
            y2: r[at(0x65)].cast_signed(),
            z2: i16_at(0x68),
            z1: u16_at(0x6a),
            // The top bit of 0x6D is not part of the value.
            xyz1: u16_at(0x6c) & 0x7fff,
            z3: i16_at(0x6e),
            xy2: r[at(0x70)].cast_signed(),
            xy1: r[at(0x71)],
        }
    }
}
// ANCHOR_END: trim

/// A magnetic field in µT on each of the sensor's axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MagneticField {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub struct Bmm150<I2C> {
    i2c: I2C,
    address: u8,
    trim: Trim,
}

impl<I2C: I2c> Bmm150<I2C> {
    /// Brings the sensor out of suspend, checks its chip ID, reads its trim
    /// values and starts measuring in normal mode, ten times a second.
    pub async fn new<D: DelayNs>(
        mut i2c: I2C,
        address: u8,
        delay: &mut D,
    ) -> Result<Self, Error<I2C::Error>> {
        // Power control bit; the datasheet gives the sensor 3 ms to start.
        i2c.write(address, &[register::POWER, 0x01]).await?;
        delay.delay_ms(3).await;
        let mut found = [0];
        i2c.write_read(address, &[register::CHIP_ID], &mut found)
            .await?;
        if found[0] != CHIP_ID {
            return Err(Error::WrongChip {
                expected: CHIP_ID,
                found: found[0],
            });
        }
        let mut trim = [0; 21];
        i2c.write_read(address, &[register::TRIM], &mut trim)
            .await?;
        // Normal mode (bits 2:1 zero) at the default 10 Hz.
        i2c.write(address, &[register::OP_MODE, 0x00]).await?;
        Ok(Self {
            i2c,
            address,
            trim: Trim::from(trim),
        })
    }

    // ANCHOR: field
    pub async fn field(&mut self) -> Result<MagneticField, Error<I2C::Error>> {
        let mut data = [0; 8];
        self.i2c
            .write_read(self.address, &[register::DATA], &mut data)
            .await?;
        let [x0, x1, y0, y1, z0, z1, r0, r1] = data;
        // X and Y are 13 bits, Z 15 bits and RHALL 14 bits, each in the top bits
        // of its pair of registers: shifting the signed value keeps the sign.
        let x = i16::from_le_bytes([x0, x1]) >> 3;
        let y = i16::from_le_bytes([y0, y1]) >> 3;
        let z = i16::from_le_bytes([z0, z1]) >> 1;
        let rhall = u16::from_le_bytes([r0, r1]) >> 2;
        let t = &self.trim;
        let field = MagneticField {
            x: compensate_xy(x, rhall, t.x1, t.x2, t).ok_or(Error::Overflow)?,
            y: compensate_xy(y, rhall, t.y1, t.y2, t).ok_or(Error::Overflow)?,
            z: compensate_z(z, rhall, t).ok_or(Error::Overflow)?,
        };
        Ok(field)
    }
    // ANCHOR_END: field
}

// ANCHOR: compensate
/// Bosch's `compensate_x` and `compensate_y`, which differ only in their trims.
fn compensate_xy(raw: i16, rhall: u16, d1: i8, d2: i8, t: &Trim) -> Option<f32> {
    if raw == OVERFLOW_XY || rhall == 0 || t.xyz1 == 0 {
        return None;
    }
    let r = f32::from(t.xyz1) * 16384.0 / f32::from(rhall) - 16384.0;
    let xy =
        f32::from(t.xy2) * (r * r / 268_435_456.0) + r * f32::from(t.xy1) / 16384.0;
    let scale = (xy + 256.0) * (f32::from(d2) + 160.0);
    Some((f32::from(raw) * scale / 8192.0 + f32::from(d1) * 8.0) / 16.0)
}

/// Bosch's `compensate_z`.
fn compensate_z(raw: i16, rhall: u16, t: &Trim) -> Option<f32> {
    if raw == OVERFLOW_Z || t.z1 == 0 || t.z2 == 0 || rhall == 0 || t.xyz1 == 0 {
        return None;
    }
    let offset = f32::from(raw) - f32::from(t.z4);
    let hall = f32::from(t.z3) * (f32::from(rhall) - f32::from(t.xyz1));
    let scale = f32::from(t.z2) + f32::from(t.z1) * f32::from(rhall) / 32768.0;
    Some((offset * 131_072.0 - hall) / (scale * 4.0) / 16.0)
}
// ANCHOR_END: compensate
