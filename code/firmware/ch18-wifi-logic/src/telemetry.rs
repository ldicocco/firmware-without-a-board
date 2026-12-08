//! Telemetry: one line of text per reading, and the readings that wait for the
//! collector.

use core::fmt;

use ch17_lab_model::{Quantity, Readings};
use heapless::Deque;

use crate::{UnixTime, WallClock};

// ANCHOR: reading
/// A reading of the lab and when it was taken, in microseconds of uptime: the
/// wall time may not be known yet when the reading is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub uptime: u64,
    pub values: Readings,
}
// ANCHOR_END: reading

// ANCHOR: line
/// The line a reading is sent as, once the wall clock is set:
/// `2026-12-01T00:00:05Z temperature=21.50 humidity=44.00 ...`, then a newline.
pub struct Line {
    time: UnixTime,
    values: Readings,
}

impl Line {
    pub fn new(clock: WallClock, reading: &Reading) -> Self {
        Self {
            time: clock.at(reading.uptime),
            values: reading.values,
        }
    }
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.time)?;
        for quantity in Quantity::ALL {
            write!(
                f,
                " {}={}",
                key(quantity),
                Hundredths(self.values[quantity])
            )?;
        }
        f.write_str("\n")
    }
}

/// The name a quantity has in a line.
const fn key(quantity: Quantity) -> &'static str {
    match quantity {
        Quantity::Temperature => "temperature",
        Quantity::Humidity => "humidity",
        Quantity::Pressure => "pressure",
        Quantity::Current => "current",
    }
}

/// A value in hundredths, written with two decimals: 2150 is "21.50".
struct Hundredths(i32);

impl fmt::Display for Hundredths {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let magnitude = self.0.unsigned_abs();
        write!(f, "{sign}{}.{:02}", magnitude / 100, magnitude % 100)
    }
}
// ANCHOR_END: line

// ANCHOR: backlog
/// The readings not yet sent, oldest first. When it is full, a new reading
/// pushes the oldest out: a monitor that was offline for a day sends the last
/// `N` readings, not the first.
pub struct Backlog<const N: usize> {
    waiting: Deque<Reading, N>,
    dropped: u32,
}

impl<const N: usize> Backlog<N> {
    pub const fn new() -> Self {
        Self {
            waiting: Deque::new(),
            dropped: 0,
        }
    }

    pub fn push(&mut self, reading: Reading) {
        if let Err(reading) = self.waiting.push_back(reading) {
            self.waiting.pop_front();
            self.dropped += 1;
            // There is room now: the front just left.
            let _ = self.waiting.push_back(reading);
        }
    }

    /// The oldest reading, which stays until [`Backlog::sent`] removes it.
    pub fn oldest(&self) -> Option<&Reading> {
        self.waiting.front()
    }

    /// The oldest reading went out.
    pub fn sent(&mut self) {
        self.waiting.pop_front();
    }

    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// How many readings were pushed out unsent.
    pub const fn dropped(&self) -> u32 {
        self.dropped
    }
}

impl<const N: usize> Default for Backlog<N> {
    fn default() -> Self {
        Self::new()
    }
}
// ANCHOR_END: backlog

#[cfg(test)]
mod tests {
    use ch17_lab_model::Minute;

    use super::*;

    fn reading(uptime_s: u64) -> Reading {
        Reading {
            uptime: uptime_s * 1_000_000,
            values: Readings::new(Minute(0), [2150, 4400, 101_320, -5]),
        }
    }

    #[test]
    fn a_line_has_the_time_and_every_value() {
        let clock = WallClock::from_exchange(UnixTime::from_secs(1_796_083_200), 0, 0);
        let line = Line::new(clock, &reading(5)).to_string();
        assert_eq!(
            line,
            "2026-12-01T00:00:05Z temperature=21.50 humidity=44.00 \
             pressure=1013.20 current=-0.05\n"
        );
    }

    #[test]
    fn a_full_backlog_drops_its_oldest_reading() {
        let mut backlog = Backlog::<3>::new();
        (1..=5).for_each(|s| backlog.push(reading(s)));
        assert_eq!(backlog.len(), 3);
        assert_eq!(backlog.dropped(), 2);
        assert_eq!(backlog.oldest(), Some(&reading(3)));
        backlog.sent();
        assert_eq!(backlog.oldest(), Some(&reading(4)));
    }

    proptest::proptest! {
        #[test]
        fn nothing_is_lost_without_being_counted(pushes in 0..50_u64, sends in 0..50_usize) {
            let mut backlog = Backlog::<8>::new();
            let mut sent = 0;
            for s in 0..pushes {
                backlog.push(reading(s));
                if usize::try_from(s).unwrap() < sends && !backlog.is_empty() {
                    backlog.sent();
                    sent += 1;
                }
            }
            let accounted =
                sent + u64::try_from(backlog.len()).unwrap() + u64::from(backlog.dropped());
            proptest::prop_assert_eq!(accounted, pushes);
        }
    }
}
