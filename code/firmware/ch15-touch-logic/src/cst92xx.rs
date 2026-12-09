//! Hynitron's CST92xx family: the CST9220 on the ESP-Mosaico and the CST9217 on
//! Waveshare's ESP32-S3-Touch-AMOLED-1.75. Both have 16-bit registers and
//! commands, an identity block in an "info" mode, and a report of five-byte
//! records with a count and a marker byte, which the host acknowledges. The
//! layout is the one Espressif's `esp_lcd_touch_cst9220` driver and SensorLib's
//! `TouchDrvCST92xx` read, as esp32sim's shared model documents it.

use core::fmt;

use embedded_hal_async::i2c::I2c;

use crate::{Error, MAX_POINTS, TouchController, TouchPoint, Touches, collect};

/// The address of every CST92xx.
pub const ADDRESS: u8 = 0x5a;

// ANCHOR: registers
/// Commands: two bytes written on their own.
const INFO_MODE: [u8; 2] = [0xd1, 0x01];
const NORMAL_MODE: [u8; 2] = [0xd1, 0x09];
/// Project ID, chip ID (both little-endian) and a 32-bit firmware version.
const PROJECT_ID: [u8; 2] = [0xd2, 0x04];
/// The resolution: x then y, little-endian.
const RESOLUTION: [u8; 2] = [0xd1, 0xf8];
/// The report: the first record, the record count, the marker, then the other
/// records.
const REPORT: [u8; 2] = [0xd0, 0x00];
/// The host's acknowledgment: the report's address and the marker.
const ACK: [u8; 3] = [0xd0, 0x00, MARKER];
const MARKER: u8 = 0xab;
/// The low nibble of a record's first byte for a finger that is down.
const PRESSED: u8 = 0x06;
const RECORD_BYTES: usize = 5;
// ANCHOR_END: registers

// ANCHOR: chip
/// The members of the family the driver knows, by the chip ID they report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    /// 0x9217: Waveshare's 1.75-inch round AMOLED board.
    Cst9217,
    /// 0x9220: the ESP-Mosaico.
    Cst9220,
}

impl TryFrom<u16> for Chip {
    type Error = u16;

    fn try_from(id: u16) -> Result<Self, u16> {
        match id {
            0x9217 => Ok(Self::Cst9217),
            0x9220 => Ok(Self::Cst9220),
            other => Err(other),
        }
    }
}

impl Chip {
    /// The part's name, as its data sheet writes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Cst9217 => "CST9217",
            Self::Cst9220 => "CST9220",
        }
    }
}

impl fmt::Display for Chip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
// ANCHOR_END: chip

/// A CST92xx on an I²C bus.
pub struct Cst92xx<I2C> {
    i2c: I2C,
    chip: Chip,
    resolution: (u16, u16),
    firmware: u32,
}

impl<I2C: I2c> Cst92xx<I2C> {
    // ANCHOR: new
    /// Switches to info mode, reads the chip ID and the resolution, and goes back
    /// to normal mode, where the controller reports touches.
    pub async fn new(mut i2c: I2C) -> Result<Self, Error<I2C::Error>> {
        i2c.write(ADDRESS, &INFO_MODE).await?;
        let mut id = [0; 8];
        i2c.write_read(ADDRESS, &PROJECT_ID, &mut id).await?;
        let [_, _, chip_low, chip_high, firmware @ ..] = id;
        let chip = Chip::try_from(u16::from_le_bytes([chip_low, chip_high])).map_err(
            |found| Error::WrongChip {
                expected: "CST9217 or CST9220",
                found: u32::from(found),
            },
        )?;
        let mut resolution = [0; 4];
        i2c.write_read(ADDRESS, &RESOLUTION, &mut resolution)
            .await?;
        let [x_low, x_high, y_low, y_high] = resolution;
        i2c.write(ADDRESS, &NORMAL_MODE).await?;
        Ok(Self {
            i2c,
            chip,
            resolution: (
                u16::from_le_bytes([x_low, x_high]),
                u16::from_le_bytes([y_low, y_high]),
            ),
            firmware: u32::from_le_bytes(firmware),
        })
    }
    // ANCHOR_END: new

    /// Which member of the family answered.
    pub fn chip(&self) -> Chip {
        self.chip
    }

    /// The firmware version from the identity block.
    pub fn firmware(&self) -> u32 {
        self.firmware
    }

    /// Ends the driver and gives the bus back.
    pub fn release(self) -> I2C {
        self.i2c
    }
}

// ANCHOR: record
/// Decodes one record: the status and the ID in the first byte, then the high
/// eight bits of x and of y, then the low four bits of each in one byte. `None`
/// for a finger that is not down.
fn decode(
    &[status, x_high, y_high, low, _pressure]: &[u8; RECORD_BYTES],
) -> Option<TouchPoint> {
    (status & 0x0f == PRESSED).then(|| TouchPoint {
        id: status >> 4,
        x: u16::from(x_high) << 4 | u16::from(low >> 4),
        y: u16::from(y_high) << 4 | u16::from(low & 0x0f),
    })
}
// ANCHOR_END: record

// ANCHOR: read
impl<I2C: I2c> TouchController for Cst92xx<I2C> {
    type BusError = I2C::Error;

    /// Reads every record in one transaction and acknowledges the report.
    async fn read(&mut self) -> Result<Touches, Error<I2C::Error>> {
        let mut report = [0; 2 + MAX_POINTS * RECORD_BYTES];
        self.i2c.write_read(ADDRESS, &REPORT, &mut report).await?;
        self.i2c.write(ADDRESS, &ACK).await?;

        // The first record, the count and the marker, then the other records.
        let Some((first, [count, marker, others @ ..])) =
            report.split_first_chunk::<RECORD_BYTES>()
        else {
            return Err(Error::BadReport);
        };
        let count = usize::from(count & 0x7f);
        if *marker != MARKER || count > MAX_POINTS {
            return Err(Error::BadReport);
        }
        let (others, _) = others.as_chunks::<RECORD_BYTES>();
        let records = core::iter::once(first).chain(others).take(count);
        Ok(collect(records.filter_map(decode)))
    }

    fn resolution(&self) -> (u16, u16) {
        self.resolution
    }
}
// ANCHOR_END: read
