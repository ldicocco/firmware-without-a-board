//! The Lab Monitor's over-temperature alarm fed by a real thermometer: the TMP102's
//! readings, smoothed and checked against two limits, and a sensor that stops
//! answering (Chapter 10). Chapter 6's filter and threshold do the work; this crate
//! adds the conversion from the TMP102's unit and the rule for a lost sensor.
//!
//! It knows nothing about buses, tasks or time sources, so the same decisions are
//! tested here on the host and, in the firmware, in the emulator.

#![cfg_attr(not(test), no_std)]

use ch06_sensor_pipeline_logic::{
    Alarm, MovingAverage, Reading, Temperature, Threshold,
};

// ANCHOR: monitor
/// How many reads in a row may fail before the sensor counts as lost. One failed
/// read can be a glitch on the bus; three in a row are a sensor that is gone.
pub const MISSES_BEFORE_LOST: u8 = 3;

/// The pipeline's temperature, in hundredths of a degree, from the TMP102's
/// sixteenths. A sixteenth is 6.25 hundredths, so the division rounds toward zero.
pub fn pipeline_temperature(temperature: ch09_tmp102::Temperature) -> Temperature {
    Temperature::from_centi(i32::from(temperature.sixteenths()) * 100 / 16)
}

/// What one successful read changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measured {
    /// The smoothed reading.
    pub reading: Reading,
    /// The alarm this reading raised or cleared, if it did.
    pub alarm: Option<Alarm>,
    /// Whether this read ended an outage: the sensor was lost and answers again.
    pub recovered: bool,
}

/// Every decision the alarm makes, from one read to the next.
#[derive(Clone, Debug)]
pub struct Monitor {
    filter: MovingAverage<4>,
    threshold: Threshold,
    /// Failed reads since the last good one.
    misses: u8,
}

impl Monitor {
    pub const fn new(threshold: Threshold) -> Self {
        Self {
            filter: MovingAverage::new(),
            threshold,
            misses: 0,
        }
    }

    /// A temperature read at `at_ms`.
    pub fn measured(
        &mut self,
        at_ms: u32,
        temperature: ch09_tmp102::Temperature,
    ) -> Measured {
        let recovered = self.is_lost();
        if recovered {
            // Readings from before the outage say nothing about now.
            self.filter = MovingAverage::new();
        }
        self.misses = 0;
        let value = self.filter.push(pipeline_temperature(temperature));
        let reading = Reading { at_ms, value };
        let alarm = self.threshold.update(value).map(|transition| Alarm {
            transition,
            reading,
        });
        Measured {
            reading,
            alarm,
            recovered,
        }
    }

    /// A read that failed. Returns `true` on the miss that makes the sensor lost,
    /// and on that one only, so an outage is reported once.
    pub fn missed(&mut self) -> bool {
        self.misses = self.misses.saturating_add(1);
        self.misses == MISSES_BEFORE_LOST
    }
    // ANCHOR_END: monitor

    pub fn is_lost(&self) -> bool {
        self.misses >= MISSES_BEFORE_LOST
    }

    pub fn threshold(&self) -> &Threshold {
        &self.threshold
    }
}

// ANCHOR: tests
#[cfg(test)]
mod tests {
    use super::*;
    use ch06_sensor_pipeline_logic::Transition;

    const fn celsius(degrees: i8) -> ch09_tmp102::Temperature {
        ch09_tmp102::Temperature::from_celsius(degrees)
    }

    fn monitor() -> Monitor {
        let raise_above = Temperature::from_centi(2800);
        let clear_below = Temperature::from_centi(2700);
        Monitor::new(Threshold::new(raise_above, clear_below).expect("ordered"))
    }

    #[test]
    fn converts_sixteenths_toward_zero() {
        let centi = |sixteenths| {
            let tmp102 = ch09_tmp102::Temperature::from_sixteenths(sixteenths);
            pipeline_temperature(tmp102).centi()
        };
        assert_eq!(centi(400), 2500);
        assert_eq!(centi(1), 6);
        assert_eq!(centi(-1), -6);
        assert_eq!(centi(i16::MIN), -204_800);
    }

    #[test]
    fn a_step_to_30_degrees_raises_on_the_third_read() {
        let mut monitor = monitor();
        for at_ms in [250, 500, 750, 1000] {
            assert_eq!(monitor.measured(at_ms, celsius(25)).alarm, None);
        }
        // The window fills with 30 °C: 26.25, 27.50, 28.75 °C.
        let alarms: Vec<_> = [1250, 1500, 1750]
            .map(|at_ms| monitor.measured(at_ms, celsius(30)).alarm)
            .into_iter()
            .collect();
        let [None, None, Some(alarm)] = alarms[..] else {
            panic!("expected an alarm on the third read: {alarms:?}");
        };
        assert_eq!(alarm.transition, Transition::Raised);
        assert_eq!(alarm.reading.value, Temperature::from_centi(2875));
    }

    #[test]
    fn three_failed_reads_lose_the_sensor_once() {
        let mut monitor = monitor();
        monitor.measured(250, celsius(25));
        let lost: Vec<bool> = (0..5).map(|_| monitor.missed()).collect();
        assert_eq!(lost, [false, false, true, false, false]);
        assert!(monitor.is_lost());
    }

    #[test]
    fn a_single_failed_read_is_forgiven() {
        let mut monitor = monitor();
        monitor.measured(250, celsius(25));
        assert!(!monitor.missed());
        assert!(!monitor.missed());
        let measured = monitor.measured(1000, celsius(25));
        assert!(!measured.recovered);
        assert!(
            !monitor.missed(),
            "the count starts again after a good read"
        );
    }

    #[test]
    fn after_an_outage_the_filter_starts_afresh() {
        let mut monitor = monitor();
        (0..4).for_each(|n| {
            monitor.measured(n * 250, celsius(20));
        });
        (0..3).for_each(|_| {
            monitor.missed();
        });
        // Without the restart the mean would still remember 20 °C: 21.25 °C.
        let measured = monitor.measured(2000, celsius(25));
        assert!(measured.recovered);
        assert_eq!(measured.reading.value, Temperature::from_centi(2500));
    }

    #[test]
    fn the_alarm_survives_an_outage() {
        let mut monitor = monitor();
        (0..4).for_each(|n| {
            monitor.measured(n * 250, celsius(30));
        });
        assert!(monitor.threshold().is_raised());
        (0..3).for_each(|_| {
            monitor.missed();
        });
        let measured = monitor.measured(2000, celsius(30));
        assert!(measured.recovered && measured.alarm.is_none());
        assert!(monitor.threshold().is_raised());
    }
}
// ANCHOR_END: tests
