//! Chapter 14's panels.
//!
//! - `co5300`: one driver for the CO5300 QSPI AMOLED, the same code on both chips.
//! - `board`: how each board wires its panel. The ESP32-S3's
//!   `waveshare-amoled18-v2` and the ESP32-S31's ESP-Mosaico each have an `amoled`
//!   function that builds the SPI bus and hands it to the driver; on the S3, the
//!   `waveshare-lcd4b`'s RGB panel takes the pins of `Lcd4bParts`.
//! - `rgb` (S3 only): the ST7701S's init through the TCA9554, LCD_CAM in DPI mode,
//!   and two scanouts: straight from a PSRAM framebuffer, or through bounce buffers
//!   that an interrupt refills.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

pub mod board;
pub mod co5300;
#[cfg(feature = "s3")]
pub mod rgb;

use core::fmt;
use embedded_graphics::primitives::Rectangle;
use esp_hal::dma::{DmaBufError, DmaError};

// ANCHOR: error
/// What can go wrong between a program and its panel.
#[derive(Debug)]
pub enum Error {
    /// The SPI driver failed, DMA errors included.
    Spi(esp_hal::spi::Error),
    /// The I²C bus to the I/O expander failed.
    I2c(esp_hal::i2c::master::Error),
    /// The DMA refused a transfer.
    Dma(DmaError),
    /// Memory that a DMA engine cannot use: in the wrong region, or misaligned.
    Buffer(DmaBufError),
    /// The area is not on the panel.
    Area(Rectangle),
    /// A driver refused its settings (at start-up).
    Config,
    /// A transfer was dropped before it ended, and took the bus with it.
    Lost,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Spi(error) => write!(f, "SPI: {error:?}"),
            Error::I2c(error) => write!(f, "I²C: {error}"),
            Error::Dma(error) => write!(f, "DMA: {error:?}"),
            Error::Buffer(error) => write!(f, "DMA buffer: {error:?}"),
            Error::Area(area) => write!(
                f,
                "{} × {} at ({}, {}) is not on the panel",
                area.size.width, area.size.height, area.top_left.x, area.top_left.y
            ),
            Error::Config => f.write_str("a driver refused its settings"),
            Error::Lost => f.write_str("a transfer was dropped and the bus with it"),
        }
    }
}

impl core::error::Error for Error {}

impl From<esp_hal::spi::Error> for Error {
    fn from(error: esp_hal::spi::Error) -> Self {
        Error::Spi(error)
    }
}

impl From<esp_hal::i2c::master::Error> for Error {
    fn from(error: esp_hal::i2c::master::Error) -> Self {
        Error::I2c(error)
    }
}

impl From<DmaError> for Error {
    fn from(error: DmaError) -> Self {
        Error::Dma(error)
    }
}

impl From<DmaBufError> for Error {
    fn from(error: DmaBufError) -> Self {
        Error::Buffer(error)
    }
}
// ANCHOR_END: error
