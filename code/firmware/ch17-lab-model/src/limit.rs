//! A limit typed on the panel's keypad: "28", "28.5" or "28.25" degrees.

use core::fmt;
use core::ops::RangeInclusive;

// ANCHOR: parse
/// Why a typed limit was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LimitError {
    Empty,
    /// Not digits with at most one point and two decimals.
    NotANumber,
    /// A number, but outside the range the panel allows, in hundredths.
    OutOfRange(RangeInclusive<i32>),
}

/// Parses a temperature typed on the keypad into hundredths of a degree, and
/// checks it against `range`, also in hundredths.
pub fn parse_limit(text: &str, range: RangeInclusive<i32>) -> Result<i32, LimitError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(LimitError::Empty);
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 3 || fraction.len() > 2 {
        return Err(LimitError::NotANumber);
    }
    if !digits(whole) || !digits(fraction) {
        return Err(LimitError::NotANumber);
    }
    let number = |s: &str| s.parse::<i32>().map_err(|_| LimitError::NotANumber);
    let hundredths = match fraction.len() {
        0 => 0,
        1 => number(fraction)? * 10,
        _ => number(fraction)?,
    };
    let value = number(whole)? * 100 + hundredths;
    if range.contains(&value) {
        Ok(value)
    } else {
        Err(LimitError::OutOfRange(range))
    }
}
// ANCHOR_END: parse

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("type a temperature"),
            Self::NotANumber => f.write_str("not a temperature"),
            Self::OutOfRange(range) => write!(
                f,
                "between {} and {} °C",
                range.start() / 100,
                range.end() / 100
            ),
        }
    }
}

impl core::error::Error for LimitError {}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::format;
    use std::string::ToString;

    use proptest::prelude::*;

    use super::*;

    const RANGE: RangeInclusive<i32> = 1500..=4500;

    #[test]
    fn reads_whole_degrees_and_two_decimals() {
        assert_eq!(parse_limit("28", RANGE), Ok(2800));
        assert_eq!(parse_limit("28.5", RANGE), Ok(2850));
        assert_eq!(parse_limit(" 28.25 ", RANGE), Ok(2825));
        assert_eq!(parse_limit("28.", RANGE), Ok(2800));
    }

    #[test]
    fn refuses_what_is_not_a_limit() {
        assert_eq!(parse_limit("", RANGE), Err(LimitError::Empty));
        for text in [".5", "2.8.5", "28.125", "-3", "+28", "1e2", "28,5", "0028"] {
            assert_eq!(
                parse_limit(text, RANGE),
                Err(LimitError::NotANumber),
                "{text}"
            );
        }
        let too_hot = parse_limit("60", RANGE).unwrap_err();
        assert_eq!(too_hot.to_string(), "between 15 and 45 °C");
    }

    proptest! {
        #[test]
        fn what_the_panel_shows_reads_back(centi in 1500_i32..=4500) {
            let text = format!("{}.{:02}", centi / 100, centi % 100);
            prop_assert_eq!(parse_limit(&text, RANGE), Ok(centi));
        }

        #[test]
        fn never_panics(text in "\\PC{0,8}") {
            let _ = parse_limit(&text, RANGE);
        }
    }
}
