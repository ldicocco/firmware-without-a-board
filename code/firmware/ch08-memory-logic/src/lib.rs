//! The Lab Monitor's history of readings, without the chip: how many readings a
//! window of time needs and whether they fit a memory budget, and a summary
//! (count, minimum, maximum, mean) over any collection of readings (Chapter 8).
//!
//! Nothing here allocates or knows where its data lives, so the firmware can
//! summarize a `heapless` buffer in a static, a `Vec` on the heap or a slice in
//! PSRAM with the same code, and `cargo test -p ch08-memory-logic` checks it on
//! your computer.

#![cfg_attr(not(test), no_std)]

use ch06_sensor_pipeline_logic::{Reading, Temperature};
use core::fmt;
use core::mem::size_of;

// ANCHOR: config
/// How much history to keep: a window of time sampled every `period_ms`, and the
/// most memory the history may take. A configuration like this comes from
/// settings at run time (Chapter 21), so it is checked before anything is
/// allocated for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryConfig {
    pub window_ms: u32,
    pub period_ms: u32,
    pub budget_bytes: usize,
}

/// Why a history configuration cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryError {
    /// A sampling period of zero would need an endless history.
    ZeroPeriod,
    /// The readings would take `needed` bytes, more than the budget allows.
    OverBudget { needed: usize, budget: usize },
}

impl HistoryConfig {
    /// The number of readings of type `T` the window holds (a partial period
    /// counts as one), if they fit the budget.
    pub fn capacity<T>(&self) -> Result<usize, HistoryError> {
        let readings = self
            .window_ms
            .checked_next_multiple_of(self.period_ms)
            .and_then(|window| window.checked_div(self.period_ms))
            .ok_or(HistoryError::ZeroPeriod)?;
        let readings = usize::try_from(readings).unwrap_or(usize::MAX);
        let needed = readings.saturating_mul(size_of::<T>());
        if needed > self.budget_bytes {
            return Err(HistoryError::OverBudget {
                needed,
                budget: self.budget_bytes,
            });
        }
        Ok(readings)
    }
}
// ANCHOR_END: config

impl fmt::Display for HistoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroPeriod => f.write_str("the sampling period is zero"),
            Self::OverBudget { needed, budget } => write!(
                f,
                "the history needs {needed} bytes, over its budget of {budget}"
            ),
        }
    }
}

impl core::error::Error for HistoryError {}

// ANCHOR: summary
/// The count, extremes and mean of a run of readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub count: usize,
    pub min: Temperature,
    pub max: Temperature,
    /// The mean, rounded toward zero to a hundredth of a degree.
    pub mean: Temperature,
}

impl Summary {
    /// Summarizes the readings in any collection that lends them out: a slice,
    /// a `heapless::HistoryBuf`, a `Vec` or a `VecDeque`. `None` if it is empty.
    pub fn of<'a>(readings: impl IntoIterator<Item = &'a Reading>) -> Option<Self> {
        let mut values = readings.into_iter().map(|reading| reading.value);
        let first = values.next()?;
        let start = (1_usize, first, first, i64::from(first.centi()));
        let (count, min, max, sum) =
            values.fold(start, |(count, min, max, sum), value| {
                (
                    count + 1,
                    min.min(value),
                    max.max(value),
                    sum + i64::from(value.centi()),
                )
            });
        let mean = sum / i64::try_from(count).unwrap_or(i64::MAX);
        Some(Self {
            count,
            min,
            max,
            mean: Temperature::from_centi(
                i32::try_from(mean).expect("a mean lies between its extremes"),
            ),
        })
    }
}
// ANCHOR_END: summary

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} readings, {} to {}, mean {}",
            self.count, self.min, self.max, self.mean
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn reading(at_ms: u32, centi: i32) -> Reading {
        Reading {
            at_ms,
            value: Temperature::from_centi(centi),
        }
    }

    const ONE_MINUTE: HistoryConfig = HistoryConfig {
        window_ms: 60_000,
        period_ms: 100,
        budget_bytes: 8 * 1024,
    };

    #[test]
    fn a_window_holds_one_reading_per_period() {
        assert_eq!(ONE_MINUTE.capacity::<Reading>(), Ok(600));
        let ragged = HistoryConfig {
            window_ms: 1_050,
            ..ONE_MINUTE
        };
        assert_eq!(ragged.capacity::<Reading>(), Ok(11));
    }

    #[test]
    fn a_zero_period_is_refused() {
        let config = HistoryConfig {
            period_ms: 0,
            ..ONE_MINUTE
        };
        assert_eq!(config.capacity::<Reading>(), Err(HistoryError::ZeroPeriod));
    }

    #[test]
    fn a_history_over_its_budget_is_refused() {
        let config = HistoryConfig {
            window_ms: 3_600_000,
            ..ONE_MINUTE
        };
        let error = config.capacity::<Reading>().unwrap_err();
        assert_eq!(
            error,
            HistoryError::OverBudget {
                needed: 36_000 * size_of::<Reading>(),
                budget: 8 * 1024,
            }
        );
        assert_eq!(
            error.to_string(),
            "the history needs 288000 bytes, over its budget of 8192"
        );
    }

    #[test]
    fn an_empty_history_has_no_summary() {
        assert_eq!(Summary::of(&[]), None);
    }

    #[test]
    fn a_summary_does_not_care_where_the_readings_live() {
        let readings = [reading(100, 2210), reading(200, 2290), reading(300, 2251)];
        let expected = Summary {
            count: 3,
            min: Temperature::from_centi(2210),
            max: Temperature::from_centi(2290),
            mean: Temperature::from_centi(2250),
        };
        assert_eq!(Summary::of(&readings), Some(expected));
        assert_eq!(Summary::of(&readings.to_vec()), Some(expected));
        let queue: VecDeque<Reading> = readings.into_iter().collect();
        assert_eq!(Summary::of(&queue), Some(expected));
        assert_eq!(
            expected.to_string(),
            "3 readings, 22.10 °C to 22.90 °C, mean 22.50 °C"
        );
    }

    #[test]
    fn the_mean_rounds_toward_zero() {
        let below = [reading(0, -101), reading(1, -100)];
        let mean = Summary::of(&below).map(|summary| summary.mean);
        assert_eq!(mean, Some(Temperature::from_centi(-100)));
    }
}
