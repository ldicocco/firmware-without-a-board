//! Making a tone in whole numbers: a quarter of a sine in a table, a phase that
//! steps around the circle at any frequency, and notes with soft edges.

use ch06_sensor_pipeline_logic::Transition;

// ANCHOR: sine
/// A quarter of a full-scale sine, 64 steps and the peak: `32767 * sin(π/2 * i/64)`.
/// The other three quarters are the same values mirrored and negated.
const QUARTER: [i16; 65] = [
    0, 804, 1608, 2410, 3212, 4011, 4808, 5602, 6393, 7179, 7962, 8739, 9512, 10278,
    11039, 11793, 12539, 13279, 14010, 14732, 15446, 16151, 16846, 17530, 18204, 18868,
    19519, 20159, 20787, 21403, 22005, 22594, 23170, 23731, 24279, 24811, 25329, 25832,
    26319, 26790, 27245, 27683, 28105, 28510, 28898, 29268, 29621, 29956, 30273, 30571,
    30852, 31113, 31356, 31580, 31785, 31971, 32137, 32285, 32412, 32521, 32609, 32678,
    32728, 32757, 32767,
];

/// A full-scale sine at `phase`, where the whole `u32` range is one turn. The top
/// two bits pick the quarter, the next six the step within it.
pub fn sine(phase: u32) -> i16 {
    let [top, ..] = phase.to_be_bytes();
    let step = usize::from(top & 0x3f);
    match top >> 6 {
        0 => QUARTER[step],
        1 => QUARTER[64 - step],
        2 => -QUARTER[step],
        _ => -QUARTER[64 - step],
    }
}
// ANCHOR_END: sine

// ANCHOR: oscillator
/// A sine at a fixed frequency: the phase advances by `hz / rate` of a turn per
/// sample, in 32-bit fixed point, and wraps around by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Oscillator {
    phase: u32,
    step: u32,
}

impl Oscillator {
    /// `None` unless `hz` is below half of `rate_hz`, the highest frequency a
    /// sample rate can carry.
    pub fn new(hz: u32, rate_hz: u32) -> Option<Self> {
        if hz.checked_mul(2)? >= rate_hz {
            return None;
        }
        let step = (u64::from(hz) << 32) / u64::from(rate_hz);
        Some(Self {
            phase: 0,
            step: u32::try_from(step).ok()?,
        })
    }
}

impl Iterator for Oscillator {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        let sample = sine(self.phase);
        self.phase = self.phase.wrapping_add(self.step);
        Some(sample)
    }
}
// ANCHOR_END: oscillator

// ANCHOR: notes
/// A tone at `hz` for `ms`, or a rest when `hz` is zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    pub hz: u32,
    pub ms: u32,
}

const fn tone(hz: u32, ms: u32) -> Note {
    Note { hz, ms }
}

const fn rest(ms: u32) -> Note {
    Note { hz: 0, ms }
}

/// Falling pairs, three times: urgent without being shrill.
const RAISED: &[Note] = &[
    tone(880, 150),
    rest(50),
    tone(660, 150),
    rest(150),
    tone(880, 150),
    rest(50),
    tone(660, 150),
    rest(150),
    tone(880, 150),
    rest(50),
    tone(660, 150),
    rest(150),
];
/// One rising pair: all clear.
const CLEARED: &[Note] = &[tone(660, 100), rest(50), tone(880, 200)];

/// What the speaker says when the alarm changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    AlarmRaised,
    AlarmCleared,
}

impl Chime {
    pub const fn notes(self) -> &'static [Note] {
        match self {
            Chime::AlarmRaised => RAISED,
            Chime::AlarmCleared => CLEARED,
        }
    }

    pub fn duration_ms(self) -> u32 {
        self.notes().iter().map(|note| note.ms).sum()
    }
}

impl From<Transition> for Chime {
    fn from(transition: Transition) -> Self {
        match transition {
            Transition::Raised => Chime::AlarmRaised,
            Transition::Cleared => Chime::AlarmCleared,
        }
    }
}
// ANCHOR_END: notes

// ANCHOR: sound
/// How long a tone takes to rise from silence and fall back. A tone that starts or
/// stops at full height clicks.
const RAMP_MS: u32 = 5;

/// The samples of a list of notes at one rate and volume, each tone shaped by a
/// short linear ramp at both ends.
#[derive(Clone, Debug)]
pub struct Sound {
    notes: core::slice::Iter<'static, Note>,
    rate_hz: u32,
    volume: i16,
    /// The note being played: its oscillator (none for a rest), its length and how
    /// far into it we are, in samples.
    oscillator: Option<Oscillator>,
    length: u32,
    played: u32,
}

impl Sound {
    /// `volume` is the peak sample value, at most `i16::MAX`.
    pub fn new(notes: &'static [Note], rate_hz: u32, volume: i16) -> Self {
        Self {
            notes: notes.iter(),
            rate_hz,
            volume,
            oscillator: None,
            length: 0,
            played: 0,
        }
    }

    pub fn chime(chime: Chime, rate_hz: u32, volume: i16) -> Self {
        Self::new(chime.notes(), rate_hz, volume)
    }

    /// The samples `ms` milliseconds take at the sound's rate.
    fn samples(&self, ms: u32) -> u32 {
        let samples = u64::from(self.rate_hz) * u64::from(ms) / 1000;
        u32::try_from(samples).unwrap_or(u32::MAX)
    }
}

impl Iterator for Sound {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        while self.played == self.length {
            let note = self.notes.next()?;
            self.oscillator =
                Oscillator::new(note.hz, self.rate_hz).filter(|_| note.hz > 0);
            self.length = self.samples(note.ms);
            self.played = 0;
        }
        let ramp = self.samples(RAMP_MS).max(1);
        let edge = self.played.min(self.length - self.played - 1).min(ramp);
        self.played += 1;
        let Some(oscillator) = self.oscillator.as_mut() else {
            return Some(0);
        };
        let sample = i32::from(oscillator.next()?);
        let shaped = sample * i32::from(self.volume) / i32::from(i16::MAX)
            * i32::try_from(edge).unwrap_or(0)
            / i32::try_from(ramp).unwrap_or(1);
        Some(i16::try_from(shaped).unwrap_or(0))
    }
}
// ANCHOR_END: sound

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The frequency of a clean tone: whole periods between its first and last
    /// rising zero crossing, over the time between them.
    fn frequency(samples: &[i16], rate_hz: u32) -> u32 {
        let rising: Vec<usize> = samples
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[0] < 0 && pair[1] >= 0)
            .map(|(i, _)| i)
            .collect();
        let (Some(first), Some(last)) = (rising.first(), rising.last()) else {
            return 0;
        };
        let (periods, span) = (rising.len() - 1, last - first);
        let rate = usize::try_from(rate_hz).expect("a small rate");
        u32::try_from((periods * rate + span / 2) / span.max(1))
            .expect("a small frequency")
    }

    #[test]
    fn the_four_quarters_of_the_sine() {
        assert_eq!(sine(0), 0);
        assert_eq!(sine(1 << 30), 32767);
        assert_eq!(sine(2 << 30), 0);
        assert_eq!(sine(3 << 30), -32767);
    }

    #[test]
    fn an_oscillator_makes_its_frequency() {
        let samples: Vec<i16> = Oscillator::new(880, 16_000)
            .expect("below half the rate")
            .take(16_000)
            .collect();
        assert_eq!(frequency(&samples, 16_000), 880);
        // The phase lands on the table's peak only now and then: near it is enough.
        assert!(samples.iter().max().is_some_and(|&peak| peak >= 32700));
    }

    #[test]
    fn frequencies_from_half_the_rate_are_refused() {
        assert!(Oscillator::new(8_000, 16_000).is_none());
        assert!(Oscillator::new(7_999, 16_000).is_some());
    }

    #[test]
    fn a_chime_lasts_as_long_as_its_notes() {
        let sound: Vec<i16> = Sound::chime(Chime::AlarmRaised, 16_000, 8192).collect();
        assert_eq!(Chime::AlarmRaised.duration_ms(), 1500);
        assert_eq!(sound.len(), 16 * 1500);
        assert_eq!(Chime::AlarmCleared.duration_ms(), 350);
    }

    #[test]
    fn each_tone_starts_and_ends_in_silence_and_peaks_at_the_volume() {
        let sound: Vec<i16> = Sound::chime(Chime::AlarmCleared, 16_000, 8192).collect();
        let first = &sound[..16 * 100];
        assert_eq!((first[0], first[first.len() - 1]), (0, 0));
        let peak = first.iter().map(|s| s.unsigned_abs()).max();
        assert!(peak.is_some_and(|p| (8100..=8192).contains(&p)), "{peak:?}");
        assert!(
            sound[16 * 100..16 * 150].iter().all(|&s| s == 0),
            "the rest"
        );
        assert!(frequency(first, 16_000).abs_diff(660) <= 1);
    }

    #[test]
    fn alarm_transitions_become_chimes() {
        assert_eq!(Chime::from(Transition::Raised), Chime::AlarmRaised);
        assert_eq!(Chime::from(Transition::Cleared), Chime::AlarmCleared);
    }

    proptest! {
        #[test]
        fn the_second_half_of_the_turn_mirrors_the_first(phase in 0..(1_u32 << 31)) {
            prop_assert_eq!(sine(phase + (1 << 31)), -sine(phase));
        }

        #[test]
        fn a_sound_never_exceeds_its_volume(volume in 0..=i16::MAX) {
            let sound = Sound::chime(Chime::AlarmCleared, 8_000, volume);
            for sample in sound {
                prop_assert!(sample.unsigned_abs() <= volume.unsigned_abs());
            }
        }
    }
}
