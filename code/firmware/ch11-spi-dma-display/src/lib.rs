//! Chapter 11's panels, one per chip, behind the same few methods: `size`, `clear`,
//! `draw` (into a canvas that then goes to the panel in one window) and `traffic`.
//!
//! - ESP32-S3, `custom` board: an ILI9341 on SPI2 with DMA, through `embedded-hal-bus`
//!   and `mipidsi` (`ili9341.rs`).
//! - ESP32-S31, ESP-Mosaico: the CO5300 round AMOLED on SPI2 in quad mode with DMA,
//!   through a small driver of the book's own (`co5300.rs`).
//!
//! The programs in `src/bin/` pick the panel the chip's feature selects and never
//! name its type.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

#[cfg(feature = "s31")]
mod co5300;
#[cfg(feature = "s3")]
mod ili9341;

#[cfg(feature = "s31")]
pub use co5300::{Panel, PanelParts};
#[cfg(feature = "s3")]
pub use ili9341::{Ili9341, Panel, PanelParts};

use core::fmt;
use embedded_graphics::primitives::Rectangle;

/// Bytes for the largest area the programs draw at once: a 220 × 70 tile, two bytes
/// a pixel. One SPI DMA transfer moves at most 32,736 bytes, so a tile is one transfer.
pub const PIXEL_BUFFER: usize = 220 * 70 * 2;

// ANCHOR: error
/// What can go wrong between the program and its panel.
#[derive(Debug)]
pub enum Error {
    /// The SPI driver failed, DMA errors included.
    Spi(esp_hal::spi::Error),
    /// The area is not on the panel, or larger than the pixel buffer.
    Area(Rectangle),
    /// The panel driver refused the panel's settings (`mipidsi`, at start-up).
    Config,
    /// A transfer was dropped before it ended, and took the bus with it: the panel
    /// is no longer usable.
    Lost,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Spi(error) => write!(f, "SPI: {error:?}"),
            Error::Area(area) => write!(
                f,
                "{} × {} at ({}, {}) does not fit",
                area.size.width, area.size.height, area.top_left.x, area.top_left.y
            ),
            Error::Config => f.write_str("the panel driver refused its settings"),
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
// ANCHOR_END: error
