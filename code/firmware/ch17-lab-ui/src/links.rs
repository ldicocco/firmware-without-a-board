//! What the lab task and the UI task pass each other. As in Chapter 16, a value
//! that is state goes in a `Signal`, where a newer one replaces an older one, and
//! a value that is an event goes in a `Channel`, where each one counts.

use ch16_lab_ui::Pool;
use ch17_lab_model::{
    Attitude, Command, HOUR, History, LabState, Readings, ThermalFrame,
};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_sync::signal::Signal;

// ANCHOR: links
/// Every minute's readings: each one is a point on the chart.
pub type ReadingChannel = Channel<CriticalSectionRawMutex, Readings, 4>;
pub type ReadingSender = Sender<'static, CriticalSectionRawMutex, Readings, 4>;
pub type ReadingReceiver = Receiver<'static, CriticalSectionRawMutex, Readings, 4>;

/// The alarms and settings: only the latest matters.
pub type StateSignal = Signal<CriticalSectionRawMutex, LabState>;

/// The newest thermal image: an older one is not worth drawing.
pub type ThermalSignal = Signal<CriticalSectionRawMutex, ThermalFrame>;

/// What the user asked for, in order.
pub type CommandChannel = Channel<CriticalSectionRawMutex, Command, 4>;
pub type CommandSender = Sender<'static, CriticalSectionRawMutex, Command, 4>;
pub type CommandReceiver = Receiver<'static, CriticalSectionRawMutex, Command, 4>;

/// LVGL's pool, which only the UI task may read, for a task that reports it.
pub type PoolSignal = Signal<CriticalSectionRawMutex, Pool>;

/// The dashboard's ends of the links, and what it shows before the lab task
/// has published anything.
pub struct Links {
    pub readings: ReadingReceiver,
    pub state: &'static StateSignal,
    pub thermal: &'static ThermalSignal,
    pub commands: CommandSender,
    pub pool: &'static PoolSignal,
    /// The hour before the program started, for the chart.
    pub history: History<HOUR>,
    pub initial: LabState,
}
// ANCHOR_END: links

/// The instrument's sensors, in the screen's frame: the latest reading only.
pub type AttitudeSignal = Signal<CriticalSectionRawMutex, Attitude>;
