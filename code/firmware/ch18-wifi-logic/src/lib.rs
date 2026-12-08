//! The network without the chip (Chapter 18): SNTP's packets and the wall clock
//! they set, the connection's states and when to try again, and telemetry lines
//! with a backlog for the readings the collector has not taken yet.
//!
//! Nothing here names a chip, a HAL or a network stack, so `cargo test -p
//! ch18-wifi-logic` checks all of it on your computer.

#![cfg_attr(not(test), no_std)]

mod clock;
mod link;
pub mod sntp;
mod telemetry;

pub use clock::WallClock;
pub use link::{Backoff, JoinError, LinkState};
pub use sntp::{SntpError, UnixTime};
pub use telemetry::{Backlog, Line, Reading};
