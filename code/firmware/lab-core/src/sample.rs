//! One reading of the sensor board: what each sensor that answered measured,
//! in the whole hundredths the rest of the book keeps values in.

use core::fmt;

use ch06_sensor_pipeline_logic::Temperature;
use ch17_lab_model::{Minute, Quantity, Readings, SENSOR, ThermalFrame};
use ch24_board_models_logic::amg8833::Frame;

// ANCHOR: sample
/// One reading of every sensor that answered; `None` for one that is missing
/// or failed this time. Values are in hundredths of their unit: degrees,
/// percent, hectopascals, milliamps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub temperature: Option<i32>,
    pub humidity: Option<i32>,
    pub pressure: Option<i32>,
    pub current: Option<i32>,
    /// The light sensor's clear channel, in counts.
    pub light: Option<u16>,
    /// The thermal camera's hottest pixel.
    pub surface: Option<Temperature>,
}

impl Sample {
    /// Chapter 17's readings, for the alarms, the chart and the network: a
    /// missing value is zero there, and its alarm has no limit.
    pub fn readings(&self, minute: Minute) -> Readings {
        let mut readings = Readings::new(minute, [0; 4]);
        for (quantity, value) in self.values() {
            if let Some(value) = value {
                readings[quantity] = value;
            }
        }
        readings
    }

    /// Whether any sensor answered.
    pub fn is_empty(&self) -> bool {
        self.values().iter().all(|(_, value)| value.is_none())
            && self.light.is_none()
            && self.surface.is_none()
    }

    fn values(&self) -> [(Quantity, Option<i32>); 4] {
        [
            (Quantity::Temperature, self.temperature),
            (Quantity::Humidity, self.humidity),
            (Quantity::Pressure, self.pressure),
            (Quantity::Current, self.current),
        ]
    }

    /// The sample as the console shows it, after the lab's clock.
    pub fn line(&self, minute: Minute) -> SampleLine<'_> {
        SampleLine {
            minute,
            sample: self,
        }
    }
}

/// A sample on one line: `08:00 21.5 °C 45 % 1013 hPa 120 mA, light 4000,
/// surface 21.50 °C`, without what is missing.
pub struct SampleLine<'a> {
    minute: Minute,
    sample: &'a Sample,
}

impl fmt::Display for SampleLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.minute)?;
        for (quantity, value) in self.sample.values() {
            if let Some(value) = value {
                write!(f, " {}", quantity.show(value))?;
            }
        }
        if let Some(light) = self.sample.light {
            write!(f, ", light {light}")?;
        }
        if let Some(surface) = self.sample.surface {
            write!(f, ", surface {surface}")?;
        }
        Ok(())
    }
}
// ANCHOR_END: sample

// ANCHOR: centi
/// A measurement in hundredths, rounded: 21.456 becomes 2146. A value beyond
/// `i32` saturates, which no sensor of the lab reaches.
pub fn centi(value: f64) -> i32 {
    // Rounded first, so the conversion drops only a zero fraction.
    #[allow(clippy::cast_possible_truncation)]
    let whole = libm::round(value * 100.0) as i32;
    whole
}
// ANCHOR_END: centi

/// The thermal camera's frame as the dashboard's thermal tab takes it, row by
/// row; a pixel beyond `i16` (±327 °C) saturates.
pub fn thermal(frame: &Frame) -> ThermalFrame {
    let mut image = ThermalFrame::default();
    for (row, pixels) in image.0.iter_mut().zip(frame.0.as_chunks::<SENSOR>().0) {
        for (pixel, temperature) in row.iter_mut().zip(pixels) {
            let centi = temperature.centi();
            *pixel = i16::try_from(centi).unwrap_or(if centi < 0 {
                i16::MIN
            } else {
                i16::MAX
            });
        }
    }
    image
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;

    use super::*;

    #[test]
    fn a_sample_prints_what_was_measured() {
        let sample = Sample {
            temperature: Some(2153),
            humidity: Some(4520),
            pressure: Some(101_325),
            current: Some(12_040),
            light: Some(4000),
            surface: Some(Temperature::from_centi(2150)),
        };
        assert_eq!(
            sample.line(Minute(0)).to_string(),
            "08:00 21.5 °C 45 % 1013 hPa 120 mA, light 4000, surface 21.50 °C"
        );
        let readings = sample.readings(Minute(3));
        assert_eq!(readings[Quantity::Current], 12_040);
        assert_eq!(readings.minute, Minute(3));
    }

    #[test]
    fn a_missing_sensor_is_left_out_and_reads_zero() {
        let sample = Sample {
            pressure: Some(101_325),
            ..Sample::default()
        };
        assert_eq!(sample.line(Minute(1)).to_string(), "08:01 1013 hPa");
        assert_eq!(sample.readings(Minute(1))[Quantity::Temperature], 0);
        assert!(!sample.is_empty());
        assert!(Sample::default().is_empty());
    }

    #[test]
    fn centi_rounds_to_the_nearest_hundredth() {
        assert_eq!(centi(21.456), 2146);
        assert_eq!(centi(-0.004), 0);
        assert_eq!(centi(0.125), 13);
    }

    #[test]
    fn a_thermal_frame_keeps_its_rows() {
        let mut pixels = [Temperature::from_centi(2000); 64];
        pixels[9] = Temperature::from_centi(4500);
        pixels[63] = Temperature::from_centi(40_000);
        let image = thermal(&Frame(pixels));
        assert_eq!(image.0[1][1], 4500);
        assert_eq!(image.0[7][7], i16::MAX);
        assert_eq!(image.0[0][0], 2000);
    }
}
