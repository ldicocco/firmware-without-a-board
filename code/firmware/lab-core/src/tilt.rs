//! Whether the bench is level, from an accelerometer at rest. The Lab Monitor
//! lies on the bench, its panel up: gravity's reaction points out of the
//! panel, along z, and the tilt is the angle between the two.

use core::fmt;

// ANCHOR: tilt
/// The panel's tilt from level, in tenths of a degree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tilt(u16);

impl Tilt {
    /// Up to two degrees, a bench counts as level.
    pub const LEVEL: Self = Self(20);

    /// The tilt of an acceleration in any unit, or `None` for a reading of
    /// nothing at all (a sensor in free fall, or one that never converted).
    pub fn of(acceleration: [i16; 3]) -> Option<Self> {
        let [x, y, z] = acceleration.map(f32::from);
        let across = libm::sqrtf(x * x + y * y);
        if across == 0.0 && z == 0.0 {
            return None;
        }
        let tenths = libm::roundf(libm::atan2f(across, z).to_degrees() * 10.0);
        // An angle from 0 to 180 degrees: 0 to 1800 tenths.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(Self(tenths as u16))
    }

    pub fn tenths(self) -> u16 {
        self.0
    }

    pub fn is_level(self) -> bool {
        self <= Self::LEVEL
    }
}

impl fmt::Display for Tilt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (whole, tenth) = (self.0 / 10, self.0 % 10);
        if self.is_level() {
            write!(f, "level ({whole}.{tenth}°)")
        } else {
            write!(f, "tilted {whole}.{tenth}°")
        }
    }
}
// ANCHOR_END: tilt

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;

    use super::*;

    /// One g at the MPU-6500's ±2 g range.
    const G: i16 = 16_384;

    #[test]
    fn flat_on_the_bench_is_level() {
        let flat = Tilt::of([0, 0, G]).expect("a reading");
        assert_eq!(flat, Tilt(0));
        assert_eq!(flat.to_string(), "level (0.0°)");
    }

    #[test]
    fn a_few_degrees_off_is_tilted() {
        // sin(5°) and cos(5°) of a g.
        let tilted = Tilt::of([1428, 0, 16_322]).expect("a reading");
        assert_eq!(tilted.to_string(), "tilted 5.0°");
        assert!(!tilted.is_level());
        let upright = Tilt::of([0, -G, 0]).expect("a reading");
        assert_eq!(upright.tenths(), 900);
        let upside_down = Tilt::of([0, 0, -G]).expect("a reading");
        assert_eq!(upside_down.tenths(), 1800);
    }

    #[test]
    fn nothing_measured_is_no_tilt() {
        assert_eq!(Tilt::of([0; 3]), None);
    }
}
