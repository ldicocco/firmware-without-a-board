//! The round instrument's arithmetic: a heading from the magnetometer and a
//! bubble from the accelerometer, as esp32sim's Mosaico C demo computes them, so
//! that the two faces can be compared on the same emulated panel.

// ANCHOR: attitude
/// The board's sensors, turned into the screen's frame: x to the right, y down
/// the screen, z into the case.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Attitude {
    /// The accelerometer, in g: at rest, the reaction to gravity.
    pub acceleration: [f32; 3],
    /// The magnetometer, in µT, if the board has one.
    pub field: Option<[f32; 3]>,
}

/// What the face shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Face {
    /// The compass: where the needle points, in whole degrees clockwise from
    /// the screen's right, and the heading of the screen's top edge.
    pub compass: Option<Compass>,
    /// The bubble's center, in pixels from the level's center.
    pub bubble: (i32, i32),
    /// How far the screen is turned from upright, in whole degrees.
    pub roll: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Compass {
    pub needle: i32,
    pub heading: i32,
    /// Where the "N" beyond the needle's tip goes, from the face's center.
    pub north: (i32, i32),
}
// ANCHOR_END: attitude

/// The level's ring and its bubble, and the compass needle, in pixels.
pub const LEVEL_RADIUS: i32 = 64;
pub const BUBBLE_RADIUS: i32 = 14;
pub const NEEDLE_LENGTH: i32 = 100;

// ANCHOR: face
impl Face {
    pub fn new(attitude: &Attitude) -> Self {
        let [ax, ay, _] = attitude.acceleration;
        // The accelerometer reads the reaction to gravity: the bubble goes the
        // other way, as far as the ring lets it.
        let room = LEVEL_RADIUS - BUBBLE_RADIUS;
        let (mut bx, mut by) = (whole(-ax * 64.0), whole(-ay * 64.0));
        let r = libm::sqrtf(f32_from(bx * bx + by * by));
        if r > f32_from(room) {
            (bx, by) = (
                truncate(f32_from(bx * room) / r),
                truncate(f32_from(by * room) / r),
            );
        }
        let compass = attitude.field.map(|[x, y, _]| {
            let field = libm::atan2f(y, x);
            let reach = f32_from(NEEDLE_LENGTH + 22);
            Compass {
                needle: whole(field.to_degrees()).rem_euclid(360),
                heading: whole(270.0 - field.to_degrees()).rem_euclid(360),
                north: (
                    truncate(libm::cosf(field) * reach),
                    truncate(libm::sinf(field) * reach),
                ),
            }
        });
        Self {
            compass,
            bubble: (bx, by),
            roll: whole(libm::atan2f(-ax, -ay).to_degrees()),
        }
    }
}

/// The compass point of a heading: N, NE, E and so on.
pub fn cardinal(heading: i32) -> &'static str {
    const NAMES: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    let sector = (heading + 22).rem_euclid(360) / 45;
    usize::try_from(sector).map_or("N", |i| NAMES[i])
}
// ANCHOR_END: face

/// Rounds to the nearest whole number, halves to even, as C's `lrintf` does.
/// Values beyond `i32` saturate, as `as` does.
fn whole(x: f32) -> i32 {
    truncate(libm::rintf(x))
}

/// Drops the fraction, as C does when it stores a float in an integer.
fn truncate(x: f32) -> i32 {
    x as i32
}

/// An integer of a pixel's size as a float: exact below 2^24.
fn f32_from(x: i32) -> f32 {
    x as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Upright and at rest on `mosaico`, as Chapter 9 read it.
    const AT_REST: Attitude = Attitude {
        acceleration: [0.0, -1.0, 0.0],
        field: Some([20.2, 0.0, -40.2]),
    };

    #[test]
    fn at_rest_the_bubble_sits_at_the_bottom_and_the_top_faces_west() {
        let face = Face::new(&AT_REST);
        assert_eq!(face.bubble, (0, 50));
        assert_eq!(face.roll, 0);
        let compass = face.compass.unwrap();
        assert_eq!((compass.needle, compass.heading), (0, 270));
        assert_eq!(compass.north, (122, 0));
        assert_eq!(cardinal(compass.heading), "W");
    }

    #[test]
    fn lying_flat_centers_the_bubble() {
        let flat = Attitude {
            acceleration: [0.0, 0.0, -1.0],
            field: None,
        };
        let face = Face::new(&flat);
        assert_eq!((face.bubble, face.compass), ((0, 0), None));
    }

    #[test]
    fn the_bubble_stays_inside_the_ring() {
        let tilted = Attitude {
            acceleration: [-0.71, -0.65, -0.29],
            field: None,
        };
        let (x, y) = Face::new(&tilted).bubble;
        assert!(x * x + y * y <= 50 * 50, "({x}, {y})");
        assert_eq!((x, y), (36, 34));
    }

    #[test]
    fn cardinals_split_the_circle_in_eighths() {
        let names: heapless::Vec<&str, 9> = [0, 22, 23, 90, 180, 270, 337, 338, 359]
            .map(cardinal)
            .into_iter()
            .collect();
        assert_eq!(names, ["N", "N", "NE", "E", "S", "W", "NW", "N", "N"]);
    }

    #[test]
    fn rounding_is_to_even_as_in_c() {
        assert_eq!([0.5, 1.5, 2.5, -0.5].map(whole), [0, 2, 2, 0]);
    }
}
