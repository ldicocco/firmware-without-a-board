//! What the lab is like, moment by moment: the conditions the sensors measure,
//! scripted against emulated time.

use std::time::Duration;

// ANCHOR: conditions
/// The lab as the sensor board sees it at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conditions {
    /// The air, in °C: the AHT20, the BMP280 and the AMG8833's own board.
    pub air: f64,
    /// Relative humidity, in %: the AHT20.
    pub humidity: f64,
    /// Air pressure, in hPa: the BMP280.
    pub pressure: f64,
    /// The bench supply's voltage and current: the INA226.
    pub supply_volts: f64,
    pub supply_milliamps: f64,
    /// The light on the TCS34725, in counts of its clear channel per 2.4 ms
    /// integration cycle at a gain of 1 (at most 1,024). A lamp's light: the
    /// red, green and blue channels see 40, 35 and 25 % of it.
    pub light: u16,
    /// The surface the AMG8833 looks at, in °C: a bench, or a hot plate on it.
    pub surface: f64,
}

/// A quiet lab in the morning.
impl Default for Conditions {
    fn default() -> Self {
        Self {
            air: 21.5,
            humidity: 45.0,
            pressure: 1013.25,
            supply_volts: 12.0,
            supply_milliamps: 120.0,
            light: 400,
            surface: 21.5,
        }
    }
}
// ANCHOR_END: conditions

impl Conditions {
    /// The conditions a `fraction` of the way from `self` to `to`.
    fn toward(&self, to: &Self, fraction: f64) -> Self {
        let mix = |from: f64, to: f64| from + (to - from) * fraction;
        let light = mix(f64::from(self.light), f64::from(to.light)).round();
        Self {
            air: mix(self.air, to.air),
            humidity: mix(self.humidity, to.humidity),
            pressure: mix(self.pressure, to.pressure),
            supply_volts: mix(self.supply_volts, to.supply_volts),
            supply_milliamps: mix(self.supply_milliamps, to.supply_milliamps),
            // Between two counts, so it fits a `u16`; `as` saturates anyway.
            light: light as u16,
            surface: mix(self.surface, to.surface),
        }
    }
}

// ANCHOR: environment
/// Conditions over emulated time: points in time with the conditions there,
/// and straight lines between them. Before the first point and after the last,
/// the conditions stay as they are there.
#[derive(Clone, Debug, PartialEq)]
pub struct Environment {
    /// In order of time; the first at power-on.
    points: Vec<(Duration, Conditions)>,
}

impl Environment {
    /// The same conditions for the whole run.
    pub fn steady(conditions: Conditions) -> Self {
        Self {
            points: vec![(Duration::ZERO, conditions)],
        }
    }

    /// Changes the conditions gradually from the last point to what `change`
    /// makes of them, arriving at `at`. A point at the last one's time is a
    /// step. A point earlier than the last one is taken at the last one's time.
    #[must_use]
    pub fn then(
        mut self,
        at: Duration,
        change: impl FnOnce(Conditions) -> Conditions,
    ) -> Self {
        let &(last_at, last) = self.points.last().expect("an environment has a point");
        self.points.push((at.max(last_at), change(last)));
        self
    }

    /// Keeps the conditions as they are until `at`: the start of the next
    /// change.
    #[must_use]
    pub fn hold_until(self, at: Duration) -> Self {
        self.then(at, |conditions| conditions)
    }

    /// The conditions at `t` since power-on.
    pub fn at(&self, t: Duration) -> Conditions {
        let next = self.points.partition_point(|&(at, _)| at <= t);
        let before = next.checked_sub(1).and_then(|i| self.points.get(i));
        match (before, self.points.get(next)) {
            (Some(&(from_at, from)), Some(&(to_at, to))) => {
                let fraction =
                    (t - from_at).as_secs_f64() / (to_at - from_at).as_secs_f64();
                from.toward(&to, fraction)
            }
            (Some(&(_, last)), None) => last,
            (None, Some(&(_, first))) => first,
            (None, None) => Conditions::default(),
        }
    }
}
// ANCHOR_END: environment

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    #[test]
    fn steady_stays() {
        let steady = Environment::steady(Conditions::default());
        assert_eq!(steady.at(Duration::ZERO), Conditions::default());
        assert_eq!(steady.at(secs(1e6)), Conditions::default());
    }

    #[test]
    fn ramps_holds_and_steps() {
        let lab = Environment::steady(Conditions::default())
            .hold_until(secs(2.0))
            .then(secs(6.0), |c| Conditions {
                air: 29.5,
                light: 800,
                ..c
            })
            .then(secs(6.0), |c| Conditions {
                supply_milliamps: 650.0,
                ..c
            });
        assert_eq!(lab.at(secs(1.0)).air, 21.5);
        assert_eq!(lab.at(secs(2.0)).air, 21.5);
        assert!((lab.at(secs(4.0)).air - 25.5).abs() < 1e-9);
        assert_eq!(lab.at(secs(4.0)).light, 600);
        assert_eq!(lab.at(secs(5.999)).supply_milliamps, 120.0);
        assert_eq!(lab.at(secs(6.0)).supply_milliamps, 650.0);
        assert_eq!(lab.at(secs(60.0)).air, 29.5);
    }

    #[test]
    fn an_earlier_point_is_a_step_at_the_last_one() {
        let lab = Environment::steady(Conditions::default())
            .hold_until(secs(3.0))
            .then(secs(1.0), |c| Conditions { air: 40.0, ..c });
        assert_eq!(lab.at(secs(2.9)).air, 21.5);
        assert_eq!(lab.at(secs(3.0)).air, 40.0);
    }
}
