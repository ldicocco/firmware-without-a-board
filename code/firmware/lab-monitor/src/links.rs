//! The channels and signals between the Lab Monitor's tasks, as statics: the
//! tasks that use them run on two executors and live as long as the firmware.
//! As in Chapter 6, an event that counts goes in a `Channel`, a state in a
//! `Signal`.

use ch17_lab_model::{LabState, Readings};
use ch19_protocols_logic::Settings as Announced;
use ch21_storage_logic::Settings;
use ch21_storage_logic::event::Event as Logged;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::pubsub::PubSubChannel;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Watch;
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
/// The panel, MQTT and the configuration page to the lab task.
pub static COMMANDS: CommandChannel = Channel::new();
/// The lab task to MQTT: a report every period, and the settings when they
/// change.
pub static REPORTS: Channel<Cs, Readings, 4> = Channel::new();
pub static SETTINGS: Signal<Cs, LabState> = Signal::new();
// ANCHOR: page
/// The lab task to the configuration page: every reading, to each viewer of
/// the live view (one at a time, since the page serves two connections), and
/// the settings as last announced, for any request to read.
pub static LIVE: PubSubChannel<Cs, Readings, 2, 1, 0> = PubSubChannel::new();
pub static SHOWN: Watch<Cs, Announced, 1> = Watch::new();
// ANCHOR_END: page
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
