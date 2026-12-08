//! How busy an executor is: esp-rtos calls back before it polls its tasks and
//! when it has none left to poll, and the time in between is busy time.

use core::fmt;

// ANCHOR: load
/// The busy time of one executor since a window began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    window_start_us: u64,
    busy_since_us: Option<u64>,
    busy_us: u64,
}

impl Load {
    #[must_use]
    pub const fn new(now_us: u64) -> Self {
        Self {
            window_start_us: now_us,
            busy_since_us: None,
            busy_us: 0,
        }
    }

    /// The executor is about to poll its tasks. It calls this before every
    /// poll, so only the first call after an idle moment starts a busy stretch.
    pub fn polling(&mut self, now_us: u64) {
        self.busy_since_us.get_or_insert(now_us);
    }

    /// The executor has no task ready and is about to wait.
    pub fn idle(&mut self, now_us: u64) {
        if let Some(start) = self.busy_since_us.take() {
            self.busy_us += now_us.saturating_sub(start);
        }
    }

    /// The window so far, and a new window from `now_us`.
    pub fn take(&mut self, now_us: u64) -> Share {
        let mut busy_us = self.busy_us;
        if let Some(start) = self.busy_since_us.as_mut() {
            busy_us += now_us.saturating_sub(*start);
            *start = now_us;
        }
        let total_us = now_us.saturating_sub(self.window_start_us);
        self.window_start_us = now_us;
        self.busy_us = 0;
        Share { busy_us, total_us }
    }
}

/// Busy time out of a window's time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    pub busy_us: u64,
    pub total_us: u64,
}

impl Share {
    /// The busy share in hundredths of a percent: 10,000 is all the time.
    #[must_use]
    pub fn basis_points(self) -> u64 {
        (self.busy_us * 10_000)
            .checked_div(self.total_us)
            .unwrap_or(0)
    }
}

impl fmt::Display for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let points = self.basis_points();
        write!(f, "{}.{:02} %", points / 100, points % 100)
    }
}
// ANCHOR_END: load

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::ToString;

    use super::*;

    #[test]
    fn busy_stretches_add_up() {
        let mut load = Load::new(0);
        load.polling(100);
        load.polling(150);
        load.idle(300);
        load.polling(800);
        load.idle(1000);
        assert_eq!(load.take(1000).basis_points(), 4000);
    }

    #[test]
    fn a_stretch_still_going_counts_up_to_now() {
        let mut load = Load::new(0);
        load.polling(500);
        assert_eq!(load.take(1000).basis_points(), 5000);
        // The stretch goes on into the next window.
        assert_eq!(load.take(2000).basis_points(), 10_000);
    }

    #[test]
    fn a_share_reads_with_two_decimals() {
        let share = Share {
            busy_us: 312,
            total_us: 1_000_000,
        };
        assert_eq!(share.to_string(), "0.03 %");
    }

    #[test]
    fn an_empty_window_is_idle() {
        let mut load = Load::new(42);
        assert_eq!(load.take(42).basis_points(), 0);
    }

    proptest::proptest! {
        #[test]
        fn the_share_is_never_above_one_hundred(
            mut times in proptest::collection::vec(0u64..1_000_000, 0..40)
        ) {
            times.sort_unstable();
            let mut load = Load::new(0);
            for (n, &t) in times.iter().enumerate() {
                if n % 2 == 0 { load.polling(t) } else { load.idle(t) }
            }
            let end = times.last().copied().unwrap_or(0) + 1;
            proptest::prop_assert!(load.take(end).basis_points() <= 10_000);
        }
    }
}
