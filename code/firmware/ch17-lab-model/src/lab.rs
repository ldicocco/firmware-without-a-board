//! The simulated lab: the dashboard's data until Chapter 25 reads real sensors. Each
//! quantity follows a profile over the lab's minutes, with a little noise, so every
//! run of the firmware, the desktop program and the tests sees the same morning.

use core::fmt;

use ch06_sensor_pipeline_logic::XorShift32;

use crate::{Quantity, Readings};

// ANCHOR: minute
/// A minute of the lab's clock, counted from 08:00. The dashboard's simulation
/// runs the lab sixty times faster than real time: a minute passes each second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Minute(pub u32);

impl Minute {
    /// The lab's clock starts at eight in the morning.
    const START: u32 = 8 * 60;

    pub const fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl fmt::Display for Minute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let of_day = (Self::START + self.0) % (24 * 60);
        write!(f, "{:02}:{:02}", of_day / 60, of_day % 60)
    }
}
// ANCHOR_END: minute

// ANCHOR: profiles
/// A profile: (minute, value) points, the minutes increasing, linear between them.
type Profile = [(u32, i32)];

/// A quiet hour, then someone reflows a board on the bench at 09:02: the air
/// warms by eight degrees and dries, and the supply current jumps while the
/// hot plate's controller switches on.
const TEMPERATURE: &Profile = &[
    (0, 2150),
    (60, 2240),
    (62, 2250),
    (68, 3050),
    (72, 3060),
    (80, 2400),
    (120, 2250),
];
const HUMIDITY: &Profile = &[
    (0, 4400),
    (30, 4620),
    (60, 4350),
    (64, 4200),
    (72, 3800),
    (90, 4300),
];
const PRESSURE: &Profile = &[(0, 101_320), (60, 101_250), (120, 101_190)];
const CURRENT: &Profile = &[
    (0, 11_800),
    (62, 12_000),
    (63, 46_000),
    (64, 45_000),
    (65, 13_000),
    (120, 12_500),
];

/// Each profile, and the noise either way, in hundredths.
const PROFILES: [(&Profile, i32); 4] = [
    (TEMPERATURE, 8),
    (HUMIDITY, 30),
    (PRESSURE, 10),
    (CURRENT, 250),
];
// ANCHOR_END: profiles

/// The profile's value at `minute`: linear between its points, flat beyond them.
fn at(profile: &Profile, minute: u32) -> i32 {
    let after = profile.partition_point(|&(m, _)| m <= minute);
    match (after.checked_sub(1).map(|i| profile[i]), profile.get(after)) {
        (Some((m0, v0)), Some(&(m1, v1))) => {
            let (span, into) = (i64::from(m1 - m0), i64::from(minute - m0));
            let value = i64::from(v0) + i64::from(v1 - v0) * into / span;
            i32::try_from(value).unwrap_or(v0)
        }
        (Some((_, v)), None) | (None, Some(&(_, v))) => v,
        (None, None) => 0,
    }
}

/// The lab, sampled once a minute.
pub struct Lab {
    rng: XorShift32,
}

impl Lab {
    pub const fn new(seed: u32) -> Self {
        Self {
            rng: XorShift32::new(seed),
        }
    }

    /// Every quantity at `minute`. The noise comes from one generator, so the
    /// same sequence of calls gives the same readings.
    pub fn sample(&mut self, minute: Minute) -> Readings {
        let mut readings = Readings::new(minute, [0; 4]);
        for (quantity, (profile, noise)) in Quantity::ALL.into_iter().zip(PROFILES) {
            let span = noise.unsigned_abs() * 2 + 1;
            let offset = i32::try_from(self.rng.next_u32() % span).unwrap_or(0) - noise;
            readings[quantity] = at(profile, minute.0) + offset;
        }
        readings
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::ToString;

    use super::*;

    #[test]
    fn the_clock_starts_at_eight() {
        assert_eq!(Minute(0).to_string(), "08:00");
        assert_eq!(Minute(62).to_string(), "09:02");
        assert_eq!(Minute(16 * 60).to_string(), "00:00");
    }

    #[test]
    fn profiles_are_linear_between_points_and_flat_beyond() {
        assert_eq!(at(TEMPERATURE, 0), 2150);
        assert_eq!(at(TEMPERATURE, 65), 2650);
        assert_eq!(at(TEMPERATURE, 500), 2250);
        assert_eq!(at(CURRENT, 63), 46_000);
    }

    #[test]
    fn noise_stays_within_its_bounds() {
        let mut lab = Lab::new(17);
        for minute in 0..200 {
            let readings = lab.sample(Minute(minute));
            for (quantity, (profile, noise)) in Quantity::ALL.into_iter().zip(PROFILES)
            {
                let error = readings[quantity] - at(profile, minute);
                assert!(error.abs() <= noise, "{quantity:?} at {minute}: {error}");
            }
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_morning() {
        let (mut a, mut b) = (Lab::new(17), Lab::new(17));
        assert!((0..80).all(|m| a.sample(Minute(m)) == b.sample(Minute(m))));
    }
}
