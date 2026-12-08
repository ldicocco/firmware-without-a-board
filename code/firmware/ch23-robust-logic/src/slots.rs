//! What a boot does about the OTA slots. ESP-IDF's bootloader can roll back an
//! update that never confirms itself, but only when it is built with
//! `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE`; the bootloader espflash bundles is
//! not. So the application does the bootloader's part: it claims a new image on
//! its first boot, confirms it once its self-test passes, and on the next boot
//! treats an image that is still unconfirmed as one that crashed in its trial.

use core::fmt;

/// A slot's state in the OTA data, as ESP-IDF numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    /// Written and selected, not yet started.
    New,
    /// Started once and on trial: it has not confirmed itself.
    PendingVerify,
    /// Confirmed.
    Valid,
    /// Failed its trial: the bootloader skips it.
    Invalid,
    /// Abandoned.
    Aborted,
    /// No state written, as after a fresh flash.
    Undefined,
}

// ANCHOR: at_boot
/// What this boot must do first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtBoot {
    /// A new image's first boot: mark it as on trial, test it, then confirm.
    Trial,
    /// The image was on trial and the chip reset before it confirmed: it
    /// crashed or hung. Mark it invalid and restart into the other slot.
    RollBack,
    /// The bootloader started another slot than the selected one, which failed:
    /// this is the old firmware, back after a rollback.
    RolledBack,
    /// A confirmed image: nothing to do.
    Settled,
}

impl AtBoot {
    /// Decides from whether the running slot is the selected one, and the
    /// selected slot's state.
    #[must_use]
    pub fn decide(running_is_selected: bool, selected: SlotState) -> Self {
        match (running_is_selected, selected) {
            (false, _) => Self::RolledBack,
            (true, SlotState::New) => Self::Trial,
            (true, SlotState::PendingVerify) => Self::RollBack,
            (true, _) => Self::Settled,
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
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_goes_from_trial_to_settled_or_back() {
        use SlotState::*;
        // Confirmed: New, then PendingVerify while on trial, then Valid.
        let confirmed = [New, Valid].map(|state| AtBoot::decide(true, state));
        assert_eq!(confirmed, [AtBoot::Trial, AtBoot::Settled]);
        // Crashed on trial: still PendingVerify at the next boot.
        assert_eq!(AtBoot::decide(true, PendingVerify), AtBoot::RollBack);
        // Marked Invalid: the bootloader starts the other slot.
        assert_eq!(AtBoot::decide(false, Invalid), AtBoot::RolledBack);
    }

    #[test]
    fn a_fresh_flash_is_settled() {
        assert_eq!(AtBoot::decide(true, SlotState::Undefined), AtBoot::Settled);
    }
}
