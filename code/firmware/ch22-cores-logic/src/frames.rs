//! Late frames: a display loop that should wake once a period, and how late it
//! really woke.

use core::fmt;

// ANCHOR: frame_clock
/// The schedule of a loop that runs once every `period_us`, kept as
/// embassy-time's `Ticker` keeps it: each deadline is the previous one plus the
/// period. A loop that was held up therefore wakes for every frame it missed,
/// one right after the other, each a little less late than the one before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameClock {
    period_us: u64,
    late_after_us: u64,
    due_us: u64,
    report: Report,
}

/// What a [`FrameClock`] has seen so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub frames: u32,
    /// Frames that woke more than the clock's tolerance after their deadline.
    pub late: u32,
    /// The latest any frame woke, in microseconds.
    pub worst_us: u64,
}

impl FrameClock {
    /// A loop that starts at `start_us`, whose first frame is due one period
    /// later. A frame that wakes more than `late_after_us` after its deadline
    /// counts as late.
    #[must_use]
    pub const fn new(start_us: u64, period_us: u64, late_after_us: u64) -> Self {
        Self {
            period_us,
            late_after_us,
            due_us: start_us + period_us,
            report: Report {
                frames: 0,
                late: 0,
                worst_us: 0,
            },
        }
    }

    /// The loop woke at `now_us` for its next frame. Returns how late the frame
    /// was, in microseconds, if it was late.
    pub fn woke(&mut self, now_us: u64) -> Option<u64> {
        let late_us = now_us.saturating_sub(self.due_us);
        self.due_us += self.period_us;
        self.report.frames += 1;
        self.report.worst_us = self.report.worst_us.max(late_us);
        if late_us > self.late_after_us {
            self.report.late += 1;
            Some(late_us)
        } else {
            None
        }
    }

    #[must_use]
    pub const fn report(&self) -> Report {
        self.report
    }
}
// ANCHOR_END: frame_clock

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} frames, {} late, worst {} us",
            self.frames, self.late, self.worst_us
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ANCHOR: test_frames
    #[test]
    fn frames_on_time_are_not_late() {
        let mut clock = FrameClock::new(0, 33_000, 2_000);
        for frame in 1..=10 {
            assert_eq!(clock.woke(frame * 33_000 + 150), None);
        }
        let report = clock.report();
        assert_eq!((report.frames, report.late, report.worst_us), (10, 0, 150));
    }

    #[test]
    fn a_stall_makes_every_missed_frame_late_in_turn() {
        // Due at 33, 66, 99 and 132 ms; held up until 120 ms, the loop wakes
        // for the first three in a burst, then is on time again.
        let mut clock = FrameClock::new(0, 33_000, 2_000);
        let late: [_; 4] = [120_000, 120_100, 120_200, 132_050].map(|t| clock.woke(t));
        assert_eq!(late, [Some(87_000), Some(54_100), Some(21_200), None]);
        assert_eq!(clock.report().late, 3);
        assert_eq!(clock.report().worst_us, 87_000);
    }
    // ANCHOR_END: test_frames

    #[test]
    fn a_report_reads_as_a_line() {
        let mut clock = FrameClock::new(0, 10_000, 1_000);
        clock.woke(25_000);
        assert_eq!(
            clock.report().to_string(),
            "1 frames, 1 late, worst 15000 us"
        );
    }

    extern crate std;
    use std::string::ToString;
}
