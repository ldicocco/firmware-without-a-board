//! The touch trace's bookkeeping: which finger draws which stroke, in which color,
//! and the line segments each new report adds. The program draws the segments; the
//! tracer only decides them, so a test can check a whole figure without a panel.

use ch14_large_panels_logic::Framebuffer;
use core::fmt;
use embedded_graphics::pixelcolor::{Rgb565, WebColors};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{Circle, Line, PrimitiveStyle, Rectangle};

use crate::MAX_POINTS;

// ANCHOR: types
/// Each new stroke takes the next of these colors.
pub const STROKE_COLORS: [Rgb565; 6] = [
    Rgb565::CSS_GOLD,
    Rgb565::CSS_DEEP_SKY_BLUE,
    Rgb565::CSS_LIME_GREEN,
    Rgb565::CSS_ORANGE_RED,
    Rgb565::CSS_VIOLET,
    Rgb565::CSS_WHITE,
];

/// A piece of line to draw: from the finger's last place to its new one, or a
/// dot (`from == to`) where a finger landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub from: Point,
    pub to: Point,
    pub color: Rgb565,
}

/// A stroke: one finger's path from landing to lifting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stroke {
    /// Counted from 1, in the order the fingers landed.
    pub number: u32,
    /// The finger's ID, as the controller reported it.
    id: u8,
    pub color: Rgb565,
    pub first: Point,
    pub last: Point,
    /// How many reports the finger was in.
    pub points: u32,
}
// ANCHOR_END: types

/// What one report changed: segments to draw and strokes that ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Update {
    pub segments: heapless::Vec<Segment, MAX_POINTS>,
    pub ended: heapless::Vec<Stroke, MAX_POINTS>,
}

// ANCHOR: tracer
/// Follows each finger by its ID from report to report.
#[derive(Clone, Debug, Default)]
pub struct Tracer {
    active: heapless::Vec<Stroke, MAX_POINTS>,
    started: u32,
}

impl Tracer {
    pub const fn new() -> Self {
        Self {
            active: heapless::Vec::new(),
            started: 0,
        }
    }

    /// How many strokes have started so far.
    pub fn strokes(&self) -> u32 {
        self.started
    }

    /// Takes the fingers of one report, as `(id, point)` pairs in display
    /// coordinates, and returns what to draw and which strokes ended.
    pub fn update(&mut self, touches: &[(u8, Point)]) -> Update {
        let mut update = Update::default();
        // A stroke whose finger is gone ended with the previous report.
        let (gone, kept): (heapless::Vec<Stroke, MAX_POINTS>, _) = self
            .active
            .iter()
            .partition(|stroke| touches.iter().all(|&(id, _)| id != stroke.id));
        update.ended = gone;
        self.active = kept;

        for &(id, point) in touches {
            let segment = if let Some(stroke) =
                self.active.iter_mut().find(|stroke| stroke.id == id)
            {
                let from = core::mem::replace(&mut stroke.last, point);
                stroke.points += 1;
                Segment {
                    from,
                    to: point,
                    color: stroke.color,
                }
            } else {
                let turn = usize::try_from(self.started).unwrap_or_default();
                let color = STROKE_COLORS[turn % STROKE_COLORS.len()];
                self.started += 1;
                let stroke = Stroke {
                    number: self.started,
                    id,
                    color,
                    first: point,
                    last: point,
                    points: 1,
                };
                // At most MAX_POINTS fingers come in, and none of them is twice
                // in `active`, so there is room.
                let _ = self.active.push(stroke);
                Segment {
                    from: point,
                    to: point,
                    color,
                }
            };
            let _ = update.segments.push(segment);
        }
        update
    }
}
// ANCHOR_END: tracer

// ANCHOR: ink
/// A segment as ink on the panel: a line `width` pixels wide with a round end, so
/// that segments join without gaps and a lone dot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ink {
    pub segment: Segment,
    pub width: u32,
}

impl Ink {
    /// The area the ink covers on a panel of `size`, widened to even columns and
    /// rows (a CO5300 takes windows only on even boundaries), or `None` if none of
    /// it is on the panel.
    pub fn area(&self, size: Size) -> Option<Rectangle> {
        let Segment { from, to, .. } = self.segment;
        let half = i32::try_from(self.width / 2 + 1).ok()?;
        let low = from.component_min(to) - Point::new_equal(half);
        let high = from.component_max(to) + Point::new_equal(half);
        let even_down = |v: i32| v & !1;
        let even_up = |v: i32| (v + 1) & !1;
        let low = Point::new(even_down(low.x), even_down(low.y));
        let high = Point::new(even_up(high.x + 1), even_up(high.y + 1));
        let area = Rectangle::with_corners(low, high - Point::new(1, 1));
        let area = area.intersection(&Rectangle::new(Point::zero(), size));
        (!area.is_zero_sized()).then_some(area)
    }
}

impl Drawable for Ink {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let Segment { from, to, color } = self.segment;
        if from != to {
            Line::new(from, to)
                .into_styled(PrimitiveStyle::with_stroke(color, self.width))
                .draw(target)?;
        }
        Circle::with_center(to, self.width)
            .into_styled(PrimitiveStyle::with_fill(color))
            .draw(target)
    }
}
// ANCHOR_END: ink

// ANCHOR: region
/// An area of a framebuffer as something to draw: its pixels, in place. The trace
/// keeps its picture in a canvas and sends the panel only the areas that changed.
pub struct Region<'f, 'b> {
    pub frame: &'f Framebuffer<'b>,
    pub area: Rectangle,
}

impl Drawable for Region<'_, '_> {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let pixels = self.area.points().map(|point| {
            // Outside the frame there is nothing drawn: black.
            self.frame.pixel(point).unwrap_or_default()
        });
        target.fill_contiguous(&self.area, pixels)
    }
}
// ANCHOR_END: region

impl fmt::Display for Stroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "stroke {}: {} points from ({}, {}) to ({}, {})",
            self.number,
            self.points,
            self.first.x,
            self.first.y,
            self.last.x,
            self.last.y
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_finger_draws_one_stroke_in_segments() {
        let mut tracer = Tracer::new();
        let (a, b, c) = (Point::new(10, 10), Point::new(20, 10), Point::new(30, 15));
        let first = tracer.update(&[(0, a)]);
        assert_eq!(first.segments[0].from, a);
        assert_eq!(first.segments[0].to, a);
        let second = tracer.update(&[(0, b)]);
        assert_eq!((second.segments[0].from, second.segments[0].to), (a, b));
        tracer.update(&[(0, c)]);
        let lifted = tracer.update(&[]);
        assert!(lifted.segments.is_empty());
        let stroke = lifted.ended[0];
        assert_eq!((stroke.number, stroke.points), (1, 3));
        assert_eq!(
            stroke.to_string(),
            "stroke 1: 3 points from (10, 10) to (30, 15)"
        );
    }

    #[test]
    fn ink_covers_even_areas_on_the_panel_only() {
        let ink = |from, to| Ink {
            segment: Segment {
                from,
                to,
                color: STROKE_COLORS[0],
            },
            width: 6,
        };
        let size = Size::new(368, 448);
        let area = ink(Point::new(101, 51), Point::new(140, 60))
            .area(size)
            .expect("on the panel");
        assert_eq!(area.top_left, Point::new(96, 46));
        assert_eq!(area.size.width % 2, 0);
        assert_eq!(area.size.height % 2, 0);
        // Everything drawn is inside the area.
        let corner = ink(Point::new(1, 1), Point::new(1, 1)).area(size);
        assert_eq!(corner.map(|a| a.top_left), Some(Point::zero()));
        assert_eq!(
            ink(Point::new(-50, -50), Point::new(-40, -40)).area(size),
            None
        );
    }

    #[test]
    fn a_region_draws_the_frame_s_pixels_in_place() {
        use ch14_large_panels_logic::ByteOrder;
        let size = Size::new(8, 8);
        let mut bytes = [0; 128];
        let mut frame = Framebuffer::packed(size, ByteOrder::Big, &mut bytes).unwrap();
        let red = Rgb565::new(31, 0, 0);
        let Ok(()) = Pixel(Point::new(5, 6), red).draw(&mut frame);
        let mut copy_bytes = [0; 128];
        let mut copy =
            Framebuffer::packed(size, ByteOrder::Big, &mut copy_bytes).unwrap();
        let area = Rectangle::new(Point::new(4, 4), Size::new(4, 4));
        let Ok(()) = Region {
            frame: &frame,
            area,
        }
        .draw(&mut copy);
        assert_eq!(copy.pixel(Point::new(5, 6)), Some(red));
        assert_eq!(copy.bytes(), frame.bytes());
    }

    #[test]
    fn two_fingers_keep_their_own_strokes_and_colors() {
        let mut tracer = Tracer::new();
        let one = tracer.update(&[(0, Point::new(0, 0)), (1, Point::new(100, 0))]);
        assert_ne!(one.segments[0].color, one.segments[1].color);
        // The second finger lifts; the first goes on.
        let two = tracer.update(&[(0, Point::new(5, 5))]);
        assert_eq!(two.ended.len(), 1);
        assert_eq!(two.ended[0].number, 2);
        assert_eq!(two.segments[0].from, Point::new(0, 0));
        assert_eq!(two.segments[0].color, one.segments[0].color);
        // A new finger is a third stroke, even if it reuses ID 1.
        let three = tracer.update(&[(0, Point::new(6, 6)), (1, Point::new(50, 50))]);
        assert_eq!(three.segments[1].from, three.segments[1].to);
        assert_eq!(tracer.strokes(), 3);
    }
}
