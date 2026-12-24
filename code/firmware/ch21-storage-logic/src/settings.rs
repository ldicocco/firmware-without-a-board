//! The settings the configuration page edits, as they are kept in flash.
//!
//! postcard does not describe its data: a record holds the values in order and
//! nothing else, so a firmware that adds a field cannot read an older record as
//! the new struct. The record is therefore an enum with one variant per layout,
//! and a new layout is a new variant at the end. Older variants stay, and are
//! converted when they are read.

use core::fmt;

use heapless::Vec;
use serde::{Deserialize, Serialize};

use crate::Centi;

// ANCHOR: settings
/// The Lab Monitor's settings, version 2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Alarm above this temperature, in hundredths of a degree Celsius.
    pub alarm_high: i16,
    /// Alarm below this temperature, in hundredths of a degree Celsius.
    pub alarm_low: i16,
    /// Seconds between two telemetry readings.
    pub report_period_s: u16,
    /// The display's brightness in percent. New in version 2.
    pub brightness: u8,
}

/// The settings as version 1 of the firmware kept them, before `brightness`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsV1 {
    pub alarm_high: i16,
    pub alarm_low: i16,
    pub report_period_s: u16,
}

/// What flash holds: one variant per layout, never reordered or removed.
#[derive(Serialize, Deserialize)]
enum Record {
    V1(SettingsV1),
    V2(Settings),
}
// ANCHOR_END: settings

impl Default for Settings {
    fn default() -> Self {
        Self {
            alarm_high: 3000,
            alarm_low: 1000,
            report_period_s: 10,
            brightness: 80,
        }
    }
}

// ANCHOR: migrate
impl From<SettingsV1> for Settings {
    /// Version 1's values, and the default for what it did not have.
    fn from(old: SettingsV1) -> Self {
        Self {
            alarm_high: old.alarm_high,
            alarm_low: old.alarm_low,
            report_period_s: old.report_period_s,
            ..Self::default()
        }
    }
}
// ANCHOR_END: migrate

/// The longest record, in bytes: postcard writes the variant's index (one
/// byte), three varints of up to three bytes each, and the brightness's byte.
pub const RECORD_LEN: usize = 11;

/// A setting that [`Settings::checked`] replaced with its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    AlarmHigh,
    AlarmLow,
    ReportPeriod,
    Brightness,
}

impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AlarmHigh => "alarm_high",
            Self::AlarmLow => "alarm_low",
            Self::ReportPeriod => "report_period_s",
            Self::Brightness => "brightness",
        })
    }
}

/// The fields that were reset, at most one of each.
pub type Repairs = Vec<Field, 4>;

// ANCHOR: checked
impl Settings {
    /// The temperatures a sensor of the Lab Monitor can measure, in hundredths
    /// of a degree: an alarm outside them could never sound. The high alarm
    /// leaves one degree below it for the low one.
    pub const ALARM_HIGH: core::ops::RangeInclusive<i16> = -3900..=8500;
    pub const ALARM_LOW: core::ops::RangeInclusive<i16> = -4000..=8400;

    /// These settings with every value that is out of range, or that
    /// contradicts another, replaced by its default, and the fields replaced.
    #[must_use]
    pub fn checked(mut self) -> (Self, Repairs) {
        let defaults = Self::default();
        let mut repairs = Repairs::new();
        let mut repair = |field| {
            // Four fields, four places: a push cannot fail.
            let _ = repairs.push(field);
        };
        if !Self::ALARM_HIGH.contains(&self.alarm_high) {
            self.alarm_high = defaults.alarm_high;
            repair(Field::AlarmHigh);
        }
        if !Self::ALARM_LOW.contains(&self.alarm_low)
            || self.alarm_low >= self.alarm_high
        {
            self.alarm_low = defaults.alarm_low.min(self.alarm_high - 100);
            repair(Field::AlarmLow);
        }
        if !(1..=3600).contains(&self.report_period_s) {
            self.report_period_s = defaults.report_period_s;
            repair(Field::ReportPeriod);
        }
        if !(5..=100).contains(&self.brightness) {
            self.brightness = defaults.brightness;
            repair(Field::Brightness);
        }
        (self, repairs)
    }
    // ANCHOR_END: checked

    // ANCHOR: encode
    /// The record for these settings, in the newest layout, written into `buf`.
    pub fn encode<'b>(
        &self,
        buf: &'b mut [u8; RECORD_LEN],
    ) -> postcard::Result<&'b [u8]> {
        let record = Record::V2(self.clone());
        postcard::to_slice(&record, buf).map(|bytes| &*bytes)
    }

    /// The record `bytes` holds, in any layout this firmware knows.
    pub fn decode(bytes: &[u8]) -> postcard::Result<(Self, u8)> {
        Ok(match postcard::from_bytes(bytes)? {
            Record::V1(old) => (old.into(), 1),
            Record::V2(settings) => (settings, 2),
        })
    }
    // ANCHOR_END: encode

    /// The settings in version 1's layout, as the previous firmware wrote them
    /// (for tests of the migration).
    pub fn encode_v1<'b>(
        old: &SettingsV1,
        buf: &'b mut [u8; RECORD_LEN],
    ) -> postcard::Result<&'b [u8]> {
        postcard::to_slice(&Record::V1(old.clone()), buf).map(|bytes| &*bytes)
    }
}

impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "alarm {} to {} C, report every {} s, brightness {} %",
            Centi::from(self.alarm_low),
            Centi::from(self.alarm_high),
            self.report_period_s,
            self.brightness
        )
    }
}

// ANCHOR: loaded
/// What was in flash when the settings were loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// No record: a new device, or an erased partition.
    Nothing,
    /// A record in this layout version.
    Version(u8),
    /// A record no layout of this firmware can read.
    Unreadable,
}

/// The settings to use, and how they came about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub settings: Settings,
    pub found: Found,
    /// Fields of the record that were out of range and are defaults now.
    pub repaired: Repairs,
}

impl Loaded {
    /// The settings a stored record gives, or the defaults if there is none or
    /// it cannot be read. Never fails: a device must start with something.
    #[must_use]
    pub fn from_record(record: Option<&[u8]>) -> Self {
        let (settings, found) = match record.map(Settings::decode) {
            None => (Settings::default(), Found::Nothing),
            Some(Ok((settings, version))) => (settings, Found::Version(version)),
            Some(Err(_)) => (Settings::default(), Found::Unreadable),
        };
        let (settings, repaired) = settings.checked();
        Self {
            settings,
            found,
            repaired,
        }
    }
}
// ANCHOR_END: loaded

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_round_trips() {
        let settings = Settings {
            alarm_high: -100,
            alarm_low: -3999,
            report_period_s: 3600,
            brightness: 5,
        };
        let mut buf = [0; RECORD_LEN];
        let bytes = settings.encode(&mut buf).unwrap();
        assert_eq!(Settings::decode(bytes).unwrap(), (settings, 2));
    }

    #[test]
    fn the_longest_record_fits() {
        let settings = Settings {
            alarm_high: i16::MIN,
            alarm_low: i16::MIN,
            report_period_s: u16::MAX,
            brightness: u8::MAX,
        };
        let mut buf = [0; RECORD_LEN];
        assert_eq!(settings.encode(&mut buf).unwrap().len(), RECORD_LEN);
    }

    /// The bytes in flash are a format: a new postcard must write and read them
    /// unchanged. The variant's index, then the alarms zigzagged into varints
    /// (3000 is 6000, `f0 2e`; 1000 is 2000, `d0 0f`), the period as a varint,
    /// and the brightness as a byte.
    #[test]
    fn the_stored_bytes_stay_the_same() {
        let mut buf = [0; RECORD_LEN];
        let v2 = [0x01, 0xf0, 0x2e, 0xd0, 0x0f, 0x0a, 0x50];
        assert_eq!(Settings::default().encode(&mut buf).unwrap(), v2);
        assert_eq!(Settings::decode(&v2).unwrap(), (Settings::default(), 2));

        let old = SettingsV1 {
            alarm_high: 3000,
            alarm_low: 1000,
            report_period_s: 10,
        };
        let v1 = [0x00, 0xf0, 0x2e, 0xd0, 0x0f, 0x0a];
        assert_eq!(Settings::encode_v1(&old, &mut buf).unwrap(), v1);
        assert_eq!(Settings::decode(&v1).unwrap(), (old.into(), 1));
    }

    // ANCHOR: test_migrate
    #[test]
    fn a_version_1_record_keeps_its_values_and_gains_the_default_brightness() {
        let old = SettingsV1 {
            alarm_high: 2800,
            alarm_low: 1500,
            report_period_s: 30,
        };
        let mut buf = [0; RECORD_LEN];
        let bytes = Settings::encode_v1(&old, &mut buf).unwrap();
        let loaded = Loaded::from_record(Some(bytes));
        assert_eq!(loaded.found, Found::Version(1));
        assert_eq!(loaded.settings.alarm_high, 2800);
        assert_eq!(loaded.settings.report_period_s, 30);
        assert_eq!(loaded.settings.brightness, Settings::default().brightness);
        assert!(loaded.repaired.is_empty());
    }
    // ANCHOR_END: test_migrate

    #[test]
    fn nothing_stored_gives_the_defaults() {
        let loaded = Loaded::from_record(None);
        assert_eq!(loaded.found, Found::Nothing);
        assert_eq!(loaded.settings, Settings::default());
    }

    #[test]
    fn an_unknown_layout_gives_the_defaults() {
        // Variant 7: a layout from a newer firmware than this one.
        let loaded = Loaded::from_record(Some(&[7, 1, 2, 3]));
        assert_eq!(loaded.found, Found::Unreadable);
        assert_eq!(loaded.settings, Settings::default());
    }

    #[test]
    fn values_out_of_range_are_replaced_and_named() {
        let settings = Settings {
            alarm_high: 9000,
            alarm_low: 1200,
            report_period_s: 0,
            brightness: 80,
        };
        let (checked, repairs) = settings.checked();
        assert_eq!(checked.alarm_high, Settings::default().alarm_high);
        assert_eq!(checked.alarm_low, 1200);
        assert_eq!(checked.report_period_s, Settings::default().report_period_s);
        assert_eq!(repairs.as_slice(), [Field::AlarmHigh, Field::ReportPeriod]);
    }

    #[test]
    fn a_low_alarm_above_the_high_one_is_moved_below_it() {
        let settings = Settings {
            alarm_high: 500,
            alarm_low: 600,
            ..Settings::default()
        };
        let (checked, repairs) = settings.checked();
        assert!(checked.alarm_low < checked.alarm_high);
        assert_eq!(repairs.as_slice(), [Field::AlarmLow]);
    }

    proptest::proptest! {
        #[test]
        fn checked_settings_are_always_in_range(
            alarm_high: i16, alarm_low: i16, report_period_s: u16, brightness: u8,
        ) {
            let (s, _) = Settings { alarm_high, alarm_low, report_period_s, brightness }
                .checked();
            proptest::prop_assert!(Settings::ALARM_HIGH.contains(&s.alarm_high));
            proptest::prop_assert!(Settings::ALARM_LOW.contains(&s.alarm_low));
            proptest::prop_assert!(s.alarm_low < s.alarm_high);
            proptest::prop_assert!((1..=3600).contains(&s.report_period_s));
            proptest::prop_assert!((5..=100).contains(&s.brightness));
        }

        #[test]
        fn any_bytes_load_without_a_panic(bytes: std::vec::Vec<u8>) {
            let loaded = Loaded::from_record(Some(&bytes));
            proptest::prop_assert!(loaded.settings.clone().checked().1.is_empty());
        }
    }
}
