//! Colors, and brightness as the eye sees it.

// ANCHOR: lightness
/// How bright something should look, from 0 (off) to 100 (full): CIE 1931 lightness,
/// L*. The eye's response is far from linear: an LED at half its power looks much
/// brighter than half as bright, so a dimmer that steps the power evenly seems to
/// change only near the bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Lightness(u8);

impl Lightness {
    pub const OFF: Lightness = Lightness(0);
    pub const FULL: Lightness = Lightness(100);

    /// A lightness in percent, or `None` above 100.
    pub const fn new(percent: u8) -> Option<Self> {
        if percent <= 100 {
            Some(Self(percent))
        } else {
            None
        }
    }

    pub const fn percent(self) -> u8 {
        self.0
    }

    /// The share of full power that looks this bright, in thousandths: CIE 1931's
    /// formula, `L* / 903.3` up to 8 and `((L* + 16) / 116)³` above, in whole numbers.
    pub fn power_per_mille(self) -> u16 {
        let l = u32::from(self.0);
        let per_mille = if l <= 8 {
            l * 10_000 / 9_033
        } else {
            (l + 16).pow(3) * 1_000 / 116_u32.pow(3)
        };
        u16::try_from(per_mille).unwrap_or(1_000)
    }

    /// The PWM duty, in percent, that looks this bright.
    pub fn duty_percent(self) -> u8 {
        let rounded = (self.power_per_mille() + 5) / 10;
        u8::try_from(rounded).unwrap_or(100)
    }
}
// ANCHOR_END: lightness

// ANCHOR: rgb
/// A color as a WS2812 takes it: eight bits each of red, green and blue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const OFF: Rgb = Rgb::new(0, 0, 0);
    pub const WHITE: Rgb = Rgb::new(255, 255, 255);
    pub const GREEN: Rgb = Rgb::new(0, 255, 0);
    pub const AMBER: Rgb = Rgb::new(255, 140, 0);
    pub const RED: Rgb = Rgb::new(255, 0, 0);

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// This color at `lightness`: every channel scaled by the power that looks that
    /// bright.
    pub fn dimmed(self, lightness: Lightness) -> Rgb {
        let power = u32::from(lightness.power_per_mille());
        let scale = |channel: u8| {
            let scaled = (u32::from(channel) * power + 500) / 1_000;
            u8::try_from(scaled).unwrap_or(u8::MAX)
        };
        Rgb::new(scale(self.r), scale(self.g), scale(self.b))
    }
}
// ANCHOR_END: rgb

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_ends_are_off_and_full_power() {
        assert_eq!(Lightness::OFF.power_per_mille(), 0);
        assert_eq!(Lightness::FULL.power_per_mille(), 1_000);
        assert_eq!(Lightness::new(101), None);
    }

    #[test]
    fn half_as_bright_takes_a_fifth_of_the_power() {
        // L* = 50 is Y = 0.184.
        assert_eq!(
            Lightness::new(50).map(Lightness::power_per_mille),
            Some(184)
        );
        assert_eq!(Lightness::new(50).map(Lightness::duty_percent), Some(18));
    }

    #[test]
    fn full_lightness_keeps_the_color() {
        assert_eq!(Rgb::AMBER.dimmed(Lightness::FULL), Rgb::AMBER);
        assert_eq!(Rgb::AMBER.dimmed(Lightness::OFF), Rgb::OFF);
    }

    proptest! {
        #[test]
        fn more_lightness_never_means_less_power(a in 0_u8..=100, b in 0_u8..=100) {
            let (low, high) = (a.min(b), a.max(b));
            let power = |p| Lightness::new(p).map(Lightness::power_per_mille);
            prop_assert!(power(low) <= power(high));
        }

        #[test]
        fn dimming_never_brightens(r: u8, g: u8, b: u8, percent in 0_u8..=100) {
            let color = Rgb::new(r, g, b);
            let dim = color.dimmed(Lightness::new(percent).expect("in range"));
            prop_assert!(dim.r <= r && dim.g <= g && dim.b <= b);
        }
    }
}
