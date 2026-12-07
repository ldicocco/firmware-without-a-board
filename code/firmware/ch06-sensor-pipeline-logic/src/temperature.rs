//! A temperature in hundredths of a degree Celsius.

use core::fmt;

// ANCHOR: temperature
/// A temperature in hundredths of a degree Celsius: 28.12 °C is 2812.
///
/// Whole numbers keep every chip's arithmetic identical to the host's, so a run
/// in the emulator and a test on your computer compute the same values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Temperature(i32);

impl Temperature {
    pub const fn from_centi(centi: i32) -> Self {
        Self(centi)
    }

    pub const fn centi(self) -> i32 {
        self.0
    }
}

impl fmt::Display for Temperature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        write!(f, "{sign}{}.{:02} °C", abs / 100, abs % 100)
    }
}
// ANCHOR_END: temperature

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_two_decimals_and_the_unit() {
        let shown = |centi| Temperature::from_centi(centi).to_string();
        assert_eq!(shown(2812), "28.12 °C");
        assert_eq!(shown(2200), "22.00 °C");
        assert_eq!(shown(5), "0.05 °C");
        assert_eq!(shown(0), "0.00 °C");
        assert_eq!(shown(-5), "-0.05 °C");
        assert_eq!(shown(-1250), "-12.50 °C");
        assert_eq!(shown(i32::MIN), "-21474836.48 °C");
    }

    #[test]
    fn orders_like_the_numbers() {
        assert!(Temperature::from_centi(-100) < Temperature::from_centi(2800));
    }
}
