//! The alarm limits, readable and writable over BLE: four bytes, the low limit
//! and then the high one, each a sint16 in hundredths of a degree like the
//! Temperature characteristic. A write is checked as Chapter 21 checks settings
//! loaded from flash, and refused with an ATT error instead of repaired.

use core::fmt;

use ch21_storage_logic::{Field, Settings};
use trouble_host::prelude::AttErrorCode;

// ANCHOR: limits
/// The characteristic's length in bytes.
pub const LEN: usize = 4;

/// The limits of `settings` as the characteristic holds them.
#[must_use]
pub fn encode(settings: &Settings) -> [u8; LEN] {
    let [l0, l1] = settings.alarm_low.to_le_bytes();
    let [h0, h1] = settings.alarm_high.to_le_bytes();
    [l0, l1, h0, h1]
}

/// Why a write was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not four bytes.
    Length,
    /// A limit outside what the sensors measure, or the low one not below
    /// the high one.
    NotAllowed,
}

/// The ATT error a client receives for each.
impl From<Refused> for AttErrorCode {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Length => Self::INVALID_ATTRIBUTE_VALUE_LENGTH,
            Refused::NotAllowed => Self::VALUE_NOT_ALLOWED,
        }
    }
}

/// `settings` with the limits a client wrote, if they are valid.
pub fn apply(settings: &Settings, written: &[u8]) -> Result<Settings, Refused> {
    let [l0, l1, h0, h1] =
        <[u8; LEN]>::try_from(written).map_err(|_| Refused::Length)?;
    let wanted = Settings {
        alarm_low: i16::from_le_bytes([l0, l1]),
        alarm_high: i16::from_le_bytes([h0, h1]),
        ..settings.clone()
    };
    let (checked, repairs) = wanted.checked();
    if repairs
        .iter()
        .any(|field| matches!(field, Field::AlarmLow | Field::AlarmHigh))
    {
        Err(Refused::NotAllowed)
    } else {
        Ok(checked)
    }
}
// ANCHOR_END: limits

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Length => "not four bytes",
            Self::NotAllowed => "a limit out of range or out of order",
        })
    }
}

impl core::error::Error for Refused {}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(low: i16, high: i16) -> [u8; LEN] {
        encode(&Settings {
            alarm_low: low,
            alarm_high: high,
            ..Settings::default()
        })
    }

    #[test]
    fn valid_limits_change_only_the_limits() {
        let before = Settings {
            brightness: 40,
            ..Settings::default()
        };
        let after = apply(&before, &bytes(1500, 2800)).unwrap();
        assert_eq!((after.alarm_low, after.alarm_high), (1500, 2800));
        assert_eq!(after.brightness, 40);
        assert_eq!(encode(&after), bytes(1500, 2800));
    }

    #[test]
    fn invalid_limits_are_refused_with_the_right_error() {
        let settings = Settings::default();
        let refused =
            |written: &[u8]| apply(&settings, written).map_err(AttErrorCode::from);
        assert_eq!(
            refused(&[0xdc, 0x05]),
            Err(AttErrorCode::INVALID_ATTRIBUTE_VALUE_LENGTH)
        );
        // Low above high, and a high limit of 90 degrees.
        assert_eq!(
            refused(&bytes(2800, 1500)),
            Err(AttErrorCode::VALUE_NOT_ALLOWED)
        );
        assert_eq!(
            refused(&bytes(1500, 9000)),
            Err(AttErrorCode::VALUE_NOT_ALLOWED)
        );
    }
}
