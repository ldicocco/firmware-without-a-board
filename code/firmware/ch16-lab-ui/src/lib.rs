//! The Lab Monitor's first LVGL panel (Chapter 16), with no chip in it: the same
//! code builds into the firmware for both chips and into a desktop program.
//!
//! - `bench`: the bench panel, an oxivgl `View` that shows the latest reading and
//!   sends the user's settings back, through the channels in `links`.
//! - `links`: what the sensor task and the UI task pass each other.
//! - `sensor`: the bench's simulated sensor and its alarm, which the settings change.
//! - `pool`: how much of LVGL's own memory pool is in use.

#![no_std]

mod bench;
mod links;
mod sensor;

pub use bench::{Bench, Layout};
pub use links::{
    Links, Setting, SettingChannel, SettingReceiver, SettingSender, Status,
    StatusSignal,
};
pub use sensor::BenchSensor;

// ANCHOR: pool
/// LVGL's pool, as `lv_mem_monitor` reports it: its size, what is in use now,
/// and the most that ever was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pool {
    pub size: usize,
    pub used: usize,
    pub peak: usize,
}

/// Reads LVGL's pool. Call it from the UI task, like everything that touches LVGL.
pub fn pool() -> Pool {
    let mut monitor = oxivgl_sys::lv_mem_monitor_t::default();
    // SAFETY: `lv_mem_monitor` only fills in `monitor`. LVGL is single-threaded,
    // and the caller is the UI task, the only one that calls into it.
    unsafe { oxivgl_sys::lv_mem_monitor(&mut monitor) };
    Pool {
        size: monitor.total_size,
        used: monitor.total_size.saturating_sub(monitor.free_size),
        peak: monitor.max_used,
    }
}
// ANCHOR_END: pool
