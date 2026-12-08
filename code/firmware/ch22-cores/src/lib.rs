//! Chapter 22's shared pieces: the time in microseconds, which the logic
//! crate's types take, and a meter that measures how busy an executor is.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

pub mod meter;

pub use meter::{LoadCell, Meter};

/// Microseconds since the chip started.
#[must_use]
pub fn now_us() -> u64 {
    embassy_time::Instant::now().as_micros()
}
