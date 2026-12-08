//! What the network and the updater tell the lab task, which turns it into
//! the status ring's color with its alarms.

use core::sync::atomic::{AtomicBool, Ordering};

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;

static ON_TRIAL: AtomicBool = AtomicBool::new(false);

/// Wakes the lab task to work the status out again.
pub static CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// The firmware is an update on trial, or no longer.
pub fn set_on_trial(on_trial: bool) {
    ON_TRIAL.store(on_trial, Ordering::Relaxed);
    CHANGED.signal(());
}

pub fn on_trial() -> bool {
    ON_TRIAL.load(Ordering::Relaxed)
}
