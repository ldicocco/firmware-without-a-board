//! The Lab Monitor's logic (Chapter 25): everything the product decides,
//! without a chip, a HAL or an executor in it. The firmware for both boards
//! builds on it, and so do its host tests.
//!
//! - `board`: what a board has, as data the rest of the firmware reads.
//! - `cue`: the speaker's chime for each alarm event.
//! - `sample`: one reading of the sensor board, as Chapter 17's readings and as
//!   a console line.
//! - `monitor`: the lab task's state: alarms, settings and the commands that
//!   change them.
//! - `links`: the channels between the board's task and the lab task.
//! - `status`: the device's state in one color, for the status ring.
//! - `tilt`: whether the bench is level.
//! - `update`: the marker an update leaves before it activates a slot, and the
//!   boot decision that reads it.
//!
//! The earlier chapters' logic crates keep their own types; this crate
//! re-exports the ones the product's code names, so that the firmware has one
//! place to take them from.

#![no_std]

pub mod board;
pub mod cue;
pub mod links;
pub mod monitor;
pub mod sample;
pub mod status;
pub mod tilt;
pub mod update;

pub use board::{BoardInfo, Extras, Shape, StatusLeds};
pub use ch17_lab_model::{
    Alarm, AlarmId, Command, Event, HOUR, History, LOG, LabState, Minute, Quantity,
    Readings, ThermalFrame,
};
pub use ch21_storage_logic::Settings;
pub use ch24_board_models_logic::wiring;
pub use cue::Cue;
pub use monitor::{Applied, Monitor, Present, logged};
pub use sample::{Sample, SampleLine, centi, thermal};
pub use status::{Ring, Status};
pub use tilt::Tilt;
pub use update::{AtBoot, Marker};
