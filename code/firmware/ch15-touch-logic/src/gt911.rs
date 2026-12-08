//! Goodix's GT911, the controller on the Waveshare ESP32-S3-Touch-LCD-4B: 16-bit
//! register addresses, a product ID, a configuration block that holds the
//! resolution, and a status byte the host must clear after each report. The
//! registers are those of Goodix's programming guide, as Linux's `goodix` driver
//! and esp32sim's model use them.

use embedded_hal_async::i2c::I2c;

use crate::{Error, MAX_POINTS, TouchController, TouchPoint, Touches, collect};

// ANCHOR: address
/// The GT911 takes one of two addresses, from the level of its INT pin while its
/// reset is released. esp32sim's `waveshare-lcd4b` answers at 0x14.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Address {
    /// INT low during reset: 0x5D.
    IntLow,
    /// INT high during reset: 0x14.
    IntHigh,
}

impl From<Address> for u8 {
    fn from(address: Address) -> Self {
        match address {
            Address::IntLow => 0x5d,
            Address::IntHigh => 0x14,
        }
    }
}
// ANCHOR_END: address

// ANCHOR: registers
/// Four ASCII bytes, "911" and a zero, then the firmware version, low byte first.
const PRODUCT_ID: u16 = 0x8140;
/// The configuration block's output resolution: x then y, low byte first.
const RESOLUTION: u16 = 0x8048;
/// Bit 7: a new report is ready. Bits 3 to 0: the number of points in it.
const STATUS: u16 = 0x814e;
/// The status's "buffer ready" bit.
const READY: u8 = 0x80;
/// The second point's record, right after the first's.
const SECOND_POINT: u16 = 0x8157;
/// Each point: track ID, x (2 bytes), y (2 bytes), size (2 bytes), reserved.
const POINT_BYTES: usize = 8;
// ANCHOR_END: registers

/// A GT911 on an I²C bus.
pub struct Gt911<I2C> {
    i2c: I2C,
    address: u8,
    resolution: (u16, u16),
    firmware: u16,
    /// The last report, for the polls that find no new one.
    last: Touches,
}

impl<I2C: I2c> Gt911<I2C> {
    // ANCHOR: new
    /// Checks the product ID at `address` and reads the resolution from the
    /// configuration block.
    pub async fn new(i2c: I2C, address: Address) -> Result<Self, Error<I2C::Error>> {
        let mut gt911 = Self {
            i2c,
            address: address.into(),
            resolution: (0, 0),
            firmware: 0,
            last: Touches::new(),
        };
        let mut id = [0; 6];
        gt911.read_registers(PRODUCT_ID, &mut id).await?;
        let [b'9', b'1', b'1', 0, low, high] = id else {
            let found = u32::from_le_bytes([id[0], id[1], id[2], id[3]]);
            return Err(Error::WrongChip {
                expected: "GT911",
                found,
            });
        };
        gt911.firmware = u16::from_le_bytes([low, high]);
        let mut resolution = [0; 4];
        gt911.read_registers(RESOLUTION, &mut resolution).await?;
        let [x_low, x_high, y_low, y_high] = resolution;
        gt911.resolution = (
            u16::from_le_bytes([x_low, x_high]),
            u16::from_le_bytes([y_low, y_high]),
        );
        Ok(gt911)
    }
    // ANCHOR_END: new

    /// The firmware version from the product ID block.
    pub fn firmware(&self) -> u16 {
        self.firmware
    }

    /// Ends the driver and gives the bus back.
    pub fn release(self) -> I2C {
        self.i2c
    }

    /// Reads `bytes.len()` registers from `register` on, in one transaction: the
    /// two address bytes go high byte first.
    async fn read_registers(
        &mut self,
        register: u16,
        bytes: &mut [u8],
    ) -> Result<(), Error<I2C::Error>> {
        self.i2c
            .write_read(self.address, &register.to_be_bytes(), bytes)
            .await?;
        Ok(())
    }

    async fn write_register(
        &mut self,
        register: u16,
        value: u8,
    ) -> Result<(), Error<I2C::Error>> {
        let [high, low] = register.to_be_bytes();
        self.i2c.write(self.address, &[high, low, value]).await?;
        Ok(())
    }
}

// ANCHOR: read
impl<I2C: I2c> TouchController for Gt911<I2C> {
    type BusError = I2C::Error;

    /// Reads the status and the first point in one transaction, the other points
    /// only if there are more, and then clears the status: until the host does,
    /// the GT911 keeps the report and writes no new one.
    async fn read(&mut self) -> Result<Touches, Error<I2C::Error>> {
        let mut records = [0; 1 + MAX_POINTS * POINT_BYTES];
        let (head, rest) = records.split_at_mut(1 + POINT_BYTES);
        self.read_registers(STATUS, head).await?;
        let status = head[0];
        if status & READY == 0 {
            // Nothing new since the last report: the fingers are where they were.
            return Ok(self.last.clone());
        }
        let count = usize::from(status & 0x0f);
        if count > MAX_POINTS {
            self.write_register(STATUS, 0).await?;
            return Err(Error::BadReport);
        }
        if let Some(more) = rest.get_mut(..count.saturating_sub(1) * POINT_BYTES)
            && !more.is_empty()
        {
            self.read_registers(SECOND_POINT, more).await?;
        }
        self.write_register(STATUS, 0).await?;

        let (records, _) = records[1..].as_chunks::<POINT_BYTES>();
        let points = records.iter().take(count);
        self.last =
            collect(
                points.map(|&[id, x_low, x_high, y_low, y_high, ..]| TouchPoint {
                    id,
                    x: u16::from_le_bytes([x_low, x_high]),
                    y: u16::from_le_bytes([y_low, y_high]),
                }),
            );
        Ok(self.last.clone())
    }

    fn resolution(&self) -> (u16, u16) {
        self.resolution
    }
}
// ANCHOR_END: read
