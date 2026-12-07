//! The BMI270's accelerometer, from Bosch's datasheet (BST-BMI270-DS000, section 5,
//! "Register description").

use crate::Error;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::i2c::I2c;

/// With SDO high, as on the ESP-Mosaico; 0x68 with SDO low.
pub const ADDRESS: u8 = 0x69;
const CHIP_ID: u8 = 0x24;

/// The registers this driver uses.
mod register {
    pub const CHIP_ID: u8 = 0x00;
    /// ACC_X, ACC_Y and ACC_Z, little-endian, from here on.
    pub const ACC_DATA: u8 = 0x0c;
    pub const ACC_RANGE: u8 = 0x41;
    pub const PWR_CONF: u8 = 0x7c;
    pub const PWR_CTRL: u8 = 0x7d;
}

/// An acceleration in g on each of the sensor's axes. At rest it is the
/// reaction to gravity: 1 g, pointing up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Acceleration {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub struct Bmi270<I2C> {
    i2c: I2C,
    address: u8,
    /// The scale of the configured range.
    lsb_per_g: f32,
}

impl<I2C: I2c> Bmi270<I2C> {
    /// Checks the chip ID and turns the accelerometer on, in its reset
    /// configuration: 100 Hz and ±8 g. Bosch's full initialization also
    /// uploads an 8 KiB configuration file for the sensor's features (step
    /// counting, gestures); this driver reads raw accelerations only.
    pub async fn new<D: DelayNs>(
        mut i2c: I2C,
        address: u8,
        delay: &mut D,
    ) -> Result<Self, Error<I2C::Error>> {
        let mut found = [0];
        i2c.write_read(address, &[register::CHIP_ID], &mut found)
            .await?;
        if found[0] != CHIP_ID {
            return Err(Error::WrongChip {
                expected: CHIP_ID,
                found: found[0],
            });
        }
        // Advanced power save off; the datasheet asks for 450 µs before the
        // next write.
        i2c.write(address, &[register::PWR_CONF, 0x00]).await?;
        delay.delay_us(450).await;
        // ACC_EN, bit 2.
        i2c.write(address, &[register::PWR_CTRL, 0b100]).await?;
        let mut range = [0];
        i2c.write_read(address, &[register::ACC_RANGE], &mut range)
            .await?;
        // ±2, ±4, ±8 or ±16 g over 16 bits: 16384 counts a g at ±2 g, half as
        // many at each wider range.
        let lsb_per_g = f32::from(16384_u16 >> (range[0] & 0b11));
        Ok(Self {
            i2c,
            address,
            lsb_per_g,
        })
    }

    pub async fn acceleration(&mut self) -> Result<Acceleration, Error<I2C::Error>> {
        let mut data = [0; 6];
        self.i2c
            .write_read(self.address, &[register::ACC_DATA], &mut data)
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
