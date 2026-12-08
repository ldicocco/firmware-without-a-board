//! From a controller's coordinates to the display's: a scale when the two
//! resolutions differ, and a swap and mirrors when the picture is turned on the
//! panel. And for round panels: which points are on the glass, and where a point
//! lies as seen from the center.

use embedded_graphics::prelude::{Point, Size};

use crate::TouchPoint;

// ANCHOR: rotation
/// How the program's picture is turned on the panel, clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    /// The picture's top edge along the panel's top edge.
    #[default]
    Deg0,
    /// A quarter turn: the picture's top edge runs down the panel's right side.
    Deg90,
    /// Upside down.
    Deg180,
    /// Three quarters: the picture's top edge runs up the panel's left side.
    Deg270,
}
// ANCHOR_END: rotation

// ANCHOR: transform
/// Maps a controller's points onto the display: first scaled from the
/// controller's resolution to the panel's, then the axes swapped, then each
/// mirrored, in the display's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transform {
    /// The controller's resolution, as it reports it.
    pub controller: (u16, u16),
    /// The display's size: the panel's, or the panel's turned by a quarter.
    pub display: Size,
    pub swap_xy: bool,
    pub mirror_x: bool,
    pub mirror_y: bool,
}

impl Transform {
    /// A controller whose axes are the display's, up to a scale.
    pub const fn new(controller: (u16, u16), display: Size) -> Self {
        Self {
            controller,
            display,
            swap_xy: false,
            mirror_x: false,
            mirror_y: false,
        }
    }

    /// A controller whose axes are the panel's, under a picture turned by
    /// `rotation`: the display's size is the panel's, swapped for a quarter turn.
    pub const fn rotated(
        controller: (u16, u16),
        panel: Size,
        rotation: Rotation,
    ) -> Self {
        let (swap_xy, mirror_x, mirror_y) = match rotation {
            Rotation::Deg0 => (false, false, false),
            Rotation::Deg90 => (true, false, true),
            Rotation::Deg180 => (false, true, true),
            Rotation::Deg270 => (true, true, false),
        };
        let display = if swap_xy {
            Size::new(panel.height, panel.width)
        } else {
            panel
        };
        Self {
            controller,
            display,
            swap_xy,
            mirror_x,
            mirror_y,
        }
    }

    /// Where `point` is on the display, or `None` if it is outside the
    /// controller's range.
    pub fn apply(&self, point: TouchPoint) -> Option<Point> {
        let (width, height) = self.controller;
        if point.x >= width || point.y >= height {
            return None;
        }
        // The panel's axes, before any swap.
        let (across, down) = if self.swap_xy {
            (self.display.height, self.display.width)
        } else {
            (self.display.width, self.display.height)
        };
        let scale =
            |value: u16, from: u16, to: u32| u32::from(value) * to / u32::from(from);
        let x = scale(point.x, width, across);
        let y = scale(point.y, height, down);
        let (mut x, mut y) = if self.swap_xy { (y, x) } else { (x, y) };
        if self.mirror_x {
            x = self.display.width - 1 - x;
        }
        if self.mirror_y {
            y = self.display.height - 1 - y;
        }
        Some(Point::new(i32::try_from(x).ok()?, i32::try_from(y).ok()?))
    }
}
// ANCHOR_END: transform

// ANCHOR: round
/// A round panel's glass: the largest circle in its square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Round {
    pub center: Point,
    pub radius: u32,
}

/// A point as seen from the center of a round panel: how far out, and at which
/// angle, in degrees clockwise from 12 o'clock, as a dial counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Polar {
    pub distance: u32,
    pub degrees: u16,
}

impl Round {
    /// The circle inscribed in a panel of `size`.
    pub fn inscribed(size: Size) -> Self {
        let half = |side: u32| i32::try_from(side / 2).unwrap_or(i32::MAX);
        Self {
            center: Point::new(half(size.width), half(size.height)),
            radius: size.width.min(size.height) / 2,
        }
    }

    /// Whether `point` is on the glass.
    pub fn contains(&self, point: Point) -> bool {
        let offset = point - self.center;
        let squared = |v: i32| i64::from(v) * i64::from(v);
        squared(offset.x) + squared(offset.y) <= i64::from(self.radius).pow(2)
    }

    /// `point` in polar coordinates around the center.
    pub fn polar(&self, point: Point) -> Polar {
        // Pixel offsets are far below 2^24, so `f32` holds them exactly.
        let dx = (point.x - self.center.x) as f32;
        let dy = (point.y - self.center.y) as f32;
        let distance = libm::sqrtf(dx * dx + dy * dy);
        // atan2 counts from 3 o'clock, counter-clockwise, with y up; swapping its
        // arguments and turning y down gives 12 o'clock, clockwise.
        let degrees = libm::atan2f(dx, -dy).to_degrees();
        let degrees = if degrees < 0.0 {
            degrees + 360.0
        } else {
            degrees
        };
        Polar {
            // `as` from a float saturates, and both values are in range.
            distance: libm::roundf(distance) as u32,
            degrees: libm::roundf(degrees) as u16 % 360,
        }
    }
}
// ANCHOR_END: round

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: u16, y: u16) -> TouchPoint {
        TouchPoint { id: 0, x, y }
    }

    // ANCHOR: corners
    /// A 480 × 272 panel whose controller reports in its own pixels, and the
    /// display corners its four corners land on: top left, top right, bottom
    /// right, bottom left of the panel.
    fn corners(rotation: Rotation) -> [Option<Point>; 4] {
        let panel = Size::new(480, 272);
        let transform = Transform::rotated((480, 272), panel, rotation);
        [at(0, 0), at(479, 0), at(479, 271), at(0, 271)].map(|p| transform.apply(p))
    }

    #[test]
    fn the_four_corners_land_where_the_picture_is_turned() {
        let p = |x, y| Some(Point::new(x, y));
        assert_eq!(
            corners(Rotation::Deg0),
            [p(0, 0), p(479, 0), p(479, 271), p(0, 271)]
        );
        // A quarter turn: the panel's top right is the picture's top left.
        assert_eq!(
            corners(Rotation::Deg90),
            [p(0, 479), p(0, 0), p(271, 0), p(271, 479)]
        );
        assert_eq!(
            corners(Rotation::Deg180),
            [p(479, 271), p(0, 271), p(0, 0), p(479, 0)]
        );
        assert_eq!(
            corners(Rotation::Deg270),
            [p(271, 0), p(271, 479), p(0, 479), p(0, 0)]
        );
    }
    // ANCHOR_END: corners

    #[test]
    fn a_turned_display_has_the_panel_s_sides_swapped() {
        let panel = Size::new(480, 272);
        let turned = Transform::rotated((480, 272), panel, Rotation::Deg90);
        assert_eq!(turned.display, Size::new(272, 480));
    }

    #[test]
    fn a_coarser_controller_is_scaled_to_the_panel() {
        // A controller that reports 0 to 4095 on both axes, on a 480 × 480 panel.
        let transform = Transform::new((4096, 4096), Size::new(480, 480));
        assert_eq!(transform.apply(at(0, 0)), Some(Point::new(0, 0)));
        assert_eq!(transform.apply(at(2048, 1024)), Some(Point::new(240, 120)));
        assert_eq!(transform.apply(at(4095, 4095)), Some(Point::new(479, 479)));
        assert_eq!(transform.apply(at(4096, 0)), None);
    }

    #[test]
    fn the_round_glass_and_its_dial() {
        let round = Round::inscribed(Size::new(480, 480));
        assert_eq!(round.center, Point::new(240, 240));
        assert!(round.contains(Point::new(240, 0)));
        assert!(!round.contains(Point::new(0, 0)));
        let polar = |x, y| round.polar(Point::new(x, y));
        assert_eq!(polar(240, 40).degrees, 0);
        assert_eq!(polar(440, 240).degrees, 90);
        assert_eq!(polar(240, 440).degrees, 180);
        assert_eq!(polar(40, 240).degrees, 270);
        assert_eq!(polar(340, 140).degrees, 45);
        assert_eq!(polar(240, 40).distance, 200);
    }
}
