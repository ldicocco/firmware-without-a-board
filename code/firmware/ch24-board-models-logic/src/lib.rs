//! Chapter 24's chip-independent code, shared by the firmware and by the board
//! models on the host.
//!
//! - `wiring`: the Lab Monitor's sensor board and the two boards it plugs into:
//!   pins and I²C addresses, the one source of truth that the firmware and
//!   `code/host/lab-board` both read.
//! - `amg8833` and `tcs34725`: drivers for the thermal camera and the color
//!   sensor, generic over `embedded-hal-async`, like Chapter 9's.
//! - `heater`: the heater rig of the chapter's socket board: the TMP05 probe's
//!   pulses and an on-off thermostat.
//! - `max31855`: the thermocouple converter of the chapter's SPI board, generic
//!   over `embedded-hal-async`'s `SpiDevice`, and the frame its board model
//!   sends.

// On the host, the tests use the standard library.
#![cfg_attr(not(test), no_std)]

pub mod amg8833;
mod error;
pub mod heater;
pub mod max31855;
pub mod tcs34725;
pub mod wiring;

pub use error::Error;
