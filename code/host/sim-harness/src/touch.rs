//! Touch gestures as esp32sim script lines (Chapter 15): a finger that lands, moves
//! along a path and lifts, at exact emulated times. A test builds the gestures it
//! needs here instead of writing coordinates by hand, and the same text, saved to a
//! file, drives the program from the command line with `--script`.

use std::fmt::Write;
use std::time::Duration;

// ANCHOR: script
/// A script of touches, in esp32sim's `--script` format: `<seconds> touch <x> <y>
/// <1|0>`, one line per change, with the contact's number after it for any finger
/// but the first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TouchScript {
    lines: Vec<(Duration, String)>,
}

/// Which finger a gesture is made with: 0, the first, unless a board's controller
/// reports more than one (`waveshare-amoled175`'s reports two, an FT5x06 on the
/// `custom` board five).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contact(pub u8);

impl Contact {
    /// The `touch` line for this finger at (x, y), down or lifted.
    fn action(self, (x, y): (u16, u16), down: bool) -> String {
        let down = u8::from(down);
        match self {
            Contact(0) => format!("touch {x} {y} {down}"),
            Contact(number) => format!("touch {x} {y} {down} {number}"),
        }
    }
}

impl TouchScript {
    /// How often a moving finger is reported: every 10 ms, faster than any
    /// firmware in the book samples.
    pub const STEP: Duration = Duration::from_millis(10);

    pub fn new() -> Self {
        Self::default()
    }

    /// A finger that lands on the first point of `path` at `at`, moves to each next
    /// point [`Self::STEP`] later, and lifts one step after the last.
    pub fn stroke(&mut self, at: Duration, path: &[(u16, u16)]) -> &mut Self {
        self.stroke_with(Contact::default(), at, path)
    }

    /// [`Self::stroke`] with the finger `contact`. Lines at the same time keep the
    /// order they were added in, so two strokes made one after the other in the
    /// script move their fingers together.
    pub fn stroke_with(
        &mut self,
        contact: Contact,
        at: Duration,
        path: &[(u16, u16)],
    ) -> &mut Self {
        let mut time = at;
        for &point in path {
            self.line(time, contact.action(point, true));
            time += Self::STEP;
        }
        if let Some(&point) = path.last() {
            self.line(time, contact.action(point, false));
        }
        self
    }

    /// A finger held still at `point` from `at` for `hold`: a tap when short, a
    /// long press when long.
    pub fn press(
        &mut self,
        at: Duration,
        point: (u16, u16),
        hold: Duration,
    ) -> &mut Self {
        let first = Contact::default();
        self.line(at, first.action(point, true));
        self.line(at + hold, first.action(point, false));
        self
    }

    /// A straight stroke from `from` to `to` that takes `duration`.
    pub fn swipe(
        &mut self,
        at: Duration,
        from: (u16, u16),
        to: (u16, u16),
        duration: Duration,
    ) -> &mut Self {
        let steps = (duration.as_millis() / Self::STEP.as_millis()).max(1);
        let points = usize::try_from(steps).unwrap_or(usize::MAX);
        self.stroke(at, &line(from, to, points + 1))
    }

    /// When the last touch ends.
    pub fn end(&self) -> Duration {
        self.lines
            .iter()
            .map(|&(at, _)| at)
            .max()
            .unwrap_or_default()
    }

    /// The script's text, in time order.
    pub fn text(&self) -> String {
        let mut lines = self.lines.clone();
        // A stable sort: lines at the same time keep their order.
        lines.sort_by_key(|&(at, _)| at);
        lines.iter().fold(String::new(), |mut text, (at, action)| {
            let _ = writeln!(text, "{:.3} {action}", at.as_secs_f64());
            text
        })
    }

    fn line(&mut self, at: Duration, action: String) {
        self.lines.push((at, action));
    }
}
// ANCHOR_END: script

/// `count` points from `from` to `to`, both included, evenly spaced (at least
/// the two ends).
pub fn line(from: (u16, u16), to: (u16, u16), count: usize) -> Vec<(u16, u16)> {
    let last = count.max(2) - 1;
    let along = |a: u16, b: u16, i: usize| {
        let (a, b) = (f64::from(a), f64::from(b));
        let t = i as f64 / last as f64;
        // Rounded and between two `u16`s, so the conversion is exact.
        (a + (b - a) * t).round() as u16
    };
    (0..=last)
        .map(|i| (along(from.0, to.0, i), along(from.1, to.1, i)))
        .collect()
}

/// A circle of `radius` about `center` in `count` equal steps, from 12 o'clock,
/// clockwise: `count + 1` points, the last where the first is.
pub fn circle(center: (u16, u16), radius: u16, count: usize) -> Vec<(u16, u16)> {
    let (cx, cy, r) = (f64::from(center.0), f64::from(center.1), f64::from(radius));
    (0..=count)
        .map(|i| {
            let angle = std::f64::consts::TAU * i as f64 / count as f64;
            let x = cx + r * angle.sin();
            let y = cy - r * angle.cos();
            // On the panel, so both are well inside `u16`.
            (x.round() as u16, y.round() as u16)
        })
        .collect()
}

/// Points along a path through `corners`, `per_side` points a side.
pub fn polyline(corners: &[(u16, u16)], per_side: usize) -> Vec<(u16, u16)> {
    let mut points: Vec<(u16, u16)> = corners
        .windows(2)
        .flat_map(|pair| {
            let mut side = line(pair[0], pair[1], per_side + 1);
            side.pop();
            side
        })
        .collect();
    points.extend(corners.last());
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tap_is_two_lines_and_a_swipe_moves_every_step() {
        let mut script = TouchScript::new();
        script.press(Duration::from_secs(2), (10, 20), Duration::from_millis(80));
        script.swipe(
            Duration::from_secs(3),
            (400, 240),
            (160, 240),
            Duration::from_millis(40),
        );
        assert_eq!(
            script.text(),
            "2.000 touch 10 20 1\n2.080 touch 10 20 0\n\
             3.000 touch 400 240 1\n3.010 touch 340 240 1\n3.020 touch 280 240 1\n\
             3.030 touch 220 240 1\n3.040 touch 160 240 1\n3.050 touch 160 240 0\n"
        );
        assert_eq!(script.end(), Duration::from_millis(3050));
    }

    #[test]
    fn a_second_finger_carries_its_number_and_moves_with_the_first() {
        let mut script = TouchScript::new();
        let at = Duration::from_secs(1);
        script.stroke(at, &[(100, 100), (90, 90)]);
        script.stroke_with(Contact(1), at, &[(200, 200), (210, 210)]);
        assert_eq!(
            script.text(),
            "1.000 touch 100 100 1\n1.000 touch 200 200 1 1\n\
             1.010 touch 90 90 1\n1.010 touch 210 210 1 1\n\
             1.020 touch 90 90 0\n1.020 touch 210 210 0 1\n"
        );
    }

    #[test]
    fn a_circle_closes_and_a_polyline_visits_its_corners() {
        let ring = circle((100, 100), 50, 4);
        assert_eq!(
            ring,
            [(100, 50), (150, 100), (100, 150), (50, 100), (100, 50)]
        );
        let path = polyline(&[(0, 0), (10, 0), (10, 10)], 2);
        assert_eq!(path, [(0, 0), (5, 0), (10, 0), (10, 5), (10, 10)]);
    }
}
