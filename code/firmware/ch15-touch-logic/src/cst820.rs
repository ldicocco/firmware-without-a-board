//! Hynitron's CST820, the controller on the Waveshare ESP32-S3-Touch-AMOLED-1.8 V2:
//! one finger, 8-bit registers, and a report of five bytes from register 0x02. Its
//! registers are those of the CST816 family, which Waveshare's board support reads
//! and esp32sim's model answers.

use embedded_hal_async::i2c::I2c;

use crate::{Error, TouchController, TouchPoint, Touches};

/// The CST820's address.
pub const ADDRESS: u8 = 0x15;

// ANCHOR: registers
/// The number of fingers down, then x and y, each as a high nibble and a low byte.
const FINGERS: u8 = 0x02;
/// Chip ID, project ID and firmware version.
const CHIP_ID: u8 = 0xa7;
/// The chip ID a CST820 reports.
pub const CST820: u8 = 0xb7;
// ANCHOR_END: registers

/// A CST820 on an I²C bus. The controller does not report its resolution; the
/// board knows it.
pub struct Cst820<I2C> {
    i2c: I2C,
    resolution: (u16, u16),
    firmware: u8,
}

impl<I2C: I2c> Cst820<I2C> {
    /// Checks the chip ID. `resolution` is the panel's, which the controller
    /// reports in.
    pub async fn new(
        i2c: I2C,
        resolution: (u16, u16),
    ) -> Result<Self, Error<I2C::Error>> {
        let mut cst820 = Self {
            i2c,
            resolution,
            firmware: 0,
        };
        let mut id = [0; 3];
        cst820.i2c.write_read(ADDRESS, &[CHIP_ID], &mut id).await?;
        let [CST820, _project, firmware] = id else {
            return Err(Error::WrongChip {
                expected: "CST820",
                found: u32::from(id[0]),
            });
        };
        cst820.firmware = firmware;
        Ok(cst820)
    }

    /// The firmware version.
    pub fn firmware(&self) -> u8 {
        self.firmware
    }

    /// Ends the driver and gives the bus back.
    pub fn release(self) -> I2C {
        self.i2c
    }
}

// ANCHOR: read
impl<I2C: I2c> TouchController for Cst820<I2C> {
    type BusError = I2C::Error;

    async fn read(&mut self) -> Result<Touches, Error<I2C::Error>> {
        let mut report = [0; 5];
        self.i2c
            .write_read(ADDRESS, &[FINGERS], &mut report)
            .await?;
        let [fingers, x_high, x_low, y_high, y_low] = report;
        let mut touches = Touches::new();
        if fingers & 0x0f != 0 {
            let point = TouchPoint {
                // The touch ID shares a byte with y's high nibble.
                id: y_high >> 4,
                x: u16::from(x_high & 0x0f) << 8 | u16::from(x_low),
                y: u16::from(y_high & 0x0f) << 8 | u16::from(y_low),
            };
            touches.push(point).map_err(|_| Error::BadReport)?;
        }
        Ok(touches)
    }

    fn resolution(&self) -> (u16, u16) {
        self.resolution
    }
}
// ANCHOR_END: read
