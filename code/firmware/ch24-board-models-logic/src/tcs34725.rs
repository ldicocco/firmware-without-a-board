//! A driver for ams' TCS34725, a light and color sensor, from its datasheet
//! (DS000390): the command byte of section 4.1 and the registers of section 4.

use core::fmt;

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::i2c::I2c;

use crate::Error;

/// The part's only address.
pub const ADDRESS: u8 = 0x29;

/// Every transaction starts with a command byte: bit 7 set, and with bit 5 the
/// register address increments after each byte.
const COMMAND: u8 = 0x80;
const AUTO_INCREMENT: u8 = 0x20;

const ENABLE: u8 = 0x00;
const ATIME: u8 = 0x01;
const CONTROL: u8 = 0x0f;
const ID: u8 = 0x12;
const STATUS: u8 = 0x13;
const CDATAL: u8 = 0x14;

/// ENABLE's bits: the oscillator (PON) and the color converter (AEN).
const PON: u8 = 0x01;
const AEN: u8 = 0x02;
/// STATUS: a whole integration has finished since the converter started.
const AVALID: u8 = 0x01;

/// What ID reads on the TCS34725 and on the TCS34727.
const IDS: [u8; 2] = [0x44, 0x4d];

/// ATIME = 256 - cycles: ten cycles of 2.4 ms, 24 ms per measurement.
const TEN_CYCLES: u8 = 0xf6;

// ANCHOR: rgbc
/// One measurement: the clear channel (all light) and the three colors, in
/// counts. Ten integration cycles at a gain of 1 count up to 10,240.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgbc {
    pub clear: u16,
    pub red: u16,
    pub green: u16,
    pub blue: u16,
}

impl fmt::Display for Rgbc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "clear {} red {} green {} blue {}",
            self.clear, self.red, self.green, self.blue
        )
    }
}
// ANCHOR_END: rgbc

/// A TCS34725 on an I²C bus.
pub struct Tcs34725<I2C> {
    i2c: I2C,
}

impl<I2C: I2c> Tcs34725<I2C> {
    pub fn new(i2c: I2C) -> Self {
        Self { i2c }
    }

    async fn write(
        &mut self,
        register: u8,
        value: u8,
    ) -> Result<(), Error<I2C::Error>> {
        self.i2c
            .write(ADDRESS, &[COMMAND | register, value])
            .await?;
        Ok(())
    }

    async fn read(&mut self, register: u8) -> Result<u8, Error<I2C::Error>> {
        let mut value = [0];
        self.i2c
            .write_read(ADDRESS, &[COMMAND | register], &mut value)
            .await?;
        Ok(value[0])
    }

    // ANCHOR: start
    /// Checks the part, sets 24 ms per measurement at a gain of 1, and starts
    /// the converter: the oscillator first, and the converter 2.4 ms later, as
    /// section 3 asks.
    pub async fn start(
        &mut self,
        delay: &mut impl DelayNs,
    ) -> Result<(), Error<I2C::Error>> {
        let id = self.read(ID).await?;
        if !IDS.contains(&id) {
            return Err(Error::WrongPart { found: id });
        }
        self.write(ATIME, TEN_CYCLES).await?;
        self.write(CONTROL, 0x00).await?;
        self.write(ENABLE, PON).await?;
        delay.delay_us(2_400).await;
        self.write(ENABLE, PON | AEN).await
    }
    // ANCHOR_END: start

    /// The last measurement, once one has finished.
    pub async fn rgbc(&mut self) -> Result<Rgbc, Error<I2C::Error>> {
        if self.read(STATUS).await? & AVALID == 0 {
            return Err(Error::NotReady);
        }
        let mut bytes = [0; 8];
        self.i2c
            .write_read(ADDRESS, &[COMMAND | AUTO_INCREMENT | CDATAL], &mut bytes)
            .await?;
        // Four channels of two bytes, low first.
        let [c0, c1, r0, r1, g0, g1, b0, b1] = bytes;
        Ok(Rgbc {
            clear: u16::from_le_bytes([c0, c1]),
            red: u16::from_le_bytes([r0, r1]),
            green: u16::from_le_bytes([g0, g1]),
            blue: u16::from_le_bytes([b0, b1]),
        })
    }

    /// Gives the bus back.
    pub fn release(self) -> I2C {
        self.i2c
    }
}
