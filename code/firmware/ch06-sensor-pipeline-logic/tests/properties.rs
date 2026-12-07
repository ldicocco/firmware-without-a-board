//! Properties of the pipeline's logic, checked on many generated inputs (Chapter 10).
//! Where the unit tests in `src/` check chosen examples, these state what must hold
//! for every input, and proptest searches for one that breaks it; when it finds one,
//! it shrinks it to the smallest it can and prints it.

use ch06_sensor_pipeline_logic::{MovingAverage, Temperature, Threshold, Transition};
use proptest::prelude::*;

/// Temperatures from -50 °C to 150 °C, in hundredths: the TMP102's range and more.
fn temperature() -> impl Strategy<Value = Temperature> {
    (-5_000..=15_000).prop_map(Temperature::from_centi)
}

// ANCHOR: filter
proptest! {
    /// Every output lies between the smallest and the largest of the values in the
    /// window it averages: a mean never leaves the range of what it averages.
    #[test]
    fn the_mean_stays_within_its_window(
        values in prop::collection::vec(temperature(), 1..200),
    ) {
        const N: usize = 4;
        let mut filter = MovingAverage::<N>::new();
        for (i, &value) in values.iter().enumerate() {
            let mean = filter.push(value);
            let window = &values[i.saturating_sub(N - 1)..=i];
            let low = window.iter().min().expect("never empty");
            let high = window.iter().max().expect("never empty");
            prop_assert!(low <= &mean && &mean <= high, "{mean} outside {low}..{high}");
        }
    }

    /// Any value, however extreme, held for a full window comes out unchanged.
    #[test]
    fn a_steady_value_comes_out_unchanged(
        before in prop::collection::vec(any::<i32>(), 0..10),
        steady in any::<i32>(),
    ) {
        let mut filter = MovingAverage::<4>::new();
        for centi in before {
            filter.push(Temperature::from_centi(centi));
        }
        let outputs: Vec<_> =
            (0..4).map(|_| filter.push(Temperature::from_centi(steady))).collect();
        prop_assert_eq!(outputs[3], Temperature::from_centi(steady));
    }
}
// ANCHOR_END: filter

// ANCHOR: threshold
/// Two ordered limits: the clearing limit at or below the raising one.
fn limits() -> impl Strategy<Value = (Temperature, Temperature)> {
    (temperature(), 0..500)
        .prop_map(|(raise, gap)| (raise, Temperature::from_centi(raise.centi() - gap)))
}

proptest! {
    /// Whatever the values, transitions alternate, starting with a raise, and each
    /// one happens only on the side of its own limit.
    #[test]
    fn transitions_alternate_and_respect_their_limits(
        (raise_above, clear_below) in limits(),
        values in prop::collection::vec(temperature(), 0..300),
    ) {
        let mut threshold =
            Threshold::new(raise_above, clear_below).expect("generated in order");
        let mut expected = Transition::Raised;
        for value in values {
            let Some(transition) = threshold.update(value) else {
                continue;
            };
            prop_assert_eq!(transition, expected);
            match transition {
                Transition::Raised => {
                    prop_assert!(value > raise_above);
                    expected = Transition::Cleared;
                }
                Transition::Cleared => {
                    prop_assert!(value < clear_below);
                    expected = Transition::Raised;
                }
            }
            prop_assert_eq!(threshold.is_raised(), transition == Transition::Raised);
        }
    }

    /// Limits in the wrong order are refused, whichever they are.
    #[test]
    fn reversed_limits_are_refused(
        (raise_above, clear_below) in limits(),
    ) {
        prop_assume!(raise_above != clear_below);
        prop_assert!(Threshold::new(clear_below, raise_above).is_err());
    }
}
// ANCHOR_END: threshold

proptest! {
    /// The printed value reads back as the number it came from.
    #[test]
    fn a_temperature_prints_its_exact_value(centi in any::<i32>()) {
        let shown = Temperature::from_centi(centi).to_string();
        let number = shown.strip_suffix(" °C").expect("ends with the unit");
        let (whole, hundredths) = number.split_once('.').expect("two decimals");
        let sign = if whole.starts_with('-') { -1 } else { 1 };
        let whole: i64 = whole.trim_start_matches('-').parse().expect("digits");
        let hundredths: i64 = hundredths.parse().expect("digits");
        prop_assert_eq!(sign * (whole * 100 + hundredths), i64::from(centi));
    }
}
