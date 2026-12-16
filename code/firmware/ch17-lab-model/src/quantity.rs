//! What the Lab Monitor measures, one sample of all of it, and how the dashboard
//! writes a value.

use core::fmt;
use core::ops::{Index, IndexMut};

use crate::Minute;

// ANCHOR: quantity
/// The quantities on the dashboard. Every value is an `i32` in hundredths of its
/// unit: 2347 is 23.47 °C, 101325 is 1013.25 hPa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Temperature,
    Humidity,
    Pressure,
    Current,
}

impl Quantity {
    pub const ALL: [Self; 4] = [
        Self::Temperature,
        Self::Humidity,
        Self::Pressure,
        Self::Current,
    ];

    /// The quantity's place in [`Quantity::ALL`], and in every array of four
    /// values kept in that order.
    pub const fn index(self) -> usize {
        match self {
            Self::Temperature => 0,
            Self::Humidity => 1,
            Self::Pressure => 2,
            Self::Current => 3,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Temperature => "Temperature",
            Self::Humidity => "Humidity",
            Self::Pressure => "Pressure",
            Self::Current => "Supply current",
        }
    }

    pub const fn unit(self) -> &'static str {
        match self {
            Self::Temperature => "°C",
            Self::Humidity => "%",
            Self::Pressure => "hPa",
            Self::Current => "mA",
        }
    }

    /// How many decimals the dashboard shows: a tenth of a degree, whole units
    /// for the rest. A finer digit would only flicker.
    pub const fn decimals(self) -> u32 {
        match self {
            Self::Temperature => 1,
            _ => 0,
        }
    }

    /// `value` as the dashboard shows it, rounded to its decimals.
    pub fn show(self, value: i32) -> Shown {
        Shown::new(self, value)
    }
}
// ANCHOR_END: quantity

/// One sample of every quantity, taken at one minute of the lab's clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Readings {
    pub minute: Minute,
    values: [i32; 4],
}

impl Readings {
    pub const fn new(minute: Minute, values: [i32; 4]) -> Self {
        Self { minute, values }
    }
}

impl Index<Quantity> for Readings {
    type Output = i32;

    fn index(&self, quantity: Quantity) -> &i32 {
        &self.values[quantity.index()]
    }
}

impl IndexMut<Quantity> for Readings {
    fn index_mut(&mut self, quantity: Quantity) -> &mut i32 {
        &mut self.values[quantity.index()]
    }
}

// ANCHOR: shown
/// A value rounded to what the dashboard shows: 2347 hundredths of a degree
/// become 235 tenths, "23.5". Two values that look the same are equal, which is
/// what the view model compares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// The value in units of the last digit shown.
    digits: i32,
    decimals: u32,
    unit: &'static str,
}

impl Shown {
    fn new(quantity: Quantity, value: i32) -> Self {
        let decimals = quantity.decimals();
        let step = 10_i32.pow(2 - decimals);
        // Half a step away from zero, then truncate: rounds halves outwards.
        let half = if value < 0 { -step / 2 } else { step / 2 };
        Self {
            digits: value.saturating_add(half) / step,
            decimals,
            unit: quantity.unit(),
        }
    }

    /// The value in units of its last digit: tenths of a degree, whole mA.
    pub const fn digits(self) -> i32 {
        self.digits
    }

    /// The number without its unit, for a label of its own.
    pub fn number(self) -> Number {
        Number(self)
    }
}

/// The number of a [`Shown`] value: "23.5".
#[derive(Clone, Copy, Debug)]
pub struct Number(Shown);

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Shown {
            digits, decimals, ..
        } = self.0;
        let sign = if digits < 0 { "-" } else { "" };
        let abs = digits.unsigned_abs();
        match decimals {
            0 => write!(f, "{sign}{abs}"),
            _ => {
                let scale = 10_u32.pow(decimals);
                let width = usize::try_from(decimals).unwrap_or(1);
                write!(f, "{sign}{}.{:0width$}", abs / scale, abs % scale)
            }
        }
    }
}

impl fmt::Display for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.number(), self.unit)
    }
}
// ANCHOR_END: shown

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::ToString;

    use super::*;

    #[test]
    fn rounds_to_the_decimals_shown() {
        let t = |v| Quantity::Temperature.show(v).to_string();
        assert_eq!(t(2347), "23.5 °C");
        assert_eq!(t(2344), "23.4 °C");
        assert_eq!(t(2345), "23.5 °C");
        assert_eq!(t(-5), "-0.1 °C");
        assert_eq!(t(-4), "0.0 °C");
        assert_eq!(Quantity::Pressure.show(101_325).to_string(), "1013 hPa");
        assert_eq!(Quantity::Current.show(45_050).to_string(), "451 mA");
        assert_eq!(Quantity::Humidity.show(4_449).to_string(), "44 %");
    }

    #[test]
    fn values_that_look_the_same_are_equal() {
        let t = |v| Quantity::Temperature.show(v);
        assert_eq!(t(2347), t(2352));
        assert_ne!(t(2347), t(2355));
    }

    #[test]
    fn readings_are_indexed_by_quantity() {
        let mut readings = Readings::new(Minute(3), [1, 2, 3, 4]);
        readings[Quantity::Current] = 40;
        assert_eq!(readings[Quantity::Pressure], 3);
        assert_eq!(readings[Quantity::Current], 40);
        assert!((0..).zip(Quantity::ALL).all(|(i, q)| q.index() == i));
    }
}
