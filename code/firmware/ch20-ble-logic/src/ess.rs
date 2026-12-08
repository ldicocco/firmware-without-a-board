//! Readings as the Environmental Sensing service carries them. The Bluetooth
//! SIG's GATT Specification Supplement fixes each characteristic's format, so
//! any client that knows the numbers shows the right value with the right unit.

// ANCHOR: values
/// What the sensors measured; `None` when a sensor did not answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// Hundredths of a degree Celsius.
    pub centi_celsius: Option<i32>,
    /// Hundredths of a percent of relative humidity.
    pub centi_percent: Option<u32>,
}

/// The values of the Temperature (0x2A6E) and Humidity (0x2A6F)
/// characteristics, as they go over the air, least significant byte first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Values {
    /// sint16, in 0.01 degrees Celsius.
    pub temperature: i16,
    /// uint16, in 0.01 percent.
    pub humidity: u16,
}

/// Temperature's "value is not known".
pub const TEMPERATURE_UNKNOWN: i16 = i16::MIN;
/// Humidity's "value is not known".
pub const HUMIDITY_UNKNOWN: u16 = u16::MAX;

impl Values {
    /// Before the first reading: both values unknown.
    pub const UNKNOWN: Self = Self {
        temperature: TEMPERATURE_UNKNOWN,
        humidity: HUMIDITY_UNKNOWN,
    };
}

impl From<Reading> for Values {
    fn from(reading: Reading) -> Self {
        Self {
            temperature: reading
                .centi_celsius
                .map_or(TEMPERATURE_UNKNOWN, temperature),
            humidity: reading.centi_percent.map_or(HUMIDITY_UNKNOWN, humidity),
        }
    }
}

/// Temperature's range is -273.15 to 327.67 degrees; a reading outside it
/// is sent as the nearest end.
fn temperature(centi_celsius: i32) -> i16 {
    i16::try_from(centi_celsius.clamp(-27_315, i32::from(i16::MAX))).unwrap_or(i16::MAX)
}

/// Humidity's range is 0 to 100 percent.
fn humidity(centi_percent: u32) -> u16 {
    u16::try_from(centi_percent.min(10_000)).unwrap_or(10_000)
}
// ANCHOR_END: values

// ANCHOR: changes
/// The values that differ from the last ones sent: a client is notified of a
/// change, not of every reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub temperature: Option<i16>,
    pub humidity: Option<u16>,
}

impl Values {
    /// What changed since `before`; everything, when nothing was sent yet.
    #[must_use]
    pub fn changes_since(self, before: Option<Self>) -> Changes {
        Changes {
            temperature: changed(self.temperature, before.map(|b| b.temperature)),
            humidity: changed(self.humidity, before.map(|b| b.humidity)),
        }
    }
}

/// `now`, if it differs from `then`.
fn changed<T: PartialEq + Copy>(now: T, then: Option<T>) -> Option<T> {
    (then != Some(now)).then_some(now)
}
// ANCHOR_END: changes

#[cfg(test)]
mod tests {
    use super::*;

    // ANCHOR: test_values
    #[test]
    fn readings_become_the_sigs_formats() {
        let reading = Reading {
            centi_celsius: Some(2150),
            centi_percent: Some(4520),
        };
        let values = Values::from(reading);
        assert_eq!(values.temperature.to_le_bytes(), [0x66, 0x08]);
        assert_eq!(values.humidity.to_le_bytes(), [0xa8, 0x11]);
    }

    #[test]
    fn a_missing_or_impossible_reading_is_marked_or_clamped() {
        let missing = Values::from(Reading::default());
        assert_eq!(missing, Values::UNKNOWN);
        assert_eq!(missing.temperature.to_le_bytes(), [0x00, 0x80]);
        let wild = Values::from(Reading {
            centi_celsius: Some(-40_000),
            centi_percent: Some(10_350),
        });
        assert_eq!((wild.temperature, wild.humidity), (-27_315, 10_000));
    }
    // ANCHOR_END: test_values

    #[test]
    fn only_what_changed_is_sent_again() {
        let first = Values {
            temperature: 2150,
            humidity: 4520,
        };
        assert_eq!(
            first.changes_since(None),
            Changes {
                temperature: Some(2150),
                humidity: Some(4520)
            }
        );
        let warmer = Values {
            temperature: 2155,
            ..first
        };
        assert_eq!(
            warmer.changes_since(Some(first)),
            Changes {
                temperature: Some(2155),
                humidity: None
            }
        );
        assert_eq!(first.changes_since(Some(first)), Changes::default());
    }

    proptest::proptest! {
        #[test]
        fn any_reading_encodes_within_range(
            centi_celsius in proptest::num::i32::ANY,
            centi_percent in proptest::num::u32::ANY,
        ) {
            let values = Values::from(Reading {
                centi_celsius: Some(centi_celsius),
                centi_percent: Some(centi_percent),
            });
            proptest::prop_assert!(values.temperature >= -27_315);
            proptest::prop_assert!(values.humidity <= 10_000);
        }
    }
}
