//! The vibration motor's patterns.

use ch06_sensor_pipeline_logic::Transition;

// ANCHOR: haptics
/// The motor on for `on_ms`, then off for `off_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buzz {
    pub on_ms: u32,
    pub off_ms: u32,
}

const fn buzz(on_ms: u32, off_ms: u32) -> Buzz {
    Buzz { on_ms, off_ms }
}

const TAP: &[Buzz] = &[buzz(30, 0)];
const RAISED: &[Buzz] = &[buzz(400, 200), buzz(400, 200), buzz(400, 0)];
const CLEARED: &[Buzz] = &[buzz(80, 120), buzz(80, 0)];

/// What the motor tells the hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A button was pressed: one short tick.
    Tap,
    /// The alarm was raised: three long pulses, hard to miss in a pocket.
    AlarmRaised,
    /// The alarm was cleared: two short pulses.
    AlarmCleared,
}

impl Event {
    pub const fn pattern(self) -> &'static [Buzz] {
        match self {
            Event::Tap => TAP,
            Event::AlarmRaised => RAISED,
            Event::AlarmCleared => CLEARED,
        }
    }

    /// How long the pattern takes, pauses included.
    pub fn duration_ms(self) -> u32 {
        self.pattern().iter().map(|b| b.on_ms + b.off_ms).sum()
    }

    /// How long the motor runs during the pattern.
    pub fn on_ms(self) -> u32 {
        self.pattern().iter().map(|b| b.on_ms).sum()
    }
}

impl From<Transition> for Event {
    fn from(transition: Transition) -> Self {
        match transition {
            Transition::Raised => Event::AlarmRaised,
            Transition::Cleared => Event::AlarmCleared,
        }
    }
}
// ANCHOR_END: haptics

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_end_with_the_motor_off_and_differ_in_length() {
        for event in [Event::Tap, Event::AlarmRaised, Event::AlarmCleared] {
            assert_eq!(event.pattern().last().map(|b| b.off_ms), Some(0));
        }
        assert_eq!(Event::Tap.duration_ms(), 30);
        assert_eq!(Event::AlarmRaised.duration_ms(), 1_600);
        assert_eq!(Event::AlarmRaised.on_ms(), 1_200);
        assert_eq!(Event::AlarmCleared.duration_ms(), 280);
    }

    #[test]
    fn transitions_have_patterns() {
        assert_eq!(Event::from(Transition::Raised), Event::AlarmRaised);
        assert_eq!(Event::from(Transition::Cleared), Event::AlarmCleared);
    }
}
