//! How loud a block of samples is: its RMS, its peak, and the RMS in decibels.

use core::fmt;

// ANCHOR: level
/// The loudness of a block of samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    /// The root mean square: the level of a steady signal that carries the same
    /// power.
    pub rms: u16,
    /// The largest sample, either side of zero.
    pub peak: u16,
}

impl Level {
    /// `None` for an empty block.
    pub fn of(samples: &[i16]) -> Option<Self> {
        let count = u64::try_from(samples.len()).ok().filter(|&n| n > 0)?;
        let squares: u64 = samples
            .iter()
            .map(|&s| u64::from(s.unsigned_abs()).pow(2))
            .sum();
        let peak = samples.iter().map(|s| s.unsigned_abs()).max()?;
        Some(Self {
            rms: u16::try_from((squares / count).isqrt()).ok()?,
            peak,
        })
    }

    /// The RMS relative to full scale, `None` for silence.
    pub fn dbfs(&self) -> Option<Decibels> {
        Decibels::of_ratio(f32::from(self.rms) / FULL_SCALE)
    }
}

/// The largest magnitude a 16-bit sample can have.
const FULL_SCALE: f32 = 32768.0;
// ANCHOR_END: level

// ANCHOR: decibels
/// A level in tenths of a decibel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Decibels {
    pub tenths: i16,
}

impl Decibels {
    /// `20 log10(ratio)`, rounded to a tenth; `None` for a ratio of zero or less.
    pub fn of_ratio(ratio: f32) -> Option<Self> {
        if ratio <= 0.0 {
            return None;
        }
        let tenths = libm::roundf(200.0 * libm::log10f(ratio));
        // Float to integer has no `TryFrom`; `as` saturates, and the value is in
        // range anyway: one count in 32768 is -90.3 dB.
        Some(Self {
            tenths: tenths as i16,
        })
    }
}

impl fmt::Display for Decibels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.tenths < 0 { "-" } else { "" };
        let tenths = self.tenths.unsigned_abs();
        write!(f, "{sign}{}.{} dBFS", tenths / 10, tenths % 10)
    }
}
// ANCHOR_END: decibels

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Oscillator;

    fn sine(amplitude: i32, len: usize) -> Vec<i16> {
        Oscillator::new(1000, 16_000)
            .expect("a valid tone")
            .take(len)
            .map(|s| i16::try_from(i32::from(s) * amplitude / 32767).expect("in range"))
            .collect()
    }

    #[test]
    fn a_sine_has_an_rms_of_its_peak_over_root_two() {
        let level = Level::of(&sine(16384, 1600)).expect("samples");
        assert_eq!(level.peak, 16384);
        assert!((11580..=11590).contains(&level.rms), "{}", level.rms);
    }

    #[test]
    fn a_half_scale_sine_is_nine_decibels_below_full_scale() {
        let level = Level::of(&sine(16384, 1600)).expect("samples");
        assert_eq!(level.dbfs(), Some(Decibels { tenths: -90 }));
        assert_eq!(
            level.dbfs().map(|db| db.to_string()).as_deref(),
            Some("-9.0 dBFS")
        );
    }

    #[test]
    fn each_halving_takes_about_six_decibels() {
        let half = Level::of(&sine(16384, 1600)).and_then(|l| l.dbfs());
        let quarter = Level::of(&sine(8192, 1600)).and_then(|l| l.dbfs());
        let (Some(half), Some(quarter)) = (half, quarter) else {
            panic!("both have a level");
        };
        // 20 log10(2) is 6.02; each level is rounded to a tenth on its own.
        assert!((60..=61).contains(&(half.tenths - quarter.tenths)));
    }

    #[test]
    fn silence_has_no_level_in_decibels() {
        assert_eq!(Level::of(&[0; 100]).and_then(|l| l.dbfs()), None);
        assert_eq!(Level::of(&[]), None);
    }

    #[test]
    fn the_loudest_square_wave_does_not_overflow() {
        let level =
            Level::of(&[i16::MIN, i16::MAX, i16::MIN, i16::MAX]).expect("samples");
        assert_eq!(level.peak, 32768);
        assert_eq!(level.dbfs(), Some(Decibels { tenths: 0 }));
    }
}
