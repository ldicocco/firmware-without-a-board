//! What the board's task and the lab task pass each other, from the board's
//! interrupt executor to the thread-mode one and back. As in Chapter 6, an
//! event that counts goes in a `Channel`, a state in a `Signal`.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;

use crate::{Cue, Present, Ring, Sample, Tilt};

// ANCHOR: links
/// One sample a second, from the board's task to the lab task.
pub type SampleChannel = Channel<CriticalSectionRawMutex, Sample, 4>;
/// Which sensors answered, once, when the board's task has started them.
pub type PresentSignal = Signal<CriticalSectionRawMutex, Present>;
/// Each alarm raised or cleared, from the lab task to the speaker.
pub type CueChannel = Channel<CriticalSectionRawMutex, Cue, 4>;
/// The status ring's color, the latest only, from the lab task to the LEDs.
pub type RingSignal = Signal<CriticalSectionRawMutex, Ring>;
/// The bench's tilt, the latest only, from the board's task to the panel.
pub type TiltSignal = Signal<CriticalSectionRawMutex, Tilt>;
// ANCHOR_END: links
