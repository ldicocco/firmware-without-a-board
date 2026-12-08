//! What keeps the Lab Monitor going without anyone at its side (Chapter 23):
//!
//! - `kept`: the boot history and the crash record, in RTC memory that a
//!   reset keeps, and esp-backtrace's hooks that write the record and restart
//!   the chip after a panic.
//! - `watchdog`: heartbeats from the tasks, and the supervisor that feeds the
//!   RTC watchdog only while every task reports.
//! - `ota`: the OTA slots: what a boot does about an update on trial, and an
//!   update written into the other slot as it downloads.
//! - `updater`: the program that runs all of it, in three builds.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

pub mod kept;
pub mod ota;
pub mod updater;
pub mod watchdog;

/// Where updates come from. Each can be set from the environment of the
/// build, as Chapter 18's network settings can; the defaults match the book's
/// emulated runs, where the test serves the file.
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

    /// The update server, by name.
    pub const SERVER: &str = or_default!(option_env!("LAB_UPDATE_SERVER"), "localhost");
    /// Its port, for plain HTTP: the image carries its own SHA-256, which says
    /// that the bytes arrived whole, not who sent them (see the chapter).
    pub const PORT: u16 = 8080;
    /// The image's path on the server.
    pub const PATH: &str = "/firmware/ch23-robust.bin";
}
