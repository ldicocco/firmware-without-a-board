//! From samples to intentions: a state machine that turns a stream of samples
//! (time, and where the finger is, if it is down) into taps, long presses and
//! swipes. Time comes in with each sample instead of from a clock, so a test
//! decides exactly when everything happens.

use core::fmt;
use embedded_graphics::prelude::Point;

// ANCHOR: types
/// One look at the glass: when, and where the finger is, or `None` if no finger
/// is down. Only one finger counts; a second one is ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub at_ms: u64,
    pub point: Option<Point>,
}

/// Which way a swipe went, in display coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// What the user meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    /// A short touch that stayed in place, reported when the finger lifts.
    Tap(Point),
    /// A touch that stayed in place for long enough, reported while the finger is
    /// still down.
    LongPress(Point),
    /// A quick stroke, mostly along one axis, reported when the finger lifts.
    Swipe {
        direction: Direction,
        from: Point,
        to: Point,
    },
}
// ANCHOR_END: types

// ANCHOR: thresholds
/// The rules' numbers. Pixels are display pixels: on a denser panel, raise the
/// distances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
    /// How far a finger may drift and still be "in place".
    pub slop: u32,
    /// How long a touch in place lasts before it is a long press.
    pub long_press_ms: u64,
    /// How far a swipe must go along its axis.
    pub swipe_distance: u32,
    /// How long a swipe may take, from landing to lifting.
    pub swipe_ms: u64,
}

impl Thresholds {
    /// Starting values for the book's panels: tune them on the board.
    pub const DEFAULT: Self = Self {
        slop: 12,
        long_press_ms: 600,
        swipe_distance: 80,
        swipe_ms: 500,
    };
}

impl Default for Thresholds {
    fn default() -> Self {
        Self::DEFAULT
    }
}
// ANCHOR_END: thresholds

// ANCHOR: state
/// Where the recognizer is between samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// No finger down.
    Idle,
    /// A finger down since `since_ms`, still within `slop` of where it landed.
    Pressed { since_ms: u64, origin: Point },
    /// A long press was reported; nothing more until the finger lifts.
    Held,
    /// A finger that left the slop circle: a swipe or a drag, decided on lifting.
    Moving {
        since_ms: u64,
        origin: Point,
        last: Point,
    },
}
// ANCHOR_END: state

/// Turns samples into gestures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recognizer {
    thresholds: Thresholds,
    state: State,
}

impl Recognizer {
    pub const fn new(thresholds: Thresholds) -> Self {
        Self {
            thresholds,
            state: State::Idle,
        }
    }

    /// Whether a finger is down, as far as the recognizer knows.
    pub fn is_touching(&self) -> bool {
        self.state != State::Idle
    }

    // ANCHOR: update
    /// Takes the next sample, and returns a gesture if this sample completes one.
    pub fn update(&mut self, sample: Sample) -> Option<Gesture> {
        let Thresholds {
            slop,
            long_press_ms,
            ..
        } = self.thresholds;
        let (next, gesture) = match (self.state, sample.point) {
            (State::Idle, None) => (State::Idle, None),
            (State::Idle, Some(origin)) => (
                State::Pressed {
                    since_ms: sample.at_ms,
                    origin,
                },
                None,
            ),
            (State::Pressed { since_ms, origin }, Some(point)) => {
                if distance_squared(origin, point) > u64::from(slop).pow(2) {
                    let moving = State::Moving {
                        since_ms,
                        origin,
                        last: point,
                    };
                    (moving, None)
                } else if sample.at_ms.saturating_sub(since_ms) >= long_press_ms {
                    (State::Held, Some(Gesture::LongPress(origin)))
                } else {
                    (self.state, None)
                }
            }
            (State::Pressed { since_ms, origin }, None) => {
                // A finger held in place for long, whose samples were lost before
                // the recognizer saw the time pass: late, but a long press.
                let gesture = if sample.at_ms.saturating_sub(since_ms) >= long_press_ms
                {
                    Gesture::LongPress(origin)
                } else {
                    Gesture::Tap(origin)
                };
                (State::Idle, Some(gesture))
            }
            (State::Held, Some(_)) => (State::Held, None),
            (State::Held, None) => (State::Idle, None),
            (
                State::Moving {
                    since_ms, origin, ..
                },
                Some(last),
            ) => (
                State::Moving {
                    since_ms,
                    origin,
                    last,
                },
                None,
            ),
            (
                State::Moving {
                    since_ms,
                    origin,
                    last,
                },
                None,
            ) => {
                let duration = sample.at_ms.saturating_sub(since_ms);
                (State::Idle, self.swipe(origin, last, duration))
            }
        };
        self.state = next;
        gesture
    }
    // ANCHOR_END: update

    // ANCHOR: swipe
    /// A stroke from `from` to `to` in `duration_ms` is a swipe if it went far
    /// enough, fast enough, and at least twice as far along one axis as along the
    /// other. Anything else is a drag, which is no gesture.
    fn swipe(&self, from: Point, to: Point, duration_ms: u64) -> Option<Gesture> {
        let delta = to - from;
        let (horizontal, vertical) = (delta.x.unsigned_abs(), delta.y.unsigned_abs());
        let (major, minor) = (horizontal.max(vertical), horizontal.min(vertical));
        if major < self.thresholds.swipe_distance
            || duration_ms > self.thresholds.swipe_ms
            || major < 2 * minor
        {
            return None;
        }
        let direction = match (horizontal > vertical, delta.x < 0, delta.y < 0) {
            (true, true, _) => Direction::Left,
            (true, false, _) => Direction::Right,
            (false, _, true) => Direction::Up,
            (false, _, false) => Direction::Down,
        };
        Some(Gesture::Swipe {
            direction,
            from,
            to,
        })
    }
    // ANCHOR_END: swipe
}

impl Default for Recognizer {
    fn default() -> Self {
        Self::new(Thresholds::DEFAULT)
    }
}

fn distance_squared(a: Point, b: Point) -> u64 {
    let delta = a - b;
    let squared = |v: i32| u64::from(v.unsigned_abs()).pow(2);
    squared(delta.x) + squared(delta.y)
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Direction::Left => "left",
            Direction::Right => "right",
            Direction::Up => "up",
            Direction::Down => "down",
        })
    }
}

impl fmt::Display for Gesture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Gesture::Tap(p) => write!(f, "tap at ({}, {})", p.x, p.y),
            Gesture::LongPress(p) => write!(f, "long press at ({}, {})", p.x, p.y),
            Gesture::Swipe {
                direction,
                from,
                to,
            } => write!(
                f,
                "swipe {direction} from ({}, {}) to ({}, {})",
                from.x, from.y, to.x, to.y
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // ANCHOR: helpers
    /// Samples every `step_ms` along `points`, from time `start_ms`, then one with
    /// no finger: a whole contact, as a touch task would see it.
    fn contact(start_ms: u64, step_ms: u64, points: &[Point]) -> Vec<Sample> {
        let times = (0..).map(|index| start_ms + index * step_ms);
        let places = points.iter().map(|&point| Some(point)).chain([None]);
        times
            .zip(places)
            .map(|(at_ms, point)| Sample { at_ms, point })
            .collect()
    }

    /// Every gesture the samples complete, in order.
    fn gestures(samples: &[Sample]) -> Vec<Gesture> {
        let mut recognizer = Recognizer::default();
        samples
            .iter()
            .filter_map(|&sample| recognizer.update(sample))
            .collect()
    }

    /// `count` points from `from` to `to`, evenly spaced.
    fn line(from: Point, to: Point, count: i32) -> Vec<Point> {
        (0..count)
            .map(|i| from + (to - from) * i / (count - 1).max(1))
            .collect()
    }
    // ANCHOR_END: helpers

    // ANCHOR: cases
    #[test]
    fn a_short_touch_in_place_is_a_tap() {
        let p = Point::new(100, 100);
        let samples = contact(0, 15, &[p, p + Point::new(3, -2), p]);
        assert_eq!(gestures(&samples), [Gesture::Tap(p)]);
    }

    #[test]
    fn a_long_press_fires_while_the_finger_is_still_down() {
        let p = Point::new(50, 60);
        let mut recognizer = Recognizer::default();
        let mut at = |at_ms, point| recognizer.update(Sample { at_ms, point });
        assert_eq!(at(0, Some(p)), None);
        assert_eq!(at(585, Some(p)), None);
        assert_eq!(at(600, Some(p)), Some(Gesture::LongPress(p)));
        // Nothing more: not while it stays, not when it lifts.
        assert_eq!(at(900, Some(p + Point::new(40, 0))), None);
        assert_eq!(at(915, None), None);
    }

    #[test]
    fn a_quick_stroke_is_a_swipe_and_a_slow_one_is_not() {
        let (from, to) = (Point::new(400, 240), Point::new(160, 240));
        let quick = contact(0, 15, &line(from, to, 16));
        let left = Gesture::Swipe {
            direction: Direction::Left,
            from,
            to,
        };
        assert_eq!(gestures(&quick), [left]);
        // The same path over 1.5 s is a drag.
        let slow = contact(0, 100, &line(from, to, 16));
        assert_eq!(gestures(&slow), []);
    }

    #[test]
    fn a_diagonal_stroke_is_no_swipe() {
        let samples = contact(0, 15, &line(Point::new(0, 0), Point::new(150, 120), 10));
        assert_eq!(gestures(&samples), []);
    }

    #[test]
    fn a_release_after_a_long_press_that_moved_is_nothing() {
        let p = Point::new(200, 200);
        let mut points = vec![p; 45];
        points.extend(line(p, Point::new(400, 200), 5));
        assert_eq!(gestures(&contact(0, 15, &points)), [Gesture::LongPress(p)]);
    }

    #[test]
    fn a_long_touch_whose_samples_were_lost_is_a_late_long_press() {
        let p = Point::new(10, 10);
        let samples = [
            Sample {
                at_ms: 0,
                point: Some(p),
            },
            Sample {
                at_ms: 700,
                point: None,
            },
        ];
        assert_eq!(gestures(&samples), [Gesture::LongPress(p)]);
    }
    // ANCHOR_END: cases

    // ANCHOR: properties
    /// A point within `slop` of the origin, as a finger's tremor moves it.
    fn jitter(slop: i32) -> impl Strategy<Value = Point> {
        (-slop..=slop, -slop..=slop)
            .prop_filter("inside the circle", move |(x, y)| {
                x * x + y * y <= slop * slop
            })
            .prop_map(|(x, y)| Point::new(x, y))
    }

    proptest! {
        #[test]
        fn any_short_trembling_touch_is_one_tap(
            origin in (0..480, 0..480).prop_map(|(x, y)| Point::new(x, y)),
            tremor in prop::collection::vec(jitter(12), 1..30),
            step_ms in 5_u64..20,
        ) {
            // The finger lands at `origin` and trembles around it.
            let trembles = tremor.iter().map(|&t| origin + t);
            let points: Vec<Point> = std::iter::once(origin).chain(trembles).collect();
            let samples = contact(0, step_ms, &points);
            // Short: the finger lifts before a long press could fire.
            prop_assume!(samples.last().is_some_and(|lift| lift.at_ms < 600));
            prop_assert_eq!(gestures(&samples), vec![Gesture::Tap(origin)]);
        }

        #[test]
        fn a_quick_straight_stroke_swipes_its_way(
            from in (100..380, 100..380).prop_map(|(x, y)| Point::new(x, y)),
            length in 80_i32..100,
            axis in 0_usize..4,
            tremor in prop::collection::vec(jitter(4), 12),
        ) {
            let (direction, delta) = [
                (Direction::Left, Point::new(-length, 0)),
                (Direction::Right, Point::new(length, 0)),
                (Direction::Up, Point::new(0, -length)),
                (Direction::Down, Point::new(0, length)),
            ][axis];
            let mut points = line(from, from + delta, 12);
            for (point, &t) in points.iter_mut().zip(&tremor).skip(1) {
                *point += t;
            }
            let last = points[points.len() - 1];
            let travel = last - from;
            prop_assume!(travel.x.unsigned_abs().max(travel.y.unsigned_abs()) >= 80);
            let found = gestures(&contact(0, 15, &points));
            prop_assert_eq!(found, vec![Gesture::Swipe { direction, from, to: last }]);
        }

        #[test]
        fn one_contact_is_at_most_one_gesture(
            points in prop::collection::vec(
                (0..480, 0..480).prop_map(|(x, y)| Point::new(x, y)), 1..60),
            step_ms in 1_u64..50,
        ) {
            prop_assert!(gestures(&contact(0, step_ms, &points)).len() <= 1);
        }
    }
    // ANCHOR_END: properties
}
