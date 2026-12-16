//! The events of the Lab Monitor's log: what happened, on which boot and when.
//!
//! Uptime starts again at every boot, so an event carries the boot's number
//! too: the pair orders the log across resets without a wall clock.

use core::fmt;

use serde::{Deserialize, Serialize};

use crate::Centi;

/// Why the chip started, as far as the log cares. Chapter 23 reads the reason
/// from the chip; the names of esp-hal's reasons differ between the S3 and the
/// S31, so the firmware maps them to these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResetKind {
    PowerOn,
    Software,
    Watchdog,
    BrownOut,
    Other,
}

// ANCHOR: event
/// Something worth keeping across a power cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// The firmware started.
    Boot(ResetKind),
    /// The temperature crossed an alarm threshold (hundredths of a degree).
    AlarmRaised(i16),
    /// The temperature is back between the thresholds.
    AlarmCleared,
    /// New settings were saved.
    SettingsSaved,
    /// The network was lost, or came back.
    LinkLost,
    LinkBack,
}

/// An event with the boot it happened in and the uptime it happened at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamped {
    pub boot: u32,
    pub uptime_ms: u32,
    pub event: Event,
}
// ANCHOR_END: event

/// The longest stamped event, in bytes: two varints of up to five bytes, a
/// variant index and an `i16` varint.
pub const STAMPED_LEN: usize = 16;

impl Stamped {
    pub fn encode<'b>(
        &self,
        buf: &'b mut [u8; STAMPED_LEN],
    ) -> postcard::Result<&'b [u8]> {
        postcard::to_slice(self, buf).map(|bytes| &*bytes)
    }

    pub fn decode(bytes: &[u8]) -> postcard::Result<Self> {
        postcard::from_bytes(bytes)
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boot(kind) => write!(f, "boot ({kind:?})"),
            Self::AlarmRaised(centi) => write!(f, "alarm at {} C", Centi::from(*centi)),
            Self::AlarmCleared => f.write_str("alarm cleared"),
            Self::SettingsSaved => f.write_str("settings saved"),
            Self::LinkLost => f.write_str("network lost"),
            Self::LinkBack => f.write_str("network back"),
        }
    }
}

impl fmt::Display for Stamped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Hundredths of a second, shown as seconds with two decimals.
        let seconds = i32::try_from(self.uptime_ms / 10).map_or(Centi(i32::MAX), Centi);
        write!(f, "boot {} at {seconds} s: {}", self.boot, self.event)
    }
}

#[cfg(test)]
mod tests {
    use std::string::ToString;

    use super::*;

    #[test]
    fn the_longest_event_fits() {
        let stamped = Stamped {
            boot: u32::MAX,
            uptime_ms: u32::MAX,
            event: Event::AlarmRaised(i16::MIN),
        };
        let mut buf = [0; STAMPED_LEN];
        let bytes = stamped.encode(&mut buf).unwrap();
        assert_eq!(Stamped::decode(bytes).unwrap(), stamped);
    }

    #[test]
    fn an_event_reads_as_a_log_line() {
        let stamped = Stamped {
            boot: 3,
            uptime_ms: 1250,
            event: Event::AlarmRaised(3150),
        };
        assert_eq!(stamped.to_string(), "boot 3 at 1.25 s: alarm at 31.50 C");
    }
}
