//! When to save settings that keep changing.
//!
//! A slider dragged across the configuration page sends a new value many
//! times a second. Saving each one would erase a flash sector every few
//! seconds; saving none until the dragging stops could lose them all if the
//! power goes. The delay waits for a quiet moment, but never longer than a
//! limit after the first unsaved change.

// ANCHOR: save_delay
/// The time, in milliseconds of uptime, at which changed settings are due to
/// be saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveDelay {
    /// How long to wait after the last change.
    quiet_ms: u64,
    /// How long to wait at most after the first unsaved change.
    limit_ms: u64,
    /// The first unsaved change and the last one, if any are unsaved.
    pending: Option<(u64, u64)>,
}

impl SaveDelay {
    #[must_use]
    pub const fn new(quiet_ms: u64, limit_ms: u64) -> Self {
        Self {
            quiet_ms,
            limit_ms,
            pending: None,
        }
    }

    /// The settings changed at `now_ms`.
    pub fn changed(&mut self, now_ms: u64) {
        let first = self.pending.map_or(now_ms, |(first, _)| first);
        self.pending = Some((first, now_ms));
    }

    /// When the unsaved settings are due, if there are any.
    #[must_use]
    pub fn due(&self) -> Option<u64> {
        self.pending
            .map(|(first, last)| (last + self.quiet_ms).min(first + self.limit_ms))
    }

    /// The settings were saved: nothing is pending.
    pub fn saved(&mut self) {
        self.pending = None;
    }
}
// ANCHOR_END: save_delay

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_due_without_a_change() {
        assert_eq!(SaveDelay::new(1000, 5000).due(), None);
    }

    // ANCHOR: test_save_delay
    #[test]
    fn a_burst_of_changes_is_saved_once_after_the_last() {
        let mut delay = SaveDelay::new(1000, 5000);
        for now in [100, 150, 220, 300] {
            delay.changed(now);
        }
        assert_eq!(delay.due(), Some(1300));
        delay.saved();
        assert_eq!(delay.due(), None);
    }

    #[test]
    fn changes_that_never_stop_are_saved_at_the_limit() {
        let mut delay = SaveDelay::new(1000, 5000);
        for now in (0..=8000).step_by(500) {
            delay.changed(now);
        }
        assert_eq!(delay.due(), Some(5000));
    }
    // ANCHOR_END: test_save_delay
}
