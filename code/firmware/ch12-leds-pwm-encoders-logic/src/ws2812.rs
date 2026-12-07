//! A WS2812 chain's bits as pulses of two lengths, for a peripheral that times pulses
//! (the RMT).

use crate::Rgb;

// ANCHOR: timing
/// One bit on the wire: high for `high` ticks, then low for `low` ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pulse {
    pub high: u16,
    pub low: u16,
}

/// The pulses for a zero and a one, and the low time that ends a frame, in ticks of
/// the clock that times them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub zero: Pulse,
    pub one: Pulse,
    pub reset: u16,
}

impl Timing {
    /// The WS2812B's datasheet values: a zero is 400 ns high and 850 ns low, a one
    /// 800 ns high and 450 ns low, each within 150 ns; a frame ends after the line
    /// stays low for more than 280 µs on recent parts (50 µs on older ones).
    const ZERO_NS: (u32, u32) = (400, 850);
    const ONE_NS: (u32, u32) = (800, 450);
    const RESET_NS: u32 = 300_000;

    /// The timing in ticks of a `mhz` clock, or `None` if a duration does not fit
    /// in the RMT's 15-bit pulse length.
    pub fn at_mhz(mhz: u32) -> Option<Self> {
        let ticks = |ns: u32| {
            let ticks = u16::try_from(ns.checked_mul(mhz)? / 1_000).ok()?;
            (ticks <= 0x7fff).then_some(ticks)
        };
        let pulse = |(high, low)| {
            Some(Pulse {
                high: ticks(high)?,
                low: ticks(low)?,
            })
        };
        Some(Self {
            zero: pulse(Self::ZERO_NS)?,
            one: pulse(Self::ONE_NS)?,
            reset: ticks(Self::RESET_NS)?,
        })
    }
}
// ANCHOR_END: timing

// ANCHOR: pulses
/// The pulses for `colors`, 24 per LED: green, red, then blue, most significant bit
/// first, the order the WS2812 shifts them in.
pub fn pulses<'a>(
    colors: &'a [Rgb],
    timing: &'a Timing,
) -> impl Iterator<Item = Pulse> + 'a {
    colors
        .iter()
        .flat_map(|color| [color.g, color.r, color.b])
        .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1 == 1))
        .map(|one| if one { timing.one } else { timing.zero })
}
// ANCHOR_END: pulses

#[cfg(test)]
mod tests {
    use super::*;

    fn timing() -> Timing {
        Timing::at_mhz(80).expect("80 MHz fits")
    }

    #[test]
    fn eighty_megahertz_ticks() {
        let t = timing();
        assert_eq!(t.zero, Pulse { high: 32, low: 68 });
        assert_eq!(t.one, Pulse { high: 64, low: 36 });
        assert_eq!(t.reset, 24_000);
        // Every bit lasts 1.25 µs.
        assert_eq!(t.zero.high + t.zero.low, 100);
        assert_eq!(t.one.high + t.one.low, 100);
    }

    #[test]
    fn a_reset_too_long_for_the_rmt_is_refused() {
        // 300 µs at 160 MHz is 48,000 ticks, more than 15 bits hold.
        assert_eq!(Timing::at_mhz(160), None);
    }

    #[test]
    fn green_goes_first_most_significant_bit_first() {
        let t = timing();
        let color = [Rgb::new(0x00, 0x80, 0x01)];
        let bits: Vec<bool> = pulses(&color, &t).map(|p| p == t.one).collect();
        assert_eq!(bits.len(), 24);
        // Green 0x80: a one, then seven zeros.
        assert!(bits[0] && !bits[1..8].iter().any(|&b| b));
        // Red 0x00: eight zeros.
        assert!(!bits[8..16].iter().any(|&b| b));
        // Blue 0x01: seven zeros, then a one.
        assert!(!bits[16..23].iter().any(|&b| b) && bits[23]);
    }
}
