//! The bench's sensor, as the panel's settings change it: Chapter 6's simulated
//! sensor, its moving average, and an alarm whose limit and arming come from the
//! panel. The firmware's sensor task and the desktop program both drive it.

use ch06_sensor_pipeline_logic::{
    Alarm, HEATER_PROFILE, MovingAverage, Reading, SimulatedSensor, Temperature,
    Threshold,
};

use crate::links::{Setting, Status};

/// The sensor's noise and seed, as in Chapter 6.
const NOISE: i32 = 30;
const SEED: u32 = 6;

// ANCHOR: sensor
/// The sensor and its alarm.
pub struct BenchSensor {
    sensor: SimulatedSensor,
    average: MovingAverage<4>,
    alarm: Threshold,
    armed: bool,
}

/// An alarm above `limit` that clears a degree below it.
fn threshold(limit: Temperature) -> Threshold {
    let clear_below = Temperature::from_centi(limit.centi() - 100);
    Threshold::new(limit, clear_below).expect("a degree below the limit")
}

impl BenchSensor {
    /// The heater profile's sensor, with an alarm above `limit`, `armed` or not.
    pub fn new(limit: Temperature, armed: bool) -> Self {
        Self {
            sensor: SimulatedSensor::new(&HEATER_PROFILE, NOISE, SEED),
            average: MovingAverage::new(),
            alarm: threshold(limit),
            armed,
        }
    }

    /// Applies a setting from the panel. A new limit starts a new alarm, which is
    /// not raised until the next sample is above it.
    pub fn apply(&mut self, setting: Setting) {
        match setting {
            Setting::Limit(limit) => self.alarm = threshold(limit),
            Setting::Armed(armed) => self.armed = armed,
        }
    }

    /// Samples the sensor at `at_ms`: the status for the panel, and the alarm's
    /// transition, if the sample caused one. A disarmed alarm still follows the
    /// temperature, so that arming it shows at once whether it is raised.
    pub fn sample(&mut self, at_ms: u32) -> (Status, Option<Alarm>) {
        let value = self.average.push(self.sensor.read(at_ms));
        let reading = Reading { at_ms, value };
        let alarm = self.alarm.update(value).map(|transition| Alarm {
            transition,
            reading,
        });
        let status = Status {
            reading,
            alarm: self.armed && self.alarm.is_raised(),
        };
        (status, alarm)
    }
}
// ANCHOR_END: sensor
