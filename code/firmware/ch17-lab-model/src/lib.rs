//! The Lab Monitor dashboard's state, with no LVGL and no chip in it (Chapter 17).
//! The firmware, the desktop program and the host tests share it.
//!
//! - `quantity`: what the lab measures, one sample of it, and how a value is shown.
//! - `lab`: the simulated lab and its clock.
//! - `history`: the last hour of readings, for the chart.
//! - `alarms`: limits, and the log of alarms raised.
//! - `bench`: the lab task's work, the commands the panel sends, the state it shows.
//! - `heat`: the thermal image, interpolated and colored.
//! - `limit`: a limit typed on the panel's keypad.
//! - `view`: the view model, which says what changed on the overview.
//! - `face`: the round instrument's heading and bubble.

#![no_std]

mod alarms;
mod bench;
mod face;
mod heat;
mod history;
mod lab;
mod limit;
mod quantity;
mod view;

pub use alarms::{Alarm, AlarmId, Alarms, Event, Limit};
pub use bench::{Bench, Command, LOG, LabState};
pub use face::{
    Attitude, BUBBLE_RADIUS, Compass, Face, LEVEL_RADIUS, NEEDLE_LENGTH, cardinal,
};
pub use heat::{SENSOR, ThermalFrame, iron, render, scene};
pub use history::{HOUR, History};
pub use lab::{Lab, Minute};
pub use limit::{LimitError, parse_limit};
pub use quantity::{Number, Quantity, Readings, Shown};
pub use view::{Changes, Overview};
