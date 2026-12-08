//! The Lab Monitor's drivers (Chapter 25), generic over embedded-hal-async so
//! that they build for both chips and for the host's tests:
//!
//! - `sensors`: Chapter 24's five sensors as one sensor board, each found or
//!   missing at start-up.
//! - `es8311`: the Waveshare board's audio codec, brought up for the alarm's
//!   tone.
//! - `mpu6500`: the accelerometer that says whether the bench is level.

#![no_std]

pub mod es8311;
pub mod mpu6500;
pub mod sensors;

pub use es8311::Es8311;
pub use mpu6500::Mpu6500;
pub use sensors::{Found, SensorBoard};
