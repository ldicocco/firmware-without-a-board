//! Lines of the readings file on the SD card: comma-separated values, which a
//! spreadsheet on a laptop opens as they are.

use core::fmt::Write;

use heapless::String;

use crate::Centi;

/// The file's first line.
pub const HEADER: &str = "uptime_ms,celsius,humidity\n";

// ANCHOR: csv
/// One reading as a line: uptime in milliseconds, then the temperature and
/// the relative humidity with two decimals.
#[must_use]
pub fn line(uptime_ms: u32, centi_celsius: i16, centi_humidity: u16) -> String<40> {
    let mut line = String::new();
    // 10 + 7 + 7 digits and signs, two commas and a newline fit in 40 bytes.
    let _ = writeln!(
        line,
        "{uptime_ms},{},{}",
        Centi::from(centi_celsius),
        Centi::from(centi_humidity)
    );
    line
}
// ANCHOR_END: csv

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_becomes_a_line() {
        assert_eq!(line(1000, 2150, 4520).as_str(), "1000,21.50,45.20\n");
    }

    #[test]
    fn below_zero_keeps_its_sign() {
        assert_eq!(line(5, -5, 0).as_str(), "5,-0.05,0.00\n");
    }

    #[test]
    fn the_widest_line_fits() {
        assert_eq!(
            line(u32::MAX, i16::MIN, u16::MAX).as_str(),
            "4294967295,-327.68,655.35\n"
        );
    }
}
