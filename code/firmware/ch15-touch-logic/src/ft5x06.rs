//! FocalTech's FT5x06 family, a common controller on panels sold for hobby boards
//! and the one on esp32sim's `custom` board: 8-bit registers, a point count at
//! 0x02 (TD_STATUS), and six bytes a point from 0x03, up to five points. The
//! registers are those Espressif's `esp_lcd_touch_ft5x06` driver reads and
//! esp32sim's model answers.

use embedded_hal_async::i2c::I2c;

use crate::{Error, MAX_POINTS, TouchController, TouchPoint, Touches, collect};

/// The FT5x06's address. Some modules strap it elsewhere, up to 0x3E.
pub const ADDRESS: u8 = 0x38;

// ANCHOR: registers
/// TD_STATUS: the number of points, in bits 3 to 0. The records follow.
const TD_STATUS: u8 = 0x02;
/// ID_G_CIPHER: which chip of the family.
const CHIP: u8 = 0xa3;
/// ID_G_FT5201ID: the vendor, 0x11 for FocalTech.
const VENDOR: u8 = 0xa8;
pub const FOCALTECH: u8 = 0x11;
/// Each point: event and x, x, ID and y, y, weight, area.
const RECORD_BYTES: usize = 6;
/// The event in bits 7 and 6 of a record's first byte: 1 is "lift up", 3 is "no
/// event"; 0 ("press down") and 2 ("contact") are a finger on the glass.
const LIFT_UP: u8 = 1;
const NO_EVENT: u8 = 3;
// ANCHOR_END: registers

/// An FT5x06 on an I²C bus. The controller reports in the panel's resolution,
/// which the board knows.
pub struct Ft5x06<I2C> {
    i2c: I2C,
    address: u8,
    resolution: (u16, u16),
    chip: u8,
}

impl<I2C: I2c> Ft5x06<I2C> {
    /// Checks the vendor ID at `address` and reads which chip of the family it is.
    pub async fn new(
        i2c: I2C,
        address: u8,
        resolution: (u16, u16),
    ) -> Result<Self, Error<I2C::Error>> {
        let mut ft5x06 = Self {
            i2c,
            address,
            resolution,
            chip: 0,
        };
        let vendor = ft5x06.register(VENDOR).await?;
        if vendor != FOCALTECH {
            return Err(Error::WrongChip {
                expected: "FocalTech controller",
                found: u32::from(vendor),
            });
        }
        ft5x06.chip = ft5x06.register(CHIP).await?;
        Ok(ft5x06)
    }

    /// The chip ID: 0x55 for an FT5x06.
    pub fn chip(&self) -> u8 {
        self.chip
    }

    /// Ends the driver and gives the bus back.
    pub fn release(self) -> I2C {
        self.i2c
    }

    async fn register(&mut self, register: u8) -> Result<u8, Error<I2C::Error>> {
        let mut value = [0];
        self.i2c
            .write_read(self.address, &[register], &mut value)
            .await?;
        Ok(value[0])
    }
}

// ANCHOR: record
/// Decodes one record, or `None` for a finger that lifted or an empty slot.
fn decode(
    &[event_x, x_low, id_y, y_low, _weight, _area]: &[u8; RECORD_BYTES],
) -> Option<TouchPoint> {
    let event = event_x >> 6;
    (event != LIFT_UP && event != NO_EVENT).then(|| TouchPoint {
        id: id_y >> 4,
        x: u16::from(event_x & 0x0f) << 8 | u16::from(x_low),
        y: u16::from(id_y & 0x0f) << 8 | u16::from(y_low),
    })
}
// ANCHOR_END: record

impl<I2C: I2c> TouchController for Ft5x06<I2C> {
    type BusError = I2C::Error;

    /// Reads TD_STATUS and all five records in one transaction.
    async fn read(&mut self) -> Result<Touches, Error<I2C::Error>> {
        let mut report = [0; 1 + MAX_POINTS * RECORD_BYTES];
        self.i2c
            .write_read(self.address, &[TD_STATUS], &mut report)
            .await?;
        let [status, records @ ..] = report;
        let count = usize::from(status & 0x0f);
        if count > MAX_POINTS {
            return Err(Error::BadReport);
        }
        let (records, _) = records.as_chunks::<RECORD_BYTES>();
        Ok(collect(records.iter().take(count).filter_map(decode)))
    }

    fn resolution(&self) -> (u16, u16) {
        self.resolution
    }
}
