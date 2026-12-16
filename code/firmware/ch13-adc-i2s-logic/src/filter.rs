//! Cleaning up a sampled signal: a median of three against single spikes, an
//! exponential moving average against noise, and a window that keeps the extremes
//! the filters hide.

// ANCHOR: median
/// The median of the last three samples. A single spike, one sample far from its
/// neighbors, never gets through; a step does, one sample late.
#[derive(Clone, Copy, Debug, Default)]
pub struct Median3 {
    last: [i32; 3],
    seen: usize,
}

impl Median3 {
    pub const fn new() -> Self {
        Self {
            last: [0; 3],
            seen: 0,
        }
    }

    /// Takes a sample and returns the median of the last three; until three have
    /// arrived, the sample itself.
    pub fn push(&mut self, sample: i32) -> i32 {
        self.last.rotate_left(1);
        self.last[2] = sample;
        self.seen = (self.seen + 1).min(3);
        if self.seen < 3 {
            return sample;
        }
        let [a, b, c] = self.last;
        a.min(b).max(c.min(a.max(b)))
    }
}
// ANCHOR_END: median

// ANCHOR: ema
/// An exponential moving average: each sample moves the output `1 / 2^shift` of
/// the way towards it. In whole numbers, with `shift` extra bits of precision, so
/// the output settles exactly on a constant input.
#[derive(Clone, Copy, Debug)]
pub struct Ema {
    shift: u32,
    scaled: Option<i64>,
}

impl Ema {
    /// `None` unless `shift` is from 1 to 16.
    pub const fn new(shift: u32) -> Option<Self> {
        match shift {
            1..=16 => Some(Self {
                shift,
                scaled: None,
            }),
            _ => None,
        }
    }

    /// Takes a sample and returns the new average; the first sample starts it.
    pub fn push(&mut self, sample: i32) -> i32 {
        let input = i64::from(sample) << self.shift;
        let scaled = match self.scaled {
            None => input,
            Some(scaled) => {
                let gap = input - scaled;
                // Near the input the step rounds to zero: take the last count
                // anyway, so the average reaches a constant input from either side.
                match gap >> self.shift {
                    0 => scaled + gap.signum(),
                    step => scaled + step,
                }
            }
        };
        self.scaled = Some(scaled);
        let half = 1_i64 << (self.shift - 1);
        i32::try_from((scaled + half) >> self.shift).unwrap_or(sample)
    }
}
// ANCHOR_END: ema

// ANCHOR: window
/// The smallest, largest and mean value of a run of samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub min: i32,
    pub max: i32,
    pub mean: i32,
    pub count: u32,
}

/// Collects samples until it is asked for a [`Summary`], then starts again.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    min: i32,
    max: i32,
    sum: i64,
    count: u32,
}

impl Window {
    pub const fn new() -> Self {
        Self {
            min: i32::MAX,
            max: i32::MIN,
            sum: 0,
            count: 0,
        }
    }

    pub fn push(&mut self, sample: i32) {
        self.min = self.min.min(sample);
        self.max = self.max.max(sample);
        self.sum += i64::from(sample);
        self.count += 1;
    }

    /// The window's summary, `None` if it is empty, and an empty window.
    pub fn take(&mut self) -> Option<Summary> {
        let window = core::mem::take(self);
        let mean = window.sum.checked_div(i64::from(window.count))?;
        Some(Summary {
            min: window.min,
            max: window.max,
            mean: i32::try_from(mean).ok()?,
            count: window.count,
        })
    }
}

/// An empty window: its extremes start at the far ends of the range, so the first
/// sample replaces both.
impl Default for Window {
    fn default() -> Self {
        Self::new()
    }
}
// ANCHOR_END: window

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_single_spike_does_not_get_through_the_median() {
        let mut median = Median3::new();
        let out: Vec<i32> = [2000, 2000, 2000, 2500, 2000, 2000]
            .into_iter()
            .map(|s| median.push(s))
            .collect();
        assert_eq!(out, [2000, 2000, 2000, 2000, 2000, 2000]);
    }

    #[test]
    fn a_step_gets_through_the_median_one_sample_late() {
        let mut median = Median3::new();
        let out: Vec<i32> = [2000, 2000, 2000, 1850, 1850, 1850]
            .into_iter()
            .map(|s| median.push(s))
            .collect();
        assert_eq!(out, [2000, 2000, 2000, 2000, 1850, 1850]);
    }

    #[test]
    fn the_average_starts_at_the_first_sample_and_settles_on_a_step() {
        let mut ema = Ema::new(3).expect("a valid shift");
        assert_eq!(ema.push(2000), 2000);
        let mut last = 0;
        for _ in 0..100 {
            last = ema.push(1850);
        }
        assert_eq!(last, 1850);
        for _ in 0..100 {
            last = ema.push(2000);
        }
        assert_eq!(last, 2000);
    }

    #[test]
    fn the_average_moves_an_eighth_of_the_way_with_a_shift_of_three() {
        let mut ema = Ema::new(3).expect("a valid shift");
        ema.push(0);
        assert_eq!(ema.push(800), 100);
        assert_eq!(ema.push(800), 188);
    }

    #[test]
    fn shifts_outside_one_to_sixteen_are_refused() {
        assert!(Ema::new(0).is_none());
        assert!(Ema::new(17).is_none());
    }

    #[test]
    fn a_window_reports_its_extremes_and_mean_then_starts_again() {
        let mut window = Window::new();
        for sample in [10, 30, 20] {
            window.push(sample);
        }
        let summary = window.take();
        assert_eq!(
            summary,
            Some(Summary {
                min: 10,
                max: 30,
                mean: 20,
                count: 3
            })
        );
        assert_eq!(window.take(), None);
    }

    proptest! {
        #[test]
        fn the_median_is_one_of_the_last_three_samples(
            samples in proptest::collection::vec(-5000..5000_i32, 3..50)
        ) {
            let mut median = Median3::new();
            for (i, &sample) in samples.iter().enumerate() {
                let out = median.push(sample);
                let recent = &samples[i.saturating_sub(2)..=i];
                prop_assert!(recent.contains(&out));
                let (low, high) = (recent.iter().min(), recent.iter().max());
                prop_assert!(Some(&out) >= low && Some(&out) <= high);
            }
        }

        #[test]
        fn the_average_stays_between_the_smallest_and_largest_sample(
            shift in 1..=8_u32,
            samples in proptest::collection::vec(-5000..5000_i32, 1..100)
        ) {
            let mut ema = Ema::new(shift).expect("a valid shift");
            let (mut low, mut high) = (i32::MAX, i32::MIN);
            for sample in samples {
                low = low.min(sample);
                high = high.max(sample);
                let out = ema.push(sample);
                prop_assert!((low..=high).contains(&out), "{out} outside {low}..={high}");
            }
        }
    }
}
