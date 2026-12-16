//! One reading as the Lab Monitor reports it, the same struct in every encoding.

use ch17_lab_model::{Quantity, Readings};
use ch18_wifi_logic::UnixTime;
use serde::{Deserialize, Serialize};

// ANCHOR: report
/// A reading as it leaves the device: when it was taken, in seconds since
/// 1970, and each value in its unit (degrees, percent, hectopascals,
/// milliamps). The derives are all serde needs; the encoder is chosen where
/// the report is sent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub time: u32,
    pub temperature: f32,
    pub humidity: f32,
    pub pressure: f32,
    pub current: f32,
}
// ANCHOR_END: report

impl Report {
    /// The report of `readings`, taken at `time`. Unix seconds fit 32 bits
    /// until 2106.
    pub fn new(time: UnixTime, readings: &Readings) -> Self {
        let unit = |quantity| hundredths(readings[quantity]);
        Self {
            time: u32::try_from(time.as_secs()).unwrap_or(u32::MAX),
            temperature: unit(Quantity::Temperature),
            humidity: unit(Quantity::Humidity),
            pressure: unit(Quantity::Pressure),
            current: unit(Quantity::Current),
        }
    }
}

/// A value in hundredths as `f32` in its unit. Every value the lab measures is
/// far below 2^24 hundredths, so the conversion is exact before the division.
#[allow(clippy::cast_precision_loss)]
pub(crate) fn hundredths(value: i32) -> f32 {
    value as f32 / 100.0
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    extern crate std;

    use alloc::string::String;

    use ch17_lab_model::Minute;
    use proptest::prelude::*;

    use super::*;

    /// A report of 1 December 2026, 00:00:05 UTC: the reading of Chapter 18's
    /// example line, not the one `ch19_serialize` prints.
    pub(crate) fn sample() -> Report {
        Report::new(
            UnixTime::from_secs(1_796_083_205),
            &Readings::new(Minute(0), [2239, 4376, 101_247, 11_772]),
        )
    }

    // ANCHOR: three_ways
    #[test]
    fn three_encodings_of_one_report() {
        let report = sample();

        // postcard: binary, into a buffer we own.
        let mut buffer = [0; 64];
        let binary = postcard::to_slice(&report, &mut buffer).unwrap();
        assert_eq!(binary.len(), 21);
        assert_eq!(postcard::from_bytes::<Report>(binary).unwrap(), report);

        // serde-json-core: JSON, into a fixed-capacity string.
        let json: heapless::String<128> = serde_json_core::to_string(&report).unwrap();
        assert_eq!(
            json,
            r#"{"time":1796083205,"temperature":22.39,"humidity":43.76,"pressure":1012.47,"current":117.72}"#
        );
        let (back, used) = serde_json_core::from_str::<Report>(&json).unwrap();
        assert_eq!((back, used), (report, json.len()));

        // serde_json: the same text, in a `String` on the heap.
        let text: String = serde_json::to_string(&report).unwrap();
        assert_eq!(text, json.as_str());
        assert_eq!(serde_json::from_str::<Report>(&text).unwrap(), report);
    }
    // ANCHOR_END: three_ways

    // ANCHOR: malformed
    #[test]
    fn malformed_input_is_an_error_not_a_panic() {
        // Cut short, a field missing, a field of the wrong type.
        let mut buffer = [0; 64];
        let binary = postcard::to_slice(&sample(), &mut buffer).unwrap();
        assert!(postcard::from_bytes::<Report>(&binary[..10]).is_err());
        for text in [
            r#"{"time":1796083205,"temperature":22.39"#,
            r#"{"time":1796083205,"temperature":22.39}"#,
            r#"{"time":"soon","temperature":22.39,"humidity":1,"pressure":1,"current":1}"#,
        ] {
            assert!(serde_json_core::from_str::<Report>(text).is_err(), "{text}");
            assert!(serde_json::from_str::<Report>(text).is_err(), "{text}");
        }
        // Too small a buffer is an error too.
        assert!(postcard::to_slice(&sample(), &mut [0; 8]).is_err());
        assert!(serde_json_core::to_string::<_, 32>(&sample()).is_err());
    }
    // ANCHOR_END: malformed

    proptest! {
        #[test]
        fn every_report_survives_every_encoding(
            time in any::<u32>(),
            values in proptest::array::uniform4(-100_000_i32..200_000),
        ) {
            let report = Report {
                time,
                temperature: hundredths(values[0]),
                humidity: hundredths(values[1]),
                pressure: hundredths(values[2]),
                current: hundredths(values[3]),
            };
            let mut buffer = [0; 32];
            let binary = postcard::to_slice(&report, &mut buffer).unwrap();
            prop_assert_eq!(postcard::from_bytes::<Report>(binary).unwrap(), report);
            let json: heapless::String<160> = serde_json_core::to_string(&report).unwrap();
            prop_assert_eq!(serde_json_core::from_str::<Report>(&json).unwrap().0, report);
            prop_assert_eq!(serde_json::from_str::<Report>(&json).unwrap(), report);
        }

        #[test]
        fn no_input_makes_a_decoder_panic(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            let _ = postcard::from_bytes::<Report>(&bytes);
            let _ = serde_json_core::from_slice::<Report>(&bytes);
            let _ = serde_json::from_slice::<Report>(&bytes);
        }
    }
}
