//! An over-temperature alarm with hysteresis.

use crate::Temperature;
use core::fmt;

// ANCHOR: threshold
/// What happened to the alarm on a new value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Raised,
    Cleared,
}

/// Raises an alarm when a value goes above one limit, and clears it only when a
/// value falls below a second, lower limit. The gap between the two is the
/// hysteresis: it keeps a noisy value near one limit from raising and clearing the
/// alarm on every sample.
#[derive(Clone, Debug)]
pub struct Threshold {
    raise_above: Temperature,
    clear_below: Temperature,
    raised: bool,
}

impl Threshold {
    pub fn new(
        raise_above: Temperature,
        clear_below: Temperature,
    ) -> Result<Self, InvalidLimits> {
        if clear_below > raise_above {
            return Err(InvalidLimits {
                raise_above,
                clear_below,
            });
        }
        Ok(Self {
            raise_above,
            clear_below,
            raised: false,
        })
    }

    /// Feeds one value, and returns the transition it caused, if any.
    pub fn update(&mut self, value: Temperature) -> Option<Transition> {
        let transition = match self.raised {
            false if value > self.raise_above => Transition::Raised,
            true if value < self.clear_below => Transition::Cleared,
            _ => return None,
        };
        self.raised = transition == Transition::Raised;
        Some(transition)
    }
}
// ANCHOR_END: threshold

impl Threshold {
    pub fn is_raised(&self) -> bool {
        self.raised
    }

    pub fn raise_above(&self) -> Temperature {
        self.raise_above
    }

    pub fn clear_below(&self) -> Temperature {
        self.clear_below
    }
}

impl fmt::Display for Transition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Raised => "raised",
            Self::Cleared => "cleared",
        })
    }
}

/// The error of [`Threshold::new`]: the clearing limit is above the raising one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidLimits {
    pub raise_above: Temperature,
    pub clear_below: Temperature,
}

impl fmt::Display for InvalidLimits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "an alarm cleared below {} could never stay raised above {}",
            self.clear_below, self.raise_above
        )
    }
}

impl core::error::Error for InvalidLimits {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::XorShift32;

    const fn t(centi: i32) -> Temperature {
        Temperature::from_centi(centi)
    }

    fn transitions(
        threshold: &mut Threshold,
        values: &[i32],
    ) -> Vec<Option<Transition>> {
        values
            .iter()
            .map(|&centi| threshold.update(t(centi)))
            .collect()
    }

    #[test]
    fn raises_above_and_clears_below() {
        let mut threshold = Threshold::new(t(2800), t(2700)).expect("ordered");
        let seen =
            transitions(&mut threshold, &[2700, 2800, 2801, 2900, 2750, 2700, 2699]);
        use Transition::{Cleared, Raised};
        assert_eq!(
            seen,
            [None, None, Some(Raised), None, None, None, Some(Cleared)]
        );
        assert!(!threshold.is_raised());
    }

    #[test]
    fn values_between_the_limits_change_nothing() {
        let mut threshold = Threshold::new(t(2800), t(2700)).expect("ordered");
        threshold.update(t(2900));
        let seen = transitions(&mut threshold, &[2799, 2701, 2750, 2700, 2800]);
        assert!(seen.iter().all(Option::is_none));
        assert!(threshold.is_raised());
    }

    #[test]
    fn hysteresis_stops_chatter_on_a_noisy_value() {
        // 28.00 °C with up to 0.30 °C of noise, either way.
        let mut rng = XorShift32::new(5);
        let noisy: Vec<i32> = (0..100)
            .map(|_| {
                2800 + i32::from(i8::from_be_bytes([rng.next_u32().to_be_bytes()[0]]))
                    * 30
                    / 128
            })
            .collect();
        let count = |threshold: &mut Threshold| {
            transitions(threshold, &noisy).iter().flatten().count()
        };
        let mut no_gap =
            Threshold::new(t(2800), t(2800)).expect("equal limits are allowed");
        let mut gap = Threshold::new(t(2800), t(2700)).expect("ordered");
        assert!(count(&mut no_gap) > 10, "a single limit chatters");
        assert_eq!(
            count(&mut gap),
            1,
            "with hysteresis the alarm is raised once"
        );
    }

    #[test]
    fn refuses_a_clear_limit_above_the_alarm() {
        let error =
            Threshold::new(t(2700), t(2800)).expect_err("the limits are reversed");
        assert_eq!(
            error.to_string(),
            "an alarm cleared below 28.00 °C could never stay raised above 27.00 °C"
        );
    }
}
