//! Chapter 15's touch boards.
//!
//! - `sampler`: when to read a controller (on its interrupt line, or on a timer),
//!   and its points in display coordinates, the same for every board.
//! - One module per board, each with a `Parts` struct, a macro that fills it from
//!   esp-hal's peripherals, and a `start` function that brings up the display and
//!   the touch controller together: `lcd4b` (S3, GT911, polled), `amoled18` (S3,
//!   CST820, interrupt) and `mosaico` (S31, CST9220, interrupt). The programs pick
//!   one per chip and are otherwise the same. `amoled175` (S3, CST9217, interrupt)
//!   starts the touch alone, for the program that follows two fingers.
//! - `screen`: the CO5300 panels as a screen to show whole pictures on, or to draw
//!   small areas of.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

#[cfg(feature = "s3")]
pub mod amoled175;
#[cfg(feature = "s3")]
pub mod amoled18;
#[cfg(feature = "s3")]
pub mod lcd4b;
#[cfg(feature = "s31")]
pub mod mosaico;
pub mod sampler;
pub mod screen;

use core::fmt;

/// The touch controller's errors on esp-hal's I²C driver.
pub type TouchError = ch15_touch_logic::Error<esp_hal::i2c::master::Error>;

// ANCHOR: error
/// What can go wrong while a board starts: its display or its touch controller.
#[derive(Debug)]
pub enum Error {
    Display(ch14_large_panels::Error),
    Touch(TouchError),
    /// A driver refused its settings.
    Config,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Display(error) => write!(f, "display: {error}"),
            Error::Touch(error) => write!(f, "touch: {error}"),
            Error::Config => f.write_str("a driver refused its settings"),
        }
    }
}

impl core::error::Error for Error {}

impl From<ch14_large_panels::Error> for Error {
    fn from(error: ch14_large_panels::Error) -> Self {
        Error::Display(error)
    }
}

impl From<TouchError> for Error {
    fn from(error: TouchError) -> Self {
        Error::Touch(error)
    }
}

impl From<esp_hal::i2c::master::Error> for Error {
    fn from(error: esp_hal::i2c::master::Error) -> Self {
        Error::Touch(error.into())
    }
}
// ANCHOR_END: error

/// What a board's touch controller is, for the console.
#[derive(Clone, Copy, Debug)]
pub struct About {
    pub chip: &'static str,
    pub firmware: u32,
    pub resolution: (u16, u16),
    /// How the program learns of new reports.
    pub wake: &'static str,
}

impl fmt::Display for About {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (width, height) = self.resolution;
        write!(
            f,
            "{} (firmware {:#x}), {width} × {height}, {}",
            self.chip, self.firmware, self.wake
        )
    }
}
