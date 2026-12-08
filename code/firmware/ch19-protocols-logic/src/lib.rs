//! The protocols without the chip (Chapter 19): one report in three encodings,
//! the settings the network may change, the lab's profile, the MQTT topics,
//! and RFC 6455's handshake and frames.
//!
//! Nothing here names a chip, a HAL or a network stack, so `cargo test -p
//! ch19-protocols-logic` checks all of it on your computer.

#![cfg_attr(not(test), no_std)]

mod profile;
mod report;
pub mod settings;
mod topics;
pub mod websocket;

pub use profile::Profile;
pub use report::Report;
pub use settings::{CommandError, Settings, SettingsForm};
pub use topics::{Topic, Topics};
