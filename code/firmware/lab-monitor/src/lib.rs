//! The Lab Monitor (Chapter 25): one firmware for two boards. The board comes
//! from one feature: `s3` builds it for Waveshare's ESP32-S3-Touch-LCD-4B with
//! `bsp-lcd4b`, `s31` for Espressif's ESP-Mosaico with `bsp-mosaico`. Nothing
//! below this file asks which: the board is `bsp`, and what it has is data in
//! `bsp::BOARD`.
//!
//! - `app`: the start-up, and which task runs where.
//! - `lab`: the lab task: samples, alarms, commands, the status.
//! - `net`: Wi-Fi, the clock, and MQTT.
//! - `page`: the configuration page and its live view (Chapter 19).
//! - `update`: updates over the air, with the marker.
//! - `flash`: the flash's one owner, and the task that writes the log.
//! - `links`: the channels and signals between the tasks.
//! - `status`: what the network and the updater tell the status ring.
//! - `ble`: Bluetooth LE, with the `ble` feature (the S3 only).

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a board: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one board only");
#[cfg(all(feature = "ble", not(feature = "s3")))]
compile_error!("Bluetooth LE needs the S3: esp-radio has none for the S31");

extern crate alloc;

// ANCHOR: bsp
#[cfg(feature = "s3")]
pub use bsp_lcd4b as bsp;
#[cfg(feature = "s31")]
pub use bsp_mosaico as bsp;
// ANCHOR_END: bsp

pub mod app;
#[cfg(feature = "ble")]
pub mod ble;
pub mod flash;
pub mod lab;
pub mod links;
pub mod net;
pub mod page;
pub mod status;
pub mod update;

/// Where the device finds its servers. Each can be set from the environment
/// of the build, as Chapters 18, 19 and 23 do; the defaults match the book's
/// emulated runs, where the test serves them.
pub mod settings {
    /// Unwraps an `option_env!` in a constant, falling back to `default`.
    macro_rules! or_default {
        ($value:expr, $default:literal) => {
            match $value {
                Some(value) => value,
                None => $default,
            }
        };
    }

    /// The update server, by name, its port and the image's path.
    pub const SERVER: &str = or_default!(option_env!("LAB_UPDATE_SERVER"), "localhost");
    pub const PORT: u16 = 8080;
    pub const PATH: &str = "/firmware/lab-monitor.bin";
    /// The MQTT broker, by name, and its port.
    pub const BROKER: &str = or_default!(option_env!("LAB_BROKER"), "localhost");
    pub const MQTT_PORT: u16 = 1883;
    /// The device's name in its topics.
    pub const DEVICE: &str = or_default!(option_env!("LAB_DEVICE"), "bench-3");
}
