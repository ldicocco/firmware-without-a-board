//! A moving-average filter over the last `N` samples.

use crate::Temperature;
use heapless::HistoryBuf;

// ANCHOR: filter
/// The mean of the last `N` values pushed, in a fixed-size ring buffer.
#[derive(Clone, Debug, Default)]
pub struct MovingAverage<const N: usize> {
    window: HistoryBuf<i32, N>,
}

impl<const N: usize> MovingAverage<N> {
    pub const fn new() -> Self {
        Self {
            window: HistoryBuf::new(),
        }
    }

    /// Adds `value`, dropping the oldest once the window is full, and returns the
    /// mean of the window (of fewer than `N` values until it fills).
    pub fn push(&mut self, value: Temperature) -> Temperature {
        self.window.write(value.centi());
        let sum: i64 = self.window.iter().copied().map(i64::from).sum();
        let count = i64::try_from(self.window.len()).expect("a window fits in an i64");
        let mean = i32::try_from(sum / count).expect("a mean of i32 values is an i32");
        Temperature::from_centi(mean)
    }
}
// ANCHOR_END: filter

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HEATER_PROFILE, SimulatedSensor};

    const fn t(centi: i32) -> Temperature {
        Temperature::from_centi(centi)
    }

    #[test]
    fn averages_a_partial_window() {
        let mut filter = MovingAverage::<4>::new();
        assert_eq!(filter.push(t(2000)), t(2000));
        assert_eq!(filter.push(t(2200)), t(2100));
    }

    #[test]
    fn follows_a_step_after_n_samples() {
        let mut filter = MovingAverage::<4>::new();
        (0..4).for_each(|_| {
            filter.push(t(2000));
        });
        let after_step: Vec<_> = (0..4).map(|_| filter.push(t(3000))).collect();
        assert_eq!(after_step, [t(2250), t(2500), t(2750), t(3000)]);
    }

    #[test]
    fn stays_within_the_range_of_its_input() {
        let mut sensor = SimulatedSensor::new(&HEATER_PROFILE, 30, 11);
        let mut filter = MovingAverage::<4>::new();
        let inputs: Vec<_> = (0..200).map(|n| sensor.read(n * 50)).collect();
        let (low, high) = (inputs.iter().min(), inputs.iter().max());
        for &input in &inputs {
            let output = filter.push(input);
            assert!(Some(&output) >= low && Some(&output) <= high, "{output}");
        }
    }

    #[test]
    fn smooths_noise() {
        // A constant 25 °C with noise: the filtered values spread less than the raw
        // ones.
        const FLAT: [(u32, Temperature); 1] = [(0, Temperature::from_centi(2500))];
        let mut sensor = SimulatedSensor::new(&FLAT, 30, 3);
        let mut filter = MovingAverage::<4>::new();
        let raw: Vec<i32> = (0..200).map(|n| sensor.read(n * 100).centi()).collect();
        let smooth: Vec<i32> = raw
            .iter()
            .map(|&centi| filter.push(t(centi)).centi())
            .skip(4)
            .collect();
        let spread = |values: &[i32]| {
            values.iter().max().unwrap_or(&0) - values.iter().min().unwrap_or(&0)
        };
        assert!(
            spread(&smooth) < spread(&raw),
            "{} vs {}",
            spread(&smooth),
            spread(&raw)
        );
    }
}
