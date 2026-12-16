//! The view model: what the overview shows, reduced to what a person can see, so
//! that the UI task changes a widget only when its text or color would change.

use core::ops::{BitOr, BitOrAssign};

use crate::{LabState, Minute, Quantity, Readings, Shown};

// ANCHOR: overview
/// The overview's content: the clock, each value as shown, which values are in
/// alarm, and how many alarms wait to be acknowledged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    pub minute: Minute,
    pub values: [Shown; 4],
    pub alert: [bool; 4],
    pub unacknowledged: usize,
}

impl Overview {
    pub fn new(readings: &Readings, state: &LabState) -> Self {
        Self {
            minute: readings.minute,
            values: Quantity::ALL.map(|q| q.show(readings[q])),
            alert: Quantity::ALL.map(|q| state.alert(q)),
            unacknowledged: state.unacknowledged(),
        }
    }

    /// What differs between this overview, on the panel now, and `newer`.
    pub fn changes(&self, newer: &Self) -> Changes {
        let mut changes = Changes::NONE;
        for (q, quantity) in Quantity::ALL.into_iter().enumerate() {
            if self.values[q] != newer.values[q] {
                changes |= Changes::value(quantity);
            }
            if self.alert[q] != newer.alert[q] {
                changes |= Changes::alert(quantity);
            }
        }
        if self.minute != newer.minute {
            changes |= Changes::CLOCK;
        }
        if self.unacknowledged != newer.unacknowledged {
            changes |= Changes::BADGE;
        }
        changes
    }
}
// ANCHOR_END: overview

// ANCHOR: changes
/// A set of the overview's parts: one bit for each value's text, one for each
/// value's alarm color, one for the clock and one for the alarm tab's badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes(u16);

impl Changes {
    pub const NONE: Self = Self(0);
    pub const CLOCK: Self = Self(1 << 8);
    pub const BADGE: Self = Self(1 << 9);

    pub const fn value(quantity: Quantity) -> Self {
        Self(1 << quantity.index())
    }

    pub const fn alert(quantity: Quantity) -> Self {
        Self(1 << (4 + quantity.index()))
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for Changes {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for Changes {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}
// ANCHOR_END: changes

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Alarm, AlarmId};

    fn readings(minute: u32, temperature: i32) -> Readings {
        Readings::new(Minute(minute), [temperature, 4400, 101_300, 12_000])
    }

    fn alarm(cleared: bool) -> Alarm {
        Alarm {
            id: AlarmId(1),
            quantity: Quantity::Current,
            raised_at: Minute(3),
            value: 46_000,
            cleared,
            acknowledged: false,
        }
    }

    #[test]
    fn a_change_too_small_to_see_changes_nothing_but_the_clock() {
        let state = LabState::default();
        let shown = Overview::new(&readings(1, 2347), &state);
        let newer = Overview::new(&readings(2, 2352), &state);
        assert_eq!(shown.changes(&newer), Changes::CLOCK);
        assert!(shown.changes(&shown).is_empty());
    }

    #[test]
    fn a_new_value_changes_its_tile_only() {
        let state = LabState::default();
        let shown = Overview::new(&readings(1, 2347), &state);
        let changes = shown.changes(&Overview::new(&readings(1, 2361), &state));
        assert_eq!(changes, Changes::value(Quantity::Temperature));
        assert!(!changes.contains(Changes::value(Quantity::Humidity)));
    }

    #[test]
    fn an_alarm_changes_its_tile_color_and_the_badge() {
        let quiet = LabState::default();
        let mut alarmed = LabState::default();
        let _ = alarmed.alarms.push(alarm(false));
        let shown = Overview::new(&readings(1, 2347), &quiet);
        let newer = Overview::new(&readings(1, 2347), &alarmed);
        assert_eq!(
            shown.changes(&newer),
            Changes::alert(Quantity::Current) | Changes::BADGE
        );
        // Cleared but not acknowledged: the color goes, the badge stays.
        let mut cleared = LabState::default();
        let _ = cleared.alarms.push(alarm(true));
        let later = Overview::new(&readings(1, 2347), &cleared);
        assert_eq!(newer.changes(&later), Changes::alert(Quantity::Current));
    }
}
