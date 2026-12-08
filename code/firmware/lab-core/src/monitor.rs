//! The lab task's state: Chapter 17's alarms on the sensors' readings, with the
//! temperature limit kept in Chapter 21's settings, and the commands from the
//! panel and the network that change them.

use ch17_lab_model::{
    Alarms, Command, Event, LOG, LabState, Limit, Minute, Quantity, Readings,
};
use ch21_storage_logic::Settings;
use ch21_storage_logic::event::Event as Logged;
use heapless::Vec;

use crate::Sample;

/// The temperature alarm clears a degree below its limit.
const TEMPERATURE_MARGIN: i32 = 100;

/// The bench supply's limit is fixed: 500 mA, cleared below 450 mA.
const CURRENT_LIMIT: Limit = Limit {
    above: 50_000,
    margin: 5_000,
};

// ANCHOR: monitor
/// Which alarms the sensors that answered at start-up can feed: a quantity
/// nobody measures gets no limit, rather than an alarm on zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Present {
    /// The AHT20: temperature and humidity.
    pub air: bool,
    /// The INA226: the bench supply's current.
    pub supply: bool,
}

/// The Lab Monitor's state, as the lab task holds it.
pub struct Monitor {
    alarms: Alarms<LOG>,
    settings: Settings,
    present: Present,
    /// The lab's clock: one minute per sample, as in Chapters 17 and 24.
    minute: Minute,
}

/// What a command did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    /// Nothing changed: the alarm was acknowledged already, say.
    Unchanged,
    /// The alarms changed; nothing to keep.
    Changed,
    /// The settings changed: these are to be saved.
    Save(Settings),
    /// The settings would be out of range.
    Refused,
}
// ANCHOR_END: monitor

impl Monitor {
    pub fn new(settings: Settings, present: Present, armed: bool) -> Self {
        let mut monitor = Self {
            alarms: Alarms::new([None; 4], armed),
            settings,
            present,
            minute: Minute::default(),
        };
        monitor.set_limits();
        monitor
    }

    fn set_limits(&mut self) {
        let temperature = Limit {
            above: i32::from(self.settings.alarm_high),
            margin: TEMPERATURE_MARGIN,
        };
        let present = self.present;
        self.alarms
            .set_limit(Quantity::Temperature, present.air.then_some(temperature));
        self.alarms
            .set_limit(Quantity::Current, present.supply.then_some(CURRENT_LIMIT));
    }

    // ANCHOR: observe
    /// Takes the next minute's sample: its readings, and the alarms they
    /// raised or cleared.
    pub fn observe(&mut self, sample: &Sample) -> (Readings, Vec<Event, 4>) {
        let readings = sample.readings(self.minute);
        self.minute = self.minute.next();
        let events = self.alarms.check(&readings);
        (readings, events)
    }
    // ANCHOR_END: observe

    // ANCHOR: apply
    /// Applies a command from the panel or the network. A new limit goes
    /// through the settings' own check, so the network cannot set what the
    /// flash would refuse to keep.
    pub fn apply(&mut self, command: Command) -> Applied {
        match command {
            Command::Acknowledge(id) => {
                if self.alarms.acknowledge(id) {
                    Applied::Changed
                } else {
                    Applied::Unchanged
                }
            }
            Command::Armed(armed) if armed == self.alarms.armed() => Applied::Unchanged,
            Command::Armed(armed) => {
                self.alarms.set_armed(armed);
                Applied::Changed
            }
            Command::Limit(above) => {
                let Ok(alarm_high) = i16::try_from(above) else {
                    return Applied::Refused;
                };
                if alarm_high == self.settings.alarm_high {
                    return Applied::Unchanged;
                }
                let wanted = Settings {
                    alarm_high,
                    ..self.settings.clone()
                };
                match wanted.checked() {
                    (checked, repairs) if repairs.is_empty() => {
                        self.settings = checked.clone();
                        self.set_limits();
                        Applied::Save(checked)
                    }
                    _ => Applied::Refused,
                }
            }
        }
    }
    // ANCHOR_END: apply

    /// The alarms and settings, for the panel.
    pub fn state(&self) -> LabState {
        LabState {
            alarms: self.alarms.log().iter().copied().collect(),
            limit: i32::from(self.settings.alarm_high),
            armed: self.alarms.armed(),
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn minute(&self) -> Minute {
        self.minute
    }
}

// ANCHOR: logged
/// The event for Chapter 21's log, which keeps the temperature's alarms.
pub fn logged(event: &Event) -> Option<Logged> {
    match event {
        Event::Raised(alarm) if alarm.quantity == Quantity::Temperature => {
            let value = i16::try_from(alarm.value).unwrap_or(i16::MAX);
            Some(Logged::AlarmRaised(value))
        }
        Event::Cleared(alarm) if alarm.quantity == Quantity::Temperature => {
            Some(Logged::AlarmCleared)
        }
        _ => None,
    }
}
// ANCHOR_END: logged

#[cfg(test)]
mod tests {
    use ch17_lab_model::AlarmId;

    use super::*;

    const BOTH: Present = Present {
        air: true,
        supply: true,
    };

    fn air(temperature: i32) -> Sample {
        Sample {
            temperature: Some(temperature),
            humidity: Some(4500),
            current: Some(12_000),
            ..Sample::default()
        }
    }

    #[test]
    fn a_warm_lab_raises_the_alarm_at_the_saved_limit() {
        let settings = Settings {
            alarm_high: 2600,
            ..Settings::default()
        };
        let mut monitor = Monitor::new(settings, BOTH, true);
        let (_, events) = monitor.observe(&air(2550));
        assert!(events.is_empty());
        let (readings, events) = monitor.observe(&air(2650));
        assert_eq!(readings.minute, Minute(1));
        assert!(
            matches!(events.as_slice(), [Event::Raised(alarm)] if alarm.value == 2650)
        );
        assert_eq!(logged(&events[0]), Some(Logged::AlarmRaised(2650)));
        // Cleared a degree below the limit.
        assert!(monitor.observe(&air(2510)).1.is_empty());
        let (_, events) = monitor.observe(&air(2490));
        assert_eq!(logged(&events[0]), Some(Logged::AlarmCleared));
    }

    #[test]
    fn a_missing_sensor_raises_nothing() {
        let mut monitor = Monitor::new(Settings::default(), Present::default(), true);
        assert!(monitor.observe(&air(9000)).1.is_empty());
    }

    #[test]
    fn a_new_limit_is_checked_and_saved() {
        let mut monitor = Monitor::new(Settings::default(), BOTH, true);
        let saved = match monitor.apply(Command::Limit(2650)) {
            Applied::Save(settings) => settings,
            other => panic!("{other:?}"),
        };
        assert_eq!(saved.alarm_high, 2650);
        assert_eq!(monitor.state().limit, 2650);
        assert_eq!(monitor.apply(Command::Limit(2650)), Applied::Unchanged);
        // Below the low alarm: the settings would repair it, so it is refused.
        assert_eq!(monitor.apply(Command::Limit(900)), Applied::Refused);
        assert_eq!(monitor.apply(Command::Limit(1 << 20)), Applied::Refused);
        assert_eq!(monitor.settings().alarm_high, 2650);
    }

    #[test]
    fn acknowledging_and_arming_report_whether_they_changed_anything() {
        let mut monitor = Monitor::new(Settings::default(), BOTH, true);
        let (_, events) = monitor.observe(&air(3100));
        let Event::Raised(alarm) = events[0] else {
            panic!("raised");
        };
        assert_eq!(
            monitor.apply(Command::Acknowledge(alarm.id)),
            Applied::Changed
        );
        assert_eq!(
            monitor.apply(Command::Acknowledge(AlarmId(99))),
            Applied::Unchanged
        );
        assert_eq!(monitor.apply(Command::Armed(true)), Applied::Unchanged);
        assert_eq!(monitor.apply(Command::Armed(false)), Applied::Changed);
        assert!(!monitor.state().armed);
    }

    #[test]
    fn the_supply_alarm_is_not_logged() {
        let mut monitor = Monitor::new(Settings::default(), BOTH, true);
        let sample = Sample {
            current: Some(60_000),
            ..air(2000)
        };
        let (_, events) = monitor.observe(&sample);
        assert_eq!(events.len(), 1);
        assert_eq!(logged(&events[0]), None);
    }
}
