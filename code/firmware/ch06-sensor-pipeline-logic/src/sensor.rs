//! A simulated temperature sensor: a profile over time plus noise from a seeded
//! generator, so every run produces the same samples.

use crate::Temperature;

// ANCHOR: profile
/// A lab bench with a heater: 22 °C for a second, up to 30 °C over three seconds,
/// held for a second, then back to 22 °C over three seconds. Points are
/// (milliseconds, temperature), with the times strictly increasing.
pub const HEATER_PROFILE: [(u32, Temperature); 5] = [
    (0, Temperature::from_centi(2200)),
    (1000, Temperature::from_centi(2200)),
    (4000, Temperature::from_centi(3000)),
    (5000, Temperature::from_centi(3000)),
    (8000, Temperature::from_centi(2200)),
];
// ANCHOR_END: profile

/// Marsaglia's xorshift32: a tiny pseudo-random generator, good enough for noise and
/// the same on every chip.
#[derive(Clone, Debug)]
pub struct XorShift32(u32);

impl XorShift32 {
    /// A generator started from `seed`. Zero would only ever produce zeros, so it is
    /// replaced by a fixed non-zero seed.
    pub const fn new(seed: u32) -> Self {
        Self(if seed == 0 { 0x9e37_79b9 } else { seed })
    }

    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
}

// ANCHOR: sensor
/// A sensor that follows a profile and adds noise of up to `noise` hundredths of a
/// degree either way.
#[derive(Clone, Debug)]
pub struct SimulatedSensor {
    profile: &'static [(u32, Temperature)],
    noise: i32,
    rng: XorShift32,
}

impl SimulatedSensor {
    pub const fn new(
        profile: &'static [(u32, Temperature)],
        noise: i32,
        seed: u32,
    ) -> Self {
        Self {
            profile,
            noise,
            rng: XorShift32::new(seed),
        }
    }

    /// The profile's temperature at `at_ms`, without noise: interpolated between
    /// two points, and the last point's value after the profile ends.
    pub fn true_value(&self, at_ms: u32) -> Temperature {
        let segment = self.profile.windows(2).find(|pair| at_ms < pair[1].0);
        match segment {
            Some(&[(t0, v0), (t1, v1)]) => {
                let done = i64::from(at_ms.saturating_sub(t0));
                let span = i64::from(t1 - t0);
                let delta = i64::from(v1.centi() - v0.centi());
                let step = (delta * done).checked_div(span).unwrap_or_default();
                let centi = i64::from(v0.centi()) + step;
                Temperature::from_centi(
                    i32::try_from(centi).expect("lies between two i32 temperatures"),
                )
            }
            _ => self
                .profile
                .last()
                .map(|&(_, value)| value)
                .unwrap_or_default(),
        }
    }

    /// One sample at `at_ms`: the profile's value plus noise.
    pub fn read(&mut self, at_ms: u32) -> Temperature {
        // The generator's top byte as a signed number, -128 to 127, scaled to the
        // noise amplitude.
        let [top, ..] = self.rng.next_u32().to_be_bytes();
        let unit = i32::from(i8::from_be_bytes([top]));
        let noise = unit * self.noise / 128;
        Temperature::from_centi(self.true_value(at_ms).centi() + noise)
    }
}
// ANCHOR_END: sensor

#[cfg(test)]
mod tests {
    use super::*;

    const fn t(centi: i32) -> Temperature {
        Temperature::from_centi(centi)
    }

    #[test]
    fn follows_the_profile_between_and_after_its_points() {
        let sensor = SimulatedSensor::new(&HEATER_PROFILE, 0, 1);
        assert_eq!(sensor.true_value(0), t(2200));
        assert_eq!(sensor.true_value(1000), t(2200));
        assert_eq!(sensor.true_value(2500), t(2600));
        assert_eq!(sensor.true_value(4000), t(3000));
        assert_eq!(sensor.true_value(6500), t(2600));
        assert_eq!(sensor.true_value(8000), t(2200));
        assert_eq!(sensor.true_value(60_000), t(2200));
    }

    #[test]
    fn noise_stays_within_its_amplitude() {
        let mut sensor = SimulatedSensor::new(&HEATER_PROFILE, 30, 7);
        for at_ms in (0..10_000).step_by(10) {
            let error = sensor.read(at_ms).centi() - sensor.true_value(at_ms).centi();
            assert!((-30..=30).contains(&error), "{error} at {at_ms} ms");
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_samples() {
        let samples = |seed| {
            let mut sensor = SimulatedSensor::new(&HEATER_PROFILE, 30, seed);
            (0..100).map(|n| sensor.read(n * 100)).collect::<Vec<_>>()
        };
        assert_eq!(samples(6), samples(6));
        assert_ne!(samples(6), samples(7));
    }

    #[test]
    fn a_zero_seed_still_produces_noise() {
        let mut rng = XorShift32::new(0);
        assert_ne!(rng.next_u32(), 0);
    }
}
