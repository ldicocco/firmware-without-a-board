//! Alarms: a limit per quantity with a margin before it clears, and a log of the
//! alarms raised, newest first, that the user acknowledges one by one.

use core::fmt;

use heapless::Vec;

use crate::{Minute, Quantity, Readings};

// ANCHOR: alarm
/// Which alarm: a number that grows by one for each alarm raised.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlarmId(pub u16);

/// One alarm in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alarm {
    pub id: AlarmId,
    pub quantity: Quantity,
    pub raised_at: Minute,
    /// The value that raised it.
    pub value: i32,
    /// The value has gone back below the limit's margin.
    pub cleared: bool,
    /// Someone has seen it on the panel.
    pub acknowledged: bool,
}

/// What a check of the readings changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Raised(Alarm),
    Cleared(Alarm),
}
// ANCHOR_END: alarm

/// A limit: raised above `above`, cleared below `above - margin`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub above: i32,
    pub margin: i32,
}

// ANCHOR: alarms
/// The alarms of every quantity, and the last `N` of them.
#[derive(Clone, Debug)]
pub struct Alarms<const N: usize> {
    limits: [Option<Limit>; 4],
    /// The alarm each quantity has raised and not yet cleared.
    raised: [Option<AlarmId>; 4],
    armed: bool,
    /// Newest first.
    log: Vec<Alarm, N>,
    next: AlarmId,
}

impl<const N: usize> Alarms<N> {
    pub fn new(limits: [Option<Limit>; 4], armed: bool) -> Self {
        Self {
            limits,
            raised: [None; 4],
            armed,
            log: Vec::new(),
            next: AlarmId(1),
        }
    }

    /// Compares each reading with its limit. Raising needs the alarms armed;
    /// clearing does not, so that a disarmed panel does not keep stale alarms.
    pub fn check(&mut self, readings: &Readings) -> Vec<Event, 4> {
        let mut events = Vec::new();
        for (slot, quantity) in Quantity::ALL.into_iter().enumerate() {
            let Some(limit) = self.limits[slot] else {
                continue;
            };
            let value = readings[quantity];
            let event = match self.raised[slot] {
                None if self.armed && value > limit.above => {
                    let alarm = self.raise(quantity, readings.minute, value);
                    self.raised[slot] = Some(alarm.id);
                    Some(Event::Raised(alarm))
                }
                Some(id) if value < limit.above - limit.margin => {
                    self.raised[slot] = None;
                    self.update(id, |alarm| alarm.cleared = true)
                        .map(Event::Cleared)
                }
                _ => None,
            };
            if let Some(event) = event {
                // Four quantities, four events at most.
                let _ = events.push(event);
            }
        }
        events
    }

    /// Marks an alarm seen. False if the log no longer has it.
    pub fn acknowledge(&mut self, id: AlarmId) -> bool {
        self.update(id, |alarm| alarm.acknowledged = true).is_some()
    }

    pub fn set_limit(&mut self, quantity: Quantity, limit: Option<Limit>) {
        self.limits[quantity as usize] = limit;
    }

    pub fn limit(&self, quantity: Quantity) -> Option<Limit> {
        self.limits[quantity as usize]
    }

    pub fn set_armed(&mut self, armed: bool) {
        self.armed = armed;
    }

    pub fn armed(&self) -> bool {
        self.armed
    }

    /// The log, newest first.
    pub fn log(&self) -> &[Alarm] {
        &self.log
    }

    /// Alarms nobody has acknowledged yet.
    pub fn unacknowledged(&self) -> usize {
        self.log.iter().filter(|alarm| !alarm.acknowledged).count()
    }

    /// Adds an alarm at the front of the log; a full log forgets its oldest.
    fn raise(&mut self, quantity: Quantity, raised_at: Minute, value: i32) -> Alarm {
        let alarm = Alarm {
            id: self.next,
            quantity,
            raised_at,
            value,
            cleared: false,
            acknowledged: false,
        };
        self.next = AlarmId(self.next.0.wrapping_add(1));
        if self.log.is_full() {
            self.log.pop();
        }
        // There is room now, and the front is where the newest goes.
        let _ = self.log.insert(0, alarm);
        alarm
    }

    fn update(
        &mut self,
        id: AlarmId,
        change: impl FnOnce(&mut Alarm),
    ) -> Option<Alarm> {
        let alarm = self.log.iter_mut().find(|alarm| alarm.id == id)?;
        change(alarm);
        Some(*alarm)
    }
}
// ANCHOR_END: alarms

impl fmt::Display for Alarm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = self.quantity.show(self.value);
        write!(f, "{} {} {}", self.raised_at, self.quantity.name(), shown)
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Raised(alarm) => write!(f, "alarm {} raised: {alarm}", alarm.id.0),
            Self::Cleared(alarm) => write!(f, "alarm {} cleared", alarm.id.0),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::ToString;

    use super::*;

    const LIMIT: Limit = Limit {
        above: 2800,
        margin: 100,
    };

    fn alarms() -> Alarms<3> {
        Alarms::new([Some(LIMIT), None, None, None], true)
    }

    fn at(minute: u32, temperature: i32) -> Readings {
        Readings::new(Minute(minute), [temperature, 0, 0, 0])
    }

    #[test]
    fn raises_above_the_limit_and_clears_below_its_margin() {
        let mut alarms = alarms();
        assert!(alarms.check(&at(0, 2800)).is_empty());
        let raised = alarms.check(&at(1, 2810));
        assert_eq!(
            raised[0].to_string(),
            "alarm 1 raised: 08:01 Temperature 28.1 °C"
        );
        assert!(alarms.check(&at(2, 2750)).is_empty(), "within the margin");
        assert_eq!(alarms.check(&at(3, 2690))[0].to_string(), "alarm 1 cleared");
        assert!(alarms.log()[0].cleared);
    }

    #[test]
    fn disarmed_raises_nothing_but_still_clears() {
        let mut alarms = alarms();
        alarms.check(&at(0, 2900));
        alarms.set_armed(false);
        assert!(matches!(
            alarms.check(&at(1, 2600))[..],
            [Event::Cleared(_)]
        ));
        assert!(alarms.check(&at(2, 3000)).is_empty());
    }

    #[test]
    fn the_log_is_newest_first_and_forgets_the_oldest() {
        let mut alarms = alarms();
        for minute in 0..4 {
            alarms.check(&at(2 * minute, 2900));
            alarms.check(&at(2 * minute + 1, 2000));
        }
        let ids: Vec<u16, 3> = alarms.log().iter().map(|a| a.id.0).collect();
        assert_eq!(ids, [4, 3, 2]);
        assert_eq!(alarms.unacknowledged(), 3);
        assert!(alarms.acknowledge(AlarmId(3)));
        assert!(!alarms.acknowledge(AlarmId(1)), "forgotten");
        assert_eq!(alarms.unacknowledged(), 2);
    }
}
