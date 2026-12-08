//! The Lab Monitor's views (Chapter 25), one crate for both chips:
//!
//! - `view`: the view the firmware runs, which picks the face from the
//!   board's shape and draws the status ring around it.
//! - `round`: the face for a round panel: the readings, the clock and the
//!   newest alarm, which a tap acknowledges.
//! - `ring`: the status ring, an outline around the panel's edge in the
//!   color `lab-core` chose.
//! - `tilt`: the bench's tilt in one line, on a board with a tilt sensor.
//!
//! It also holds [`BoardLinks`], what the firmware hands a board-support
//! crate, since every type in it is a link the views or `lab-core` define.
//!
//! The square panel's face is Chapter 17's dashboard, unchanged.

#![no_std]

extern crate alloc;

mod ring;
mod round;
mod tilt;
mod view;

pub use ch17_lab_ui::{
    CommandChannel, CommandReceiver, CommandSender, Links, PoolSignal, ReadingChannel,
    ReadingReceiver, ReadingSender, StateSignal, ThermalSignal,
};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use lab_core::links::{
    CueChannel, PresentSignal, RingSignal, SampleChannel, TiltSignal,
};
pub use ring::StatusRing;
pub use round::RoundFace;
pub use tilt::TiltLine;
pub use view::{Feeds, LabView};

/// The device's status: only the latest matters.
pub type StatusSignal = Signal<CriticalSectionRawMutex, lab_core::Status>;

// ANCHOR: board_links
/// What a board's task sends the rest of the firmware, and what it takes.
/// Both boards take the same links; a board without a speaker, a ring or a
/// tilt sensor leaves those links alone.
pub struct BoardLinks {
    /// One sample a second, to the lab task.
    pub samples: &'static SampleChannel,
    /// Which sensors answered, once.
    pub present: &'static PresentSignal,
    /// Each AMG8833 frame, to the dashboard's thermal tab.
    pub thermal: &'static ThermalSignal,
    /// The bench's tilt, to the panel.
    pub tilt: &'static TiltSignal,
    /// Each alarm raised or cleared, from the lab task, for the speaker.
    pub cues: &'static CueChannel,
    /// The status ring's color, from the lab task, for the LEDs.
    pub ring: &'static RingSignal,
    /// False in safe mode (Chapter 23): the sensors stay off.
    pub sense: bool,
}
// ANCHOR_END: board_links
