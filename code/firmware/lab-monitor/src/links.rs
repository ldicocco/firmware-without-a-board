//! The channels and signals between the Lab Monitor's tasks, as statics: the
//! tasks that use them run on both cores and live as long as the firmware. As
//! in Chapter 6, an event that counts goes in a `Channel`, a state in a
//! `Signal`.

use ch17_lab_model::{LabState, Readings};
use ch21_storage_logic::Settings;
use ch21_storage_logic::event::Event as Logged;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use lab_core::links::{
    CueChannel, PresentSignal, RingSignal, SampleChannel, TiltSignal,
};
use lab_ui::{
    CommandChannel, PoolSignal, ReadingChannel, StateSignal, StatusSignal,
    ThermalSignal,
};

type Cs = CriticalSectionRawMutex;

// ANCHOR: links
/// The board's task to the lab task: samples, and which sensors answered.
pub static SAMPLES: SampleChannel = Channel::new();
pub static PRESENT: PresentSignal = Signal::new();
/// The board's task to the panel: thermal frames and the bench's tilt.
pub static THERMAL: ThermalSignal = Signal::new();
pub static TILT: TiltSignal = Signal::new();
/// The lab task to the board's task: chimes and the ring's color.
pub static CUES: CueChannel = Channel::new();
pub static RING: RingSignal = Signal::new();
/// The lab task to the panel: readings, the alarms and settings, the status.
pub static READINGS: ReadingChannel = Channel::new();
pub static STATE: StateSignal = Signal::new();
pub static STATUS: StatusSignal = Signal::new();
/// LVGL's pool, as the dashboard measures it.
pub static POOL: PoolSignal = Signal::new();
/// The panel and the network to the lab task.
pub static COMMANDS: CommandChannel = Channel::new();
/// The lab task to MQTT: a report every period, and the settings when they
/// change.
pub static REPORTS: Channel<Cs, Readings, 4> = Channel::new();
pub static SETTINGS: Signal<Cs, LabState> = Signal::new();
/// The lab task to the keeper, which writes the flash.
pub static KEEP: Channel<Cs, Keep, 8> = Channel::new();
// ANCHOR_END: links

/// What the keeper writes.
#[derive(Clone, Debug)]
pub enum Keep {
    /// An event for the log.
    Event(Logged),
    /// New settings, and an event that says so.
    Settings(Settings),
}
