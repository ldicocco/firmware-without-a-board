//! Chapter 19's firmware, shared by its programs. Chapter 18's network (the
//! connection task, the stack's runner, SNTP) comes from `ch18-wifi`.
//!
//! - `lab`: the lab task, and the channels between it and the network.
//! - `settings`: the servers and the device's name, fixed when the firmware is
//!   built.
//! - `stack`: how deep the main stack has been, measured by painting it.
//! - `tls`: what embedded-tls asks of the chip: random numbers, the time, and
//!   the certificate it trusts.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

pub mod lab;
pub mod stack;
pub mod tls;

// ANCHOR: settings
/// What the firmware is built with, beside Chapter 18's network settings. Each
/// can be set from the build's environment; the defaults match the book's runs.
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

    /// The lab's server, by name: its profile over HTTP and HTTPS. In the
    /// emulator, `localhost` resolves on your computer, and the NAT dials it.
    pub const SERVER: &str = or_default!(option_env!("LAB_SERVER"), "localhost");
    /// The MQTT broker, by name.
    pub const BROKER: &str = or_default!(option_env!("LAB_BROKER"), "localhost");
    /// This device's name in the broker's topics: `lab/<DEVICE>/...`.
    pub const DEVICE: &str = or_default!(option_env!("LAB_DEVICE"), "bench-3");
    /// The ports: HTTP, HTTPS and MQTT, each above 1024 so that a server on
    /// your computer needs no administrator's rights.
    pub const HTTP_PORT: u16 = 8080;
    pub const HTTPS_PORT: u16 = 8443;
    pub const MQTT_PORT: u16 = 1883;
}
// ANCHOR_END: settings
