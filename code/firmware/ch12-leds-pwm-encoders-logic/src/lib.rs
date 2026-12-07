//! The Lab Monitor's lights, knob and buzzer, without the chip: colors and how bright
//! they look, the bit streams a WS2812 chain takes (as RMT pulses or as SPI bytes),
//! encoder counts turned into detents, the pages the knob selects, what the status
//! ring shows, and the motor's patterns (Chapter 12).
//!
//! Nothing here touches a peripheral, so it builds for the host and for both chips,
//! and `cargo test -p ch12-leds-pwm-encoders-logic` checks it on your computer.

#![cfg_attr(not(test), no_std)]

mod color;
mod encoder;
mod haptics;
pub mod spi_ws2812;
mod status;
pub mod ws2812;

pub use color::{Lightness, Rgb};
pub use encoder::Detents;
pub use haptics::{Buzz, Event};
pub use status::{KNOB_CHAIN_POSITIONS, Page, RING_LEDS, Status, in_chain_order, ring};
