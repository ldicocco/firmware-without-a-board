//! When to read a touch controller, and what its report means on the display.
//!
//! A controller with an interrupt line pulls it low while a finger is down, so the
//! sampler sleeps on the line while nothing touches the glass and reads on a short
//! timer while something does. A controller without one is read on a timer always.
//! Either way, each report comes back in display coordinates, with the time it was
//! read.

use ch15_touch_logic::{
    Error, MAX_POINTS, Round, Sample, TouchController, Touches, Transform,
};
use embassy_time::{Duration, Instant, Ticker, Timer};
use embedded_graphics::prelude::Point;
use esp_hal::gpio::Input;

// ANCHOR: period
/// How often a finger on the glass is sampled: about 66 times a second, a little
/// faster than the panels redraw.
pub const SAMPLE_PERIOD: Duration = Duration::from_millis(15);
// ANCHOR_END: period

// ANCHOR: wake
/// How the sampler learns that a report is worth reading.
pub enum Wake {
    /// The controller holds this line low while a finger is down.
    Interrupt(Input<'static>),
    /// No line: read every [`SAMPLE_PERIOD`].
    Poll(Ticker),
}

impl Wake {
    /// Polling, on a ticker that starts now.
    pub fn poll() -> Self {
        Wake::Poll(Ticker::every(SAMPLE_PERIOD))
    }
}
// ANCHOR_END: wake

/// One report: when it was read, and each finger's ID and place on the display.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub at_ms: u64,
    pub points: heapless::Vec<(u8, Point), MAX_POINTS>,
}

/// The fingers, as `#0 (40, 60), #1 (200, 300)`, or `none`.
impl core::fmt::Display for Report {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.points.is_empty() {
            return f.write_str("none");
        }
        for (index, (id, point)) in self.points.iter().enumerate() {
            let separator = if index == 0 { "" } else { ", " };
            write!(f, "{separator}#{id} ({}, {})", point.x, point.y)?;
        }
        Ok(())
    }
}

impl Report {
    /// The IDs of the fingers down, in the report's order.
    pub fn ids(&self) -> impl Iterator<Item = u8> + '_ {
        self.points.iter().map(|&(id, _)| id)
    }

    /// The report as the gesture recognizer takes it: the first finger only.
    pub fn sample(&self) -> Sample {
        Sample {
            at_ms: self.at_ms,
            point: self.points.first().map(|&(_, point)| point),
        }
    }
}

// ANCHOR: sampler
/// A touch controller, how to wait for it, and where its points go.
pub struct Sampler<C> {
    controller: C,
    wake: Wake,
    transform: Transform,
    /// On a round panel, the glass: points outside it are dropped.
    round: Option<Round>,
    touching: bool,
}

impl<C: TouchController> Sampler<C> {
    pub fn new(controller: C, wake: Wake, transform: Transform) -> Self {
        Self {
            controller,
            wake,
            transform,
            round: None,
            touching: false,
        }
    }

    /// Drops the points outside `round`.
    #[must_use]
    pub fn on_round_glass(mut self, round: Round) -> Self {
        self.round = Some(round);
        self
    }

    /// Waits until a report is worth reading, then reads it.
    pub async fn next(&mut self) -> Result<Report, Error<C::BusError>> {
        self.wait().await;
        self.read().await
    }

    /// Waits until a report is worth reading: on the line while no finger is
    /// down, a sample period while one is. Dropping the future is harmless, so a
    /// caller can put a timeout on this part.
    pub async fn wait(&mut self) {
        match &mut self.wake {
            Wake::Interrupt(line) if !self.touching => {
                // Some controllers keep the line low a moment after a finger
                // lifts, so that the host reads the release: wait for it to end
                // before waiting for the next touch.
                line.wait_for_high().await;
                line.wait_for_low().await;
            }
            Wake::Interrupt(_) => Timer::after(SAMPLE_PERIOD).await,
            Wake::Poll(ticker) => ticker.next().await,
        }
    }

    /// Reads the controller's report now.
    pub async fn read(&mut self) -> Result<Report, Error<C::BusError>> {
        let touches = self.controller.read().await?;
        self.touching = !touches.is_empty();
        Ok(Report {
            at_ms: Instant::now().as_millis(),
            points: self.place(&touches),
        })
    }

    /// Whether a finger was down at the last report.
    pub fn is_touching(&self) -> bool {
        self.touching
    }
    // ANCHOR_END: sampler

    /// The touches in display coordinates, without those off the glass.
    fn place(&self, touches: &Touches) -> heapless::Vec<(u8, Point), MAX_POINTS> {
        touches
            .iter()
            .filter_map(|touch| Some((touch.id, self.transform.apply(*touch)?)))
            .filter(|&(_, point)| self.round.is_none_or(|round| round.contains(point)))
            .collect()
    }
}
