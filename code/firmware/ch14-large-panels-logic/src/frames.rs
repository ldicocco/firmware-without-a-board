//! Frame rates: a rate in millihertz, and a clock that turns frame times into one.

use core::fmt;

/// A rate in thousandths of a hertz, so `no_std` code can print "60.331 Hz" without
/// floating point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Millihertz(pub u32);

impl fmt::Display for Millihertz {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{:03} Hz", self.0 / 1000, self.0 % 1000)
    }
}

// ANCHOR: clock
/// Collects the times at which frames finished and reports how many there were, how
/// fast they came and how far apart: the shortest and the longest gap matter as much
/// as the average, since one long gap is a visible stutter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameClock {
    first_us: Option<u64>,
    last_us: Option<u64>,
    frames: u32,
    shortest_us: u64,
    longest_us: u64,
}

impl FrameClock {
    /// A clock that has seen no frame yet.
    pub const fn new() -> Self {
        Self {
            first_us: None,
            last_us: None,
            frames: 0,
            shortest_us: 0,
            longest_us: 0,
        }
    }

    /// A frame finished at `at_us` (microseconds on any clock that only goes forward).
    pub fn tick(&mut self, at_us: u64) {
        if let Some(last) = self.last_us {
            let gap = at_us.saturating_sub(last);
            self.shortest_us = if self.frames == 1 {
                gap
            } else {
                self.shortest_us.min(gap)
            };
            self.longest_us = self.longest_us.max(gap);
        } else {
            self.first_us = Some(at_us);
        }
        self.last_us = Some(at_us);
        self.frames += 1;
    }

    /// Frames seen.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Frames a second over the gaps seen, or `None` before two frames.
    pub fn rate(&self) -> Option<Millihertz> {
        let span = self.last_us?.checked_sub(self.first_us?)?;
        let gaps = u64::from(self.frames.checked_sub(1)?);
        let millihertz = gaps.checked_mul(1_000_000_000)?.checked_div(span)?;
        u32::try_from(millihertz).ok().map(Millihertz)
    }

    /// The shortest and the longest gap between two frames, in microseconds.
    pub fn gaps_us(&self) -> Option<(u64, u64)> {
        (self.frames >= 2).then_some((self.shortest_us, self.longest_us))
    }
}

impl fmt::Display for FrameClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} frames", self.frames)?;
        if let (Some(rate), Some((shortest, longest))) = (self.rate(), self.gaps_us()) {
            write!(f, ", {rate}, {shortest} to {longest} us apart")?;
        }
        Ok(())
    }
}
// ANCHOR_END: clock

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn millihertz_print_with_three_decimals() {
        assert_eq!(Millihertz(60_331).to_string(), "60.331 Hz");
        assert_eq!(Millihertz(5).to_string(), "0.005 Hz");
    }

    #[test]
    fn one_frame_has_no_rate() {
        let mut clock = FrameClock::default();
        assert_eq!(clock.rate(), None);
        clock.tick(1_000);
        assert_eq!(clock.rate(), None);
        assert_eq!(clock.to_string(), "1 frames");
    }

    #[test]
    fn the_rate_and_the_gaps_come_from_the_ticks() {
        let mut clock = FrameClock::default();
        for at in [0, 16_667, 33_333, 50_000, 83_333] {
            clock.tick(at);
        }
        assert_eq!(clock.frames(), 5);
        assert_eq!(clock.rate(), Some(Millihertz(48_000)));
        assert_eq!(clock.gaps_us(), Some((16_666, 33_333)));
        assert_eq!(
            clock.to_string(),
            "5 frames, 48.000 Hz, 16666 to 33333 us apart"
        );
    }
}
