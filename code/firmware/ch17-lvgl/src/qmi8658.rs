//! The QMI8658's accelerometer, on the Waveshare ESP32-S3-Touch-AMOLED-1.8: enough
//! of the six-axis IMU for a level. It reads raw accelerations, as Chapter 9's
//! BMI270 driver does, and returns the same type.

use ch09_i2c_drivers::Error;
use ch09_i2c_drivers::bmi270::Acceleration;
use embedded_hal_async::i2c::I2c;

// ANCHOR: registers
/// The address with its SA0 pin high, as the board wires it.
pub const ADDRESS: u8 = 0x6b;
const WHO_AM_I: u8 = 0x05;

mod register {
    pub const WHO_AM_I: u8 = 0x00;
    /// Serial interface: bit 6 makes multi-byte reads step through registers.
    pub const CTRL1: u8 = 0x02;
    /// Accelerometer: full scale in bits 6:4, output rate in bits 3:0.
    pub const CTRL2: u8 = 0x03;
    /// Which sensors run: bit 0 the accelerometer.
    pub const CTRL7: u8 = 0x08;
    /// X, Y and Z, low byte first.
    pub const AX_L: u8 = 0x35;
}

/// ±8 g, 250 samples a second.
const FULL_SCALE_8G: u8 = 0b010;
const RATE_250HZ: u8 = 0b0011;
// ANCHOR_END: registers

pub struct Qmi8658<I2C> {
    i2c: I2C,
    lsb_per_g: f32,
}

impl<I2C: I2c> Qmi8658<I2C> {
    // ANCHOR: new
    /// Checks the chip's identity, then turns the accelerometer on at ±8 g.
    pub async fn new(mut i2c: I2C) -> Result<Self, Error<I2C::Error>> {
        let mut found = [0];
        i2c.write_read(ADDRESS, &[register::WHO_AM_I], &mut found)
            .await?;
        if found[0] != WHO_AM_I {
            return Err(Error::WrongChip {
                expected: WHO_AM_I,
                found: found[0],
            });
        }
        i2c.write(ADDRESS, &[register::CTRL1, 1 << 6]).await?;
        let ctrl2 = FULL_SCALE_8G << 4 | RATE_250HZ;
        i2c.write(ADDRESS, &[register::CTRL2, ctrl2]).await?;
        i2c.write(ADDRESS, &[register::CTRL7, 1]).await?;
        Ok(Self {
            i2c,
            // 16384 counts a g at ±2 g, half as many at each wider range.
            lsb_per_g: f32::from(16384_u16 >> FULL_SCALE_8G),
        })
    }
    // ANCHOR_END: new

    pub async fn acceleration(&mut self) -> Result<Acceleration, Error<I2C::Error>> {
        let mut data = [0; 6];
        self.i2c
            .write_read(ADDRESS, &[register::AX_L], &mut data)
            .await?;
        let [x0, x1, y0, y1, z0, z1] = data;
        let g = |lsb, msb| f32::from(i16::from_le_bytes([lsb, msb])) / self.lsb_per_g;
        Ok(Acceleration {
            x: g(x0, x1),
            y: g(y0, y1),
            z: g(z0, z1),
        })
    }
}
