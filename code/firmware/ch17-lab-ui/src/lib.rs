//! The Lab Monitor's dashboard and round instrument (Chapter 17), with no chip in
//! them: the same code builds into the firmware for both chips and into a desktop
//! program.
//!
//! - `dashboard`: the dashboard, an oxivgl `View` with five tabs.
//! - `instrument`: the round instrument, a `View` for a round panel.
//! - `links`: what the lab task, the sensor task and the UI task pass each other.
//! - `theme`: the shared styles and colors.
//! - `fonts`: the dashboard's own font.
//!
//! The state behind the views, and the tests of it, are in `ch17-lab-model`.

#![no_std]

mod dashboard;
mod fonts;
mod instrument;
mod links;
mod theme;

pub use dashboard::{Dashboard, TAB_BAR, TABS};
pub use instrument::Instrument;
pub use links::{
    AttitudeSignal, CommandChannel, CommandReceiver, CommandSender, Links, PoolSignal,
    ReadingChannel, ReadingReceiver, ReadingSender, StateSignal, ThermalSignal,
};
