//! A power budget: the average current of a cycle that wakes, works and
//! sleeps, and how long a battery lasts at that average. The figures are the
//! datasheet's, for a chip and not a board: a board's regulator, LEDs and
//! sensors add to every one of them, so measure before you promise.

use core::fmt;

// ANCHOR: figures
/// Light sleep on the ESP32-S3: the CPUs paused, memory kept, about 240 µA
/// (Espressif's ESP32-S3 datasheet, "Current Consumption in Low-Power Modes").
pub const S3_LIGHT_SLEEP_UA: u32 = 240;
/// Deep sleep on the ESP32-S3 with the RTC timer and RTC memory on: about
/// 8 µA (the same table).
pub const S3_DEEP_SLEEP_UA: u32 = 8;
// ANCHOR_END: figures

// ANCHOR: budget
/// A stretch of the cycle: how long it lasts and what the chip draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phase {
    pub name: &'static str,
    pub ms: u32,
    pub current_ua: u32,
}

/// A cycle's length and the average current over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub period_ms: u64,
    pub average_ua: u64,
}

impl Budget {
    /// The budget of a cycle made of `phases`, or `None` for a cycle that
    /// takes no time.
    #[must_use]
    pub fn of(phases: &[Phase]) -> Option<Self> {
        let period_ms: u64 = phases.iter().map(|phase| u64::from(phase.ms)).sum();
        let charge: u64 = phases
            .iter()
            .map(|phase| u64::from(phase.ms) * u64::from(phase.current_ua))
            .sum();
        // Rounded to the nearest microamp.
        (period_ms > 0).then(|| Self {
            period_ms,
            average_ua: (charge + period_ms / 2) / period_ms,
        })
    }

    /// Hours a battery of `capacity_mah` lasts at this average, all of its
    /// charge used.
    #[must_use]
    pub fn hours_on(&self, capacity_mah: u32) -> u64 {
        (u64::from(capacity_mah) * 1000)
            .checked_div(self.average_ua)
            .unwrap_or(u64::MAX)
    }
}
// ANCHOR_END: budget

impl fmt::Display for Budget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (ua, ms) = (self.average_ua, self.period_ms);
        if ua >= 1000 {
            write!(f, "{}.{} mA", ua / 1000, ua % 1000 / 100)?;
        } else {
            write!(f, "{ua} µA")?;
        }
        write!(f, " on average over {ms} ms")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::ToString;

    /// Wake once a minute, measure and send for two seconds with the radio
    /// on (about 100 mA: an assumption to measure), sleep the rest.
    fn minute(sleep_ua: u32) -> [Phase; 2] {
        [
            Phase {
                name: "awake",
                ms: 2_000,
                current_ua: 100_000,
            },
            Phase {
                name: "asleep",
                ms: 58_000,
                current_ua: sleep_ua,
            },
        ]
    }

    #[test]
    fn deep_sleep_makes_the_awake_time_the_budget() {
        let deep = Budget::of(&minute(S3_DEEP_SLEEP_UA)).unwrap();
        assert_eq!(deep.average_ua, 3_341);
        assert_eq!(deep.to_string(), "3.3 mA on average over 60000 ms");
        // A 2000 mAh cell: 598 hours, about 25 days.
        assert_eq!(deep.hours_on(2_000), 598);
        let light = Budget::of(&minute(S3_LIGHT_SLEEP_UA)).unwrap();
        assert_eq!(light.average_ua, 3_565);
    }

    #[test]
    fn always_awake_is_the_awake_current() {
        let awake = [Phase {
            name: "awake",
            ms: 1_000,
            current_ua: 100_000,
        }];
        let budget = Budget::of(&awake).unwrap();
        assert_eq!(budget.average_ua, 100_000);
        assert_eq!(budget.hours_on(2_000), 20);
    }

    #[test]
    fn an_empty_cycle_has_no_budget() {
        assert_eq!(Budget::of(&[]), None);
        let asleep = [Phase {
            name: "asleep",
            ms: 10,
            current_ua: 0,
        }];
        assert_eq!(Budget::of(&asleep).unwrap().hours_on(2_000), u64::MAX);
    }
}
