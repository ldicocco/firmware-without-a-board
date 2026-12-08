//! The error of the chapter's two drivers.

use core::fmt;

use embedded_hal_async::i2c;

/// What can go wrong talking to the AMG8833 or the TCS34725.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// The bus failed: nothing answered at the address, the bus was lost.
    Bus(E),
    /// Something answered, but its identity register names another part.
    WrongPart { found: u8 },
    /// The sensor has no finished measurement yet.
    NotReady,
}

impl<E: i2c::Error> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(error) => write!(f, "I²C bus: {}", error.kind()),
            Self::WrongPart { found } => write!(f, "another part (ID {found:#04x})"),
            Self::NotReady => f.write_str("no measurement yet"),
        }
    }
}

impl<E: i2c::Error> core::error::Error for Error<E> {}

/// Lets `?` turn the bus's error into the driver's.
impl<E> From<E> for Error<E> {
    fn from(error: E) -> Self {
        Self::Bus(error)
    }
}
