//! The view the firmware runs: the face the board's shape asks for, inside
//! the status ring. The board is data here, so this file has no `cfg`.

use alloc::boxed::Box;

use ch17_lab_ui::{Dashboard, Links};
use lab_core::links::TiltSignal;
use lab_core::{BoardInfo, Shape};
use oxivgl::view::{NavAction, View};
use oxivgl::widgets::{Obj, WidgetError};

use crate::StatusSignal;
use crate::ring::StatusRing;
use crate::round::RoundFace;
use crate::tilt::TiltLine;

// ANCHOR: lab_view
/// The square panel's dashboard or the round panel's face. Each is a few
/// KiB of labels and charts, made once, so each lives on the heap.
enum Face {
    Square(Box<Dashboard>),
    Round(Box<RoundFace>),
}

/// What the view takes besides the face's links: the device's status for the
/// ring, the bench's tilt, and the display's heartbeat.
pub struct Feeds {
    pub status: &'static StatusSignal,
    pub tilt: &'static TiltSignal,
    /// Called on every update: the display's heartbeat for the supervisor
    /// (Chapter 23), which then knows the UI's core is still drawing.
    pub beat: fn(),
}

pub struct LabView {
    face: Face,
    shape: Shape,
    size: (i32, i32),
    feeds: Feeds,
    /// Whether the board has a tilt sensor, so a line for it.
    tilts: bool,
    ring: Option<StatusRing>,
    tilt: Option<TiltLine>,
}

impl LabView {
    pub fn new(
        board: &BoardInfo,
        size: (i32, i32),
        links: Links,
        feeds: Feeds,
    ) -> Self {
        let face = match board.shape {
            Shape::Square => Face::Square(Box::new(Dashboard::new(links))),
            Shape::Round => Face::Round(Box::new(RoundFace::new(links, board.name))),
        };
        Self {
            face,
            shape: board.shape,
            size,
            feeds,
            tilts: board.extras.tilt.is_some(),
            ring: None,
            tilt: None,
        }
    }
}
// ANCHOR_END: lab_view

// ANCHOR: view
/// Each method hands on to the face. The face registers its own events, so
/// LVGL calls it directly: this view lives as long as `Ui::run`, and so does
/// the face inside it.
impl View for LabView {
    fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
        match &mut self.face {
            Face::Square(dashboard) => dashboard.create(screen)?,
            Face::Round(face) => face.create(screen)?,
        }
        if self.tilts {
            self.tilt = Some(TiltLine::new(screen)?);
        }
        // Last, so that it is drawn over the face.
        let mut ring = StatusRing::new(screen, self.shape, self.size)?;
        ring.show(lab_core::Status::default().ring());
        self.ring = Some(ring);
        Ok(())
    }

    fn register_events_on(&mut self, screen: &Obj<'static>) {
        match &mut self.face {
            Face::Square(dashboard) => dashboard.register_events_on(screen),
            Face::Round(face) => face.register_events_on(screen),
        }
    }

    fn update(&mut self) -> Result<NavAction, WidgetError> {
        (self.feeds.beat)();
        let action = match &mut self.face {
            Face::Square(dashboard) => dashboard.update()?,
            Face::Round(face) => face.update()?,
        };
        if let Some(status) = self.feeds.status.try_take()
            && let Some(ring) = &mut self.ring
        {
            ring.show(status.ring());
        }
        if let Some(tilt) = &mut self.tilt {
            tilt.update(self.feeds.tilt);
        }
        Ok(action)
    }
}
// ANCHOR_END: view
