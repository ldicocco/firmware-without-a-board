//! The chip-independent parts of Chapter 22: a frame clock that tells which
//! frames of a display loop woke late, the share of time an executor is busy,
//! and the elliptic-curve work of a TLS handshake without its network. Tested
//! on the host; the firmware feeds them `Instant`s in microseconds.

#![no_std]

pub mod frames;
pub mod handshake;
pub mod load;

pub use frames::{FrameClock, Report};
pub use handshake::Handshake;
pub use load::{Load, Share};
