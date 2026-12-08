//! Wall time as an offset from the time since boot.

use crate::UnixTime;

// ANCHOR: clock
/// The time of day, kept as the difference between Unix time and the chip's
/// uptime (Embassy's `Instant`, in microseconds). One SNTP answer sets it; the
/// chip's own timer keeps it going between answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WallClock {
    /// Unix time at uptime zero, in microseconds.
    boot: u64,
}

impl WallClock {
    /// The clock an SNTP exchange sets: the request left at uptime `sent`, the
    /// answer `server` arrived at `received`. The server read its clock somewhere
    /// in between; the middle is the best guess, off by at most half the round
    /// trip.
    pub fn from_exchange(server: UnixTime, sent: u64, received: u64) -> Self {
        let middle = sent + received.saturating_sub(sent) / 2;
        Self {
            boot: server.as_micros().saturating_sub(middle),
        }
    }

    /// Unix time at uptime `uptime`.
    pub const fn at(self, uptime: u64) -> UnixTime {
        UnixTime::from_micros(self.boot + uptime)
    }
}
// ANCHOR_END: clock

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_time_falls_in_the_middle_of_the_round_trip() {
        let server = UnixTime::from_secs(1_796_083_202);
        // Sent at 2.000 s of uptime, answered at 2.040 s.
        let clock = WallClock::from_exchange(server, 2_000_000, 2_040_000);
        assert_eq!(clock.at(2_020_000), server);
        assert_eq!(clock.at(5_020_000).as_secs(), 1_796_083_205);
    }

    #[test]
    fn an_answer_that_seems_to_come_first_counts_as_instant() {
        let server = UnixTime::from_secs(100);
        let clock = WallClock::from_exchange(server, 1_000, 500);
        assert_eq!(clock.at(1_000), server);
    }
}
