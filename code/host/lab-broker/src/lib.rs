//! Chapter 19's MQTT broker: small enough to read, and single-threaded, so
//! that the emulator's tests can run it in emulated time. `main.rs` serves it
//! on a real port for the firmware in esp32sim, or a board, to connect to.

mod broker;
mod packet;

pub use broker::{Broker, Connection, Message};
