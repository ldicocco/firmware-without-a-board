//! The lab task's work, without the task: the simulated lab, its alarms and its
//! clock, the commands the panel sends, and the state the panel shows.

use core::fmt;

use ch06_sensor_pipeline_logic::Temperature;
use heapless::Vec;

use crate::{
    Alarm, AlarmId, Alarms, Event, History, Lab, Limit, Minute, Quantity, Readings,
};

/// How many alarms the log keeps.
pub const LOG: usize = 6;

/// The temperature alarm clears a degree below its limit.
const TEMPERATURE_MARGIN: i32 = 100;

/// The supply's limit is fixed: 400 mA, cleared below 350 mA.
const CURRENT_LIMIT: Limit = Limit {
    above: 40_000,
    margin: 5_000,
};

// ANCHOR: messages
/// What the panel asks of the lab task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Acknowledge(AlarmId),
    /// The temperature alarm's limit, in hundredths of a degree.
    Limit(i32),
    Armed(bool),
}

/// The alarms and settings, as the lab task holds them. The task publishes a
/// copy after every change; the panel shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LabState {
    /// Newest first.
    pub alarms: Vec<Alarm, LOG>,
    pub limit: i32,
    pub armed: bool,
}
// ANCHOR_END: messages

impl LabState {
    /// Whether `quantity` has an alarm that has not cleared.
    pub fn alert(&self, quantity: Quantity) -> bool {
        self.alarms
            .iter()
            .any(|alarm| alarm.quantity == quantity && !alarm.cleared)
    }

    pub fn unacknowledged(&self) -> usize {
        self.alarms
            .iter()
            .filter(|alarm| !alarm.acknowledged)
            .count()
    }
}

// ANCHOR: bench
/// The lab, its alarms and its clock.
pub struct Bench {
    lab: Lab,
    alarms: Alarms<LOG>,
    now: Minute,
}

impl Bench {
    /// A lab whose temperature alarm is raised above `limit`, `armed` or not.
    pub fn new(seed: u32, limit: i32, armed: bool) -> Self {
        let temperature = Limit {
            above: limit,
            margin: TEMPERATURE_MARGIN,
        };
        Self {
            lab: Lab::new(seed),
            alarms: Alarms::new(
                [Some(temperature), None, None, Some(CURRENT_LIMIT)],
                armed,
            ),
            now: Minute(0),
        }
    }

    /// Fills `history` with the minutes before the program started, without
    /// alarms: what a panel that kept its history across a restart would read
    /// back.
    pub fn backfill<const N: usize>(&mut self, history: &mut History<N>) {
        for _ in 0..N {
            history.push(self.lab.sample(self.now));
            self.now = self.now.next();
        }
    }

    /// The next minute's readings, and the alarms they raised or cleared.
    pub fn tick(&mut self) -> (Readings, Vec<Event, 4>) {
        let readings = self.lab.sample(self.now);
        self.now = self.now.next();
        let events = self.alarms.check(&readings);
        (readings, events)
    }

    /// Applies a command from the panel; false if it changed nothing.
    pub fn apply(&mut self, command: Command) -> bool {
        match command {
            Command::Acknowledge(id) => self.alarms.acknowledge(id),
            Command::Limit(above) => {
                let limit = Limit {
                    above,
                    margin: TEMPERATURE_MARGIN,
                };
                self.alarms.set_limit(Quantity::Temperature, Some(limit));
                true
            }
            Command::Armed(armed) => {
                self.alarms.set_armed(armed);
                true
            }
        }
    }

    pub fn state(&self) -> LabState {
        LabState {
            alarms: self.alarms.log().iter().copied().collect(),
            limit: self
                .alarms
                .limit(Quantity::Temperature)
                .map_or(0, |limit| limit.above),
            armed: self.alarms.armed(),
        }
    }
}
// ANCHOR_END: bench

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Acknowledge(id) => write!(f, "acknowledge alarm {}", id.0),
            Self::Limit(centi) => {
                write!(f, "limit {}", Temperature::from_centi(*centi))
            }
            Self::Armed(true) => f.write_str("armed"),
            Self::Armed(false) => f.write_str("disarmed"),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::{String, ToString};
    use std::vec::Vec;

    use super::*;

    /// Every alarm event of the simulated morning, from 09:00 to 09:30.
    fn morning(bench: &mut Bench) -> Vec<String> {
        let mut history = History::<60>::new();
        bench.backfill(&mut history);
        (0..30)
            .flat_map(|_| bench.tick().1)
            .map(|event| event.to_string())
            .collect()
    }

    #[test]
    fn the_morning_raises_the_current_then_the_temperature() {
        let events = morning(&mut Bench::new(17, 2800, true));
        assert_eq!(
            events,
            [
                "alarm 1 raised: 09:03 Supply current 458 mA",
                "alarm 1 cleared",
                "alarm 2 raised: 09:07 Temperature 29.2 °C",
                "alarm 2 cleared",
            ],
            "{events:#?}"
        );
    }

    #[test]
    fn disarmed_the_morning_is_quiet() {
        assert!(morning(&mut Bench::new(17, 2800, false)).is_empty());
    }

    #[test]
    fn commands_change_the_published_state() {
        let mut bench = Bench::new(17, 2800, true);
        morning(&mut bench);
        assert_eq!(bench.state().unacknowledged(), 2);
        assert!(bench.apply(Command::Acknowledge(AlarmId(2))));
        assert!(!bench.apply(Command::Acknowledge(AlarmId(9))));
        bench.apply(Command::Limit(2600));
        bench.apply(Command::Armed(false));
        let state = bench.state();
        assert_eq!(
            (state.limit, state.armed, state.unacknowledged()),
            (2600, false, 1)
        );
        assert_eq!(Command::Limit(2600).to_string(), "limit 26.00 °C");
    }
}
