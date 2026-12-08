//! Touch without the chip (Chapter 15): drivers for four capacitive touch
//! controllers behind one trait, the transform from a controller's coordinates to
//! the display's, a recognizer that turns samples into taps, long presses and
//! swipes, the strokes of a touch trace, and the pages the gesture program shows.
//!
//! The drivers are generic over `embedded-hal-async`'s `I2c` trait, and nothing
//! here names a chip or a HAL, so `cargo test -p ch15-touch-logic` checks all of it
//! on your computer, against mock buses and recorded touches.

#![cfg_attr(not(test), no_std)]

pub mod cst820;
pub mod cst9220;
pub mod ft5x06;
mod gesture;
pub mod gt911;
mod pages;
mod trace;
mod transform;

use core::fmt;
use embedded_hal_async::i2c;

pub use cst820::Cst820;
pub use cst9220::Cst9220;
pub use ft5x06::Ft5x06;
pub use gesture::{Direction, Gesture, Recognizer, Sample, Thresholds};
pub use gt911::Gt911;
pub use pages::{Page, Pages, PagesView, Response};
pub use trace::{Ink, Region, STROKE_COLORS, Segment, Stroke, Tracer, Update};
pub use transform::{Polar, Rotation, Round, Transform};

// ANCHOR: point
/// The most contacts any of the book's controllers reports at once.
pub const MAX_POINTS: usize = 5;

/// One contact on the glass, in the controller's own coordinates. `id` follows a
/// finger from the moment it lands until it lifts, so two fingers can be told
/// apart between reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TouchPoint {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

/// The contacts of one report: empty when no finger is down.
pub type Touches = heapless::Vec<TouchPoint, MAX_POINTS>;
// ANCHOR_END: point

// ANCHOR: trait
/// A touch controller: something that reports where the fingers are now.
///
/// `read` asks the controller for its latest report. A controller with an
/// interrupt line says when a report is worth reading; one without is polled. Either
/// way the caller decides when to call `read`, so the trait says nothing about
/// waiting.
// The futures need not be `Send`: Embassy runs each task on one executor, and the
// book's tasks never move between cores. `embedded-hal-async` allows the same lint.
#[allow(async_fn_in_trait)]
pub trait TouchController {
    /// The bus's own error, inside the driver's [`Error`].
    type BusError: i2c::Error;

    /// The contacts down now, in the controller's coordinates.
    async fn read(&mut self) -> Result<Touches, Error<Self::BusError>>;

    /// The range of the controller's coordinates: `x` from 0 to `width - 1`, `y`
    /// from 0 to `height - 1`.
    fn resolution(&self) -> (u16, u16);
}
// ANCHOR_END: trait

// ANCHOR: error
/// What can go wrong between a program and its touch controller. `E` is the bus's
/// own error type, as in Chapter 9.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// The bus failed: nothing answered at the address, the bus was lost, and so on.
    Bus(E),
    /// Something answered, but not the controller the driver was made for.
    WrongChip { expected: &'static str, found: u32 },
    /// A report that breaks the controller's own rules: a missing marker, or more
    /// points than it can hold.
    BadReport,
}

impl<E: i2c::Error> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(error) => write!(f, "I²C bus: {}", error.kind()),
            Self::WrongChip { expected, found } => {
                write!(f, "expected a {expected}, found ID {found:#x}")
            }
            Self::BadReport => f.write_str("a malformed touch report"),
        }
    }
}

impl<E: i2c::Error> core::error::Error for Error<E> {}

/// Lets `?` turn the bus's error into the driver's.
impl<E> From<E> for Error<E> {
    fn from(error: E) -> Self {
        Self::Bus(error)
    }
}
// ANCHOR_END: error

/// The points of a report, at most [`MAX_POINTS`], from their records: what every
/// driver's `read` ends with.
fn collect<I: IntoIterator<Item = TouchPoint>>(points: I) -> Touches {
    points.into_iter().take(MAX_POINTS).collect()
}
