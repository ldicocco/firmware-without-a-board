//! The update marker, and the boot decision that reads it.
//!
//! esp-bootloader-esp-idf selects a new slot in two writes to the OTA data:
//! `activate_next_partition` gives the slot's entry the next sequence number,
//! keeping whatever state that entry had, and `set_current_ota_state(New)`
//! then writes the state. A power cut between the two leaves the new image
//! selected with an old state, and Chapter 23's decision runs it as settled,
//! with no trial and no way back. Before it activates, the Lab Monitor writes
//! a marker of its own, in a sector of its own, naming the slot it is about to
//! select; at boot, a selected slot with that marker is new, whatever its
//! state says.

use core::fmt;

use ch23_robust_logic::SlotState;

// ANCHOR: marker
/// "An update just selected this slot": eight bytes at the start of the
/// `marker` partition. Erased flash, or anything else, is no marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marker {
    slot: u8,
}

impl Marker {
    pub const LEN: usize = 8;
    const MAGIC: [u8; 4] = *b"LMup";

    /// A marker for OTA slot `slot` (0 for `ota_0`).
    pub const fn new(slot: u8) -> Self {
        Self { slot }
    }

    pub const fn slot(self) -> u8 {
        self.slot
    }

    /// The bytes to write: the magic, the slot, and the slot inverted, so
    /// that a sector programmed halfway is not read as a marker.
    pub fn encode(self) -> [u8; Self::LEN] {
        let [m0, m1, m2, m3] = Self::MAGIC;
        [m0, m1, m2, m3, self.slot, !self.slot, 0, 0]
    }

    pub fn decode(bytes: &[u8; Self::LEN]) -> Option<Self> {
        match *bytes {
            [m0, m1, m2, m3, slot, check, 0, 0]
                if [m0, m1, m2, m3] == Self::MAGIC && check == !slot =>
            {
                Some(Self { slot })
            }
            _ => None,
        }
    }
}
// ANCHOR_END: marker

// ANCHOR: at_boot
/// What this boot must do first: Chapter 23's four cases, and one more that
/// only the marker can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtBoot {
    /// A new image's first boot: claim it, test it, then confirm it.
    Trial,
    /// The image was on trial and the chip reset before it confirmed.
    RollBack,
    /// The bootloader started another slot than the selected one, which
    /// failed its trial.
    RolledBack,
    /// A confirmed image: nothing to do.
    Settled,
    /// The marker names the selected slot, but the bootloader started the
    /// other one: the selected slot kept a state the bootloader skips, from
    /// an earlier update. The new image never ran, so it has not failed:
    /// finish its activation.
    NeverStarted,
}

impl AtBoot {
    /// Decides from whether the running slot is the selected one, the
    /// selected slot's state, and whether the marker names the selected slot.
    #[must_use]
    pub fn decide(
        running_is_selected: bool,
        selected: SlotState,
        marked: bool,
    ) -> Self {
        match (running_is_selected, selected, marked) {
            (true, SlotState::New, _) => Self::Trial,
            (true, SlotState::PendingVerify, _) => Self::RollBack,
            // Selected, never claimed: the power went off between the two
            // writes of the activation.
            (true, _, true) => Self::Trial,
            (true, _, false) => Self::Settled,
            (false, _, true) => Self::NeverStarted,
            (false, _, false) => Self::RolledBack,
        }
    }
}
// ANCHOR_END: at_boot

impl fmt::Display for AtBoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Trial => "a new image's first boot: on trial",
            Self::RollBack => "an image on trial did not confirm itself: rolling back",
            Self::RolledBack => "back on the previous image after a rollback",
            Self::Settled => "a confirmed image",
            Self::NeverStarted => {
                "the selected update never started: selecting it again"
            }
        })
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_marker_reads_back_and_erased_flash_is_none() {
        for slot in [0, 1] {
            let marker = Marker::new(slot);
            assert_eq!(Marker::decode(&marker.encode()), Some(marker));
        }
        assert_eq!(Marker::decode(&[0xff; Marker::LEN]), None);
        assert_eq!(Marker::decode(&[0; Marker::LEN]), None);
    }

    proptest! {
        #[test]
        fn a_marker_with_one_byte_changed_is_none(
            slot in 0_u8..2,
            at in 0..Marker::LEN,
            flip in 1_u8..=255,
        ) {
            let mut bytes = Marker::new(slot).encode();
            bytes[at] ^= flip;
            prop_assert_eq!(Marker::decode(&bytes), None);
        }
    }

    #[test]
    fn without_a_marker_the_decision_is_chapter_23s() {
        use SlotState::*;
        let states = [New, PendingVerify, Valid, Invalid, Aborted, Undefined];
        for running_is_selected in [true, false] {
            for state in states {
                let ours = AtBoot::decide(running_is_selected, state, false);
                let theirs =
                    ch23_robust_logic::AtBoot::decide(running_is_selected, state);
                assert_eq!(ours.to_string(), theirs.to_string(), "{state:?}");
            }
        }
    }

    #[test]
    fn a_marked_slot_with_an_old_state_goes_on_trial() {
        use SlotState::*;
        for state in [Valid, Undefined, Aborted, Invalid] {
            assert_eq!(AtBoot::decide(true, state, true), AtBoot::Trial);
        }
        assert_eq!(AtBoot::decide(true, PendingVerify, true), AtBoot::RollBack);
        assert_eq!(AtBoot::decide(false, Invalid, true), AtBoot::NeverStarted);
    }
}
