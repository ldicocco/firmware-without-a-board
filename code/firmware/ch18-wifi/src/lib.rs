//! Chapter 18's network, shared by its programs.
//!
//! - `settings`: the network to join and the collector to send to, fixed when
//!   the firmware is built (Chapter 21 moves them to flash).
//! - `link`: joining a network, the task that keeps the station on it, and the
//!   task that runs embassy-net's stack.
//! - `time`: the wall clock from one SNTP exchange.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

pub mod link;
pub mod time;

// ANCHOR: settings
/// What the firmware is built with. Each can be set from the environment of the
/// build, `LAB_SSID=workshop tools/fw.py ...`; the defaults match the book's
/// emulated runs.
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

    /// The network to join.
    pub const SSID: &str = or_default!(option_env!("LAB_SSID"), "lab");
    /// Its WPA2 passphrase; empty for an open network.
    pub const PASSPHRASE: &str =
        or_default!(option_env!("LAB_PASSPHRASE"), "lab-pass-2026");
    /// Where telemetry goes. In the emulator, 127.0.0.1 is your computer: the
    /// NAT dials what the firmware dials. On a real network, use the computer's
    /// address on that network.
    pub const COLLECTOR: &str =
        or_default!(option_env!("LAB_COLLECTOR"), "127.0.0.1:7878");
    /// The SNTP server, by name.
    pub const TIME_SERVER: &str =
        or_default!(option_env!("LAB_TIME_SERVER"), "pool.ntp.org");
}
// ANCHOR_END: settings
