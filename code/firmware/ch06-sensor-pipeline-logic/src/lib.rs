//! The Lab Monitor's first pipeline, without the chip: a simulated temperature
//! sensor, a moving-average filter, an alarm threshold with hysteresis, and the
//! messages the firmware's tasks pass between them (Chapter 6).
//!
//! Nothing here knows about tasks, channels or hardware, so it builds for the host
//! and for both chips, and `cargo test -p ch06-sensor-pipeline-logic` checks it on
//! your computer (Chapter 10 adds to those tests).

#![cfg_attr(not(test), no_std)]

mod filter;
mod sensor;
mod temperature;
mod threshold;

pub use filter::MovingAverage;
pub use sensor::{HEATER_PROFILE, SimulatedSensor, XorShift32};
pub use temperature::Temperature;
pub use threshold::{InvalidLimits, Threshold, Transition};

use core::fmt;

// ANCHOR: messages
/// One temperature and when it was measured, in milliseconds since sampling began.
/// The sampler sends raw readings to the filter, and the filter publishes
/// smoothed ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub at_ms: u32,
    pub value: Temperature,
}

/// An alarm raised or cleared, with the reading that caused it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alarm {
    pub transition: Transition,
    pub reading: Reading,
}

/// How often the sampler measures: faster while an alarm is raised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleRate {
    Normal,
    Fast,
}
// ANCHOR_END: messages

impl SampleRate {
    /// The time between two samples, in milliseconds.
    pub const fn period_ms(self) -> u32 {
        match self {
            Self::Normal => 100,
            Self::Fast => 50,
        }
    }
}

impl From<Transition> for SampleRate {
    fn from(transition: Transition) -> Self {
        match transition {
            Transition::Raised => Self::Fast,
            Transition::Cleared => Self::Normal,
        }
    }
}

impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (sampled at {} ms)", self.value, self.at_ms)
    }
}

impl fmt::Display for Alarm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "alarm {} at {}", self.transition, self.reading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alarm_samples_faster() {
        assert_eq!(SampleRate::from(Transition::Raised), SampleRate::Fast);
        assert_eq!(SampleRate::from(Transition::Cleared), SampleRate::Normal);
        assert!(SampleRate::Fast.period_ms() < SampleRate::Normal.period_ms());
    }

    #[test]
    fn a_reading_shows_its_value_and_time() {
        let reading = Reading {
            at_ms: 3400,
            value: Temperature::from_centi(2812),
        };
        assert_eq!(reading.to_string(), "28.12 °C (sampled at 3400 ms)");
        let alarm = Alarm {
            transition: Transition::Raised,
            reading,
        };
        assert_eq!(
            alarm.to_string(),
            "alarm raised at 28.12 °C (sampled at 3400 ms)"
        );
    }

    /// The whole pipeline at a fixed rate, as the firmware runs it before any alarm:
    /// the heater profile raises exactly one alarm and clears it once.
    #[test]
    fn the_heater_profile_raises_and_clears_one_alarm() {
        let mut sensor = SimulatedSensor::new(&HEATER_PROFILE, 30, 6);
        let mut filter = MovingAverage::<4>::new();
        let mut threshold = Threshold::new(
            Temperature::from_centi(2800),
            Temperature::from_centi(2700),
        )
        .expect("the limits are ordered");
        let alarms: Vec<(u32, Transition)> = (0..=9000)
            .step_by(100)
            .filter_map(|at_ms| {
                let value = filter.push(sensor.read(at_ms));
                threshold
                    .update(value)
                    .map(|transition| (at_ms, transition))
            })
            .collect();
        let [
            (raised_at, Transition::Raised),
            (cleared_at, Transition::Cleared),
        ] = alarms[..]
        else {
            panic!("expected one alarm, raised then cleared: {alarms:?}");
        };
        assert!(
            (3000..4000).contains(&raised_at),
            "raised at {raised_at} ms"
        );
        assert!(
            (5800..6800).contains(&cleared_at),
            "cleared at {cleared_at} ms"
        );
    }
}
