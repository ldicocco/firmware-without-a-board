//! The Lab Monitor's storage logic (Chapter 21): its settings and how they are
//! versioned and checked, the events of its log, the delay before a change is
//! saved, a CSV line for the SD card, and the functions that keep settings and
//! events in sequential-storage's map and queue. Nothing here knows the chip:
//! the store works on any NOR flash, which the host tests give it in RAM.

#![no_std]

#[cfg(test)]
extern crate std;

pub mod csv;
pub mod event;
pub mod save_delay;
pub mod settings;
pub mod store;

pub use event::{Event, ResetKind, Stamped};
pub use save_delay::SaveDelay;
pub use settings::{Field, Found, Loaded, Settings, SettingsV1};
pub use store::StoreError;

/// A value in hundredths, shown with two decimals: `2150` is `21.50`, `-5` is
/// `-0.05`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Centi(pub i32);

impl core::fmt::Display for Centi {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        write!(f, "{sign}{}.{:02}", abs / 100, abs % 100)
    }
}

impl From<i16> for Centi {
    fn from(value: i16) -> Self {
        Self(i32::from(value))
    }
}

impl From<u16> for Centi {
    fn from(value: u16) -> Self {
        Self(i32::from(value))
    }
}
