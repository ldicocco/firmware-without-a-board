//! Large panels without the chip (Chapter 14): framebuffers with a stride and a byte
//! order, an RGB panel's timing, the plan that keeps bounce buffers filled, the
//! ST7701S's init sequence sent through an I/O expander, frame statistics, the
//! CO5300's windows and strips, and the two pictures the chapter's programs draw.
//!
//! Nothing here names a chip or a HAL, so `cargo test -p ch14-large-panels-logic`
//! checks all of it on your computer, the expander's bit-banged SPI included.

#![cfg_attr(not(test), no_std)]

mod bounce;
mod expander;
mod framebuffer;
mod frames;
mod qspi;
mod scene;
mod timing;

pub use bounce::{Bounce, Refill, RefillPlan};
pub use expander::{Command, ST7701S_INIT, Tca9554, ThreeWire};
pub use framebuffer::{ByteOrder, Framebuffer, ShapeError};
pub use frames::{FrameClock, Millihertz};
pub use qspi::{PanelGeometry, strips, wire_time_us};
pub use scene::{Gauge, LabScreen, TestPattern};
pub use timing::{Axis, RgbTiming};
