//! How busy an executor is, measured by the executor itself: esp-rtos calls a
//! `Callbacks` value before each poll and when no task is left to poll.

use core::cell::RefCell;

use ch22_cores_logic::{Load, Share};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use esp_rtos::embassy::Callbacks;

use crate::now_us;

// ANCHOR: meter
/// An executor's load, which its callbacks update and which a task on either
/// core can read: behind a critical section, which on these chips locks out
/// the other core too.
pub struct LoadCell(Mutex<CriticalSectionRawMutex, RefCell<Load>>);

impl LoadCell {
    #[must_use]
    pub const fn new() -> Self {
        Self(Mutex::new(RefCell::new(Load::new(0))))
    }

    /// How much of the time since the last call the executor was busy.
    pub fn take(&self) -> Share {
        self.0.lock(|load| load.borrow_mut().take(now_us()))
    }
}

impl Default for LoadCell {
    fn default() -> Self {
        Self::new()
    }
}

/// The callbacks that keep a [`LoadCell`] up to date. Give them to
/// `Executor::run_with_callbacks`.
pub struct Meter(pub &'static LoadCell);

impl Callbacks for Meter {
    fn before_poll(&mut self) {
        self.0.0.lock(|load| load.borrow_mut().polling(now_us()));
    }

    fn on_idle(&mut self) {
        self.0.0.lock(|load| load.borrow_mut().idle(now_us()));
    }
}
// ANCHOR_END: meter
