//! What the sensor task and the UI task pass each other. LVGL is not thread-safe, so
//! no other task touches a widget: the sensor task publishes its latest status, and
//! the UI task sends back what the user changed.

use core::fmt;

use ch06_sensor_pipeline_logic::{Reading, Temperature};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_sync::signal::Signal;

// ANCHOR: messages
/// The sensor task's latest news: a smoothed reading, and whether the alarm is
/// raised (it never is while disarmed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub reading: Reading,
    pub alarm: bool,
}

/// Something the user changed on the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// Raise the alarm above this temperature.
    Limit(Temperature),
    /// Whether the alarm may be raised at all.
    Armed(bool),
}

/// A status is state: only the latest matters, so a newer one replaces one the UI
/// has not seen yet.
pub type StatusSignal = Signal<CriticalSectionRawMutex, Status>;

/// A setting is an event: each one counts, in order.
pub type SettingChannel = Channel<CriticalSectionRawMutex, Setting, 4>;
pub type SettingSender = Sender<'static, CriticalSectionRawMutex, Setting, 4>;
pub type SettingReceiver = Receiver<'static, CriticalSectionRawMutex, Setting, 4>;
// ANCHOR_END: messages

impl fmt::Display for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(limit) => write!(f, "limit {limit}"),
            Self::Armed(true) => f.write_str("armed"),
            Self::Armed(false) => f.write_str("disarmed"),
        }
    }
}

// ANCHOR: links
/// The UI's ends of the two links, and the settings the sensor task starts with.
pub struct Links {
    pub status: &'static StatusSignal,
    pub settings: SettingSender,
    pub limit: Temperature,
    pub armed: bool,
}
// ANCHOR_END: links
