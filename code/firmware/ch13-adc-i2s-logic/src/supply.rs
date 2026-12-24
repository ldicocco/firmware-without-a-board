//! The bench supply the Lab Monitor watches, seen through a voltage divider.

use core::fmt;

// ANCHOR: millivolts
/// A voltage in whole millivolts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Millivolts(pub u32);

impl fmt::Display for Millivolts {
    /// Volts with two decimals, rounded: `12.00 V`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let centivolts = (self.0 + 5) / 10;
        write!(f, "{}.{:02} V", centivolts / 100, centivolts % 100)
    }
}
// ANCHOR_END: millivolts

// ANCHOR: divider
/// Two resistors from the supply to ground, with the ADC pad between them: the pad
/// sees `bottom / (top + bottom)` of the supply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divider {
    pub top_ohms: u32,
    pub bottom_ohms: u32,
}

/// 100 kΩ over 20 kΩ: the pad sees a sixth of the supply, so 12 V reads as 2 V and
/// the largest supply that stays inside the S3's 12 dB range (esp-hal's `_11dB`,
/// about 3.1 V) is about 18 V.
pub const BENCH_DIVIDER: Divider = Divider {
    top_ohms: 100_000,
    bottom_ohms: 20_000,
};

impl Divider {
    /// The supply voltage that puts `pad` on the ADC pad, rounded to the millivolt.
    pub fn supply(&self, pad: Millivolts) -> Millivolts {
        let total = u64::from(self.top_ohms) + u64::from(self.bottom_ohms);
        let bottom = u64::from(self.bottom_ohms).max(1);
        let supply = (u64::from(pad.0) * total + bottom / 2) / bottom;
        Millivolts(u32::try_from(supply).unwrap_or(u32::MAX))
    }
}
// ANCHOR_END: divider

// ANCHOR: supply
/// Where a supply voltage stands against its nominal value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupplyState {
    Low,
    Good,
    High,
}

impl fmt::Display for SupplyState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SupplyState::Low => "low",
            SupplyState::Good => "good",
            SupplyState::High => "high",
        })
    }
}

/// A nominal voltage and the tolerance around it, in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Supply {
    pub nominal: Millivolts,
    pub tolerance_percent: u32,
}

/// The bench's 12 V rail, within 5 %: from 11.40 V to 12.60 V.
pub const BENCH_SUPPLY: Supply = Supply {
    nominal: Millivolts(12_000),
    tolerance_percent: 5,
};

impl Supply {
    pub fn state(&self, value: Millivolts) -> SupplyState {
        let margin = self.nominal.0 * self.tolerance_percent / 100;
        match value.0 {
            v if v < self.nominal.0 - margin => SupplyState::Low,
            v if v > self.nominal.0 + margin => SupplyState::High,
            _ => SupplyState::Good,
        }
    }
}
// ANCHOR_END: supply

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volts_print_with_two_rounded_decimals() {
        assert_eq!(Millivolts(12_000).to_string(), "12.00 V");
        assert_eq!(Millivolts(11_104).to_string(), "11.10 V");
        assert_eq!(Millivolts(11_105).to_string(), "11.11 V");
        assert_eq!(Millivolts(5).to_string(), "0.01 V");
    }

    #[test]
    fn the_bench_divider_multiplies_the_pad_by_six() {
        assert_eq!(BENCH_DIVIDER.supply(Millivolts(2_000)), Millivolts(12_000));
        assert_eq!(BENCH_DIVIDER.supply(Millivolts(1_851)), Millivolts(11_106));
        assert_eq!(BENCH_DIVIDER.supply(Millivolts(0)), Millivolts(0));
    }

    #[test]
    fn five_percent_either_side_is_good() {
        assert_eq!(BENCH_SUPPLY.state(Millivolts(11_400)), SupplyState::Good);
        assert_eq!(BENCH_SUPPLY.state(Millivolts(11_399)), SupplyState::Low);
        assert_eq!(BENCH_SUPPLY.state(Millivolts(12_600)), SupplyState::Good);
        assert_eq!(BENCH_SUPPLY.state(Millivolts(12_601)), SupplyState::High);
    }
}
