//! What the speaker says when an alarm changes. Chapter 13 played a chime
//! for each of Chapter 6's transitions; the Lab Monitor plays the same chimes
//! for Chapter 17's alarm events, on the boards that have a speaker.

use ch13_adc_i2s_logic::Chime;
use ch17_lab_model::Event;

// ANCHOR: cue
/// An alarm raised or cleared, for the speaker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Raised,
    Cleared,
}

impl From<&Event> for Cue {
    fn from(event: &Event) -> Self {
        match event {
            Event::Raised(_) => Self::Raised,
            Event::Cleared(_) => Self::Cleared,
        }
    }
}

/// Chapter 13's chimes: falling pairs for a raised alarm, a rising pair when
/// it clears.
impl From<Cue> for Chime {
    fn from(cue: Cue) -> Self {
        match cue {
            Cue::Raised => Self::AlarmRaised,
            Cue::Cleared => Self::AlarmCleared,
        }
    }
}
// ANCHOR_END: cue

#[cfg(test)]
mod tests {
    use ch17_lab_model::{Alarm, AlarmId, Minute, Quantity};

    use super::*;

    #[test]
    fn each_event_has_its_chime() {
        let alarm = Alarm {
            id: AlarmId(1),
            quantity: Quantity::Temperature,
            raised_at: Minute(5),
            value: 3050,
            cleared: false,
            acknowledged: false,
        };
        assert_eq!(
            Chime::from(Cue::from(&Event::Raised(alarm))),
            Chime::AlarmRaised
        );
        assert_eq!(
            Chime::from(Cue::from(&Event::Cleared(alarm))),
            Chime::AlarmCleared
        );
    }
}
