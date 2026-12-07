//! Two small drivers for the ESP-Mosaico's motion sensors, enough for Chapter 9's
//! program on the ESP32-S31: the BMI270's accelerometer and the BMM150's
//! magnetometer. Like the TMP102 driver, both are generic over
//! `embedded-hal-async`'s `I2c` trait. They read; they do not use the sensors'
//! interrupts, FIFOs or features.

#![no_std]

use core::fmt;
use embedded_hal_async::i2c;

pub mod bmi270;
pub mod bmm150;

/// The errors of both drivers.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// The bus failed.
    Bus(E),
    /// The device at the address is not the part the driver expects.
    WrongChip { expected: u8, found: u8 },
    /// The sensor saturated on an axis, or its data is not valid yet.
    Overflow,
}

impl<E: i2c::Error> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(error) => write!(f, "I²C bus: {}", error.kind()),
            Self::WrongChip { expected, found } => {
                write!(f, "chip ID {found:#04x}, not {expected:#04x}")
            }
            Self::Overflow => f.write_str("the measurement overflowed"),
        }
    }
}

impl<E: i2c::Error> core::error::Error for Error<E> {}

impl<E> From<E> for Error<E> {
    fn from(error: E) -> Self {
        Self::Bus(error)
    }
}
