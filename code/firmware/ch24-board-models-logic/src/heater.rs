//! The heater rig: a temperature probe whose output is a pulse train, a
//! heater switched on and off around a setpoint, and a serial terminal that
//! asks the rig how it is doing.
//!
//! The probe is a TMP05 (Analog Devices), which has no bus at all: it drives
//! one line high for a time TH and low for a time TL, over and over, and the
//! temperature is in their ratio. On the host, `code/host/lab-heater` plays
//! the probe, the heater block it sits in, and the bench computer at the other
//! end of the serial line.

use core::fmt;

use ch06_sensor_pipeline_logic::{InvalidLimits, Temperature, Threshold, Transition};

// ANCHOR: tmp05
/// The TMP05's transfer function, from its datasheet: the temperature in °C
/// is `OFFSET - SLOPE * TH / TL`.
pub const TMP05_OFFSET: i64 = 421;
pub const TMP05_SLOPE: i64 = 751;

/// The range the TMP05 measures, in hundredths of a degree: −40 to 150 °C.
const RANGE: core::ops::RangeInclusive<i64> = -4000..=15_000;

/// A pulse that is no TMP05 reading: a line stuck high or low gives no pulse
/// at all, and noise gives one outside the part's range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfRange {
    pub high_micros: u64,
    pub low_micros: u64,
}

impl fmt::Display for OutOfRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a pulse no TMP05 sends: {} us high, {} us low",
            self.high_micros, self.low_micros
        )
    }
}

impl core::error::Error for OutOfRange {}

/// The temperature one period of the TMP05's output stands for: high for
/// `high_micros`, then low for `low_micros`.
pub fn tmp05(high_micros: u64, low_micros: u64) -> Result<Temperature, OutOfRange> {
    let error = OutOfRange {
        high_micros,
        low_micros,
    };
    let (Ok(high), Ok(low)) = (i64::try_from(high_micros), i64::try_from(low_micros))
    else {
        return Err(error);
    };
    if low == 0 {
        return Err(error);
    }
    // In hundredths, rounded to the nearest: 100 * (421 - 751 * TH / TL).
    let scaled = TMP05_SLOPE * 100 * high;
    let centi = TMP05_OFFSET * 100 - (scaled + low / 2) / low;
    if !RANGE.contains(&centi) {
        return Err(error);
    }
    i32::try_from(centi)
        .map(Temperature::from_centi)
        .map_err(|_| error)
}
// ANCHOR_END: tmp05

// ANCHOR: thermostat
/// An on-off thermostat: Chapter 6's alarm with hysteresis, turned around. The
/// alarm's "too hot" is the heater's "off", and the gap between the limits
/// keeps the heater from switching on every reading near the setpoint.
#[derive(Clone, Debug)]
pub struct Thermostat {
    too_hot: Threshold,
}

impl Thermostat {
    /// Heats until the temperature rises above `off_above`, and starts again
    /// once it falls below `on_below`.
    pub fn new(
        on_below: Temperature,
        off_above: Temperature,
    ) -> Result<Self, InvalidLimits> {
        Threshold::new(off_above, on_below).map(|too_hot| Self { too_hot })
    }

    /// Whether the heater should be on now.
    pub fn heating(&self) -> bool {
        !self.too_hot.is_raised()
    }

    /// Feeds a reading; the heater's new state if it changes.
    pub fn update(&mut self, temperature: Temperature) -> Option<bool> {
        self.too_hot
            .update(temperature)
            .map(|transition| transition == Transition::Cleared)
    }
}
// ANCHOR_END: thermostat

// ANCHOR: terminal
/// The longest command line the terminal takes, without its line ending.
pub const LINE: usize = 32;

/// What a bench computer can ask the rig over its serial line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// The latest reading and the heater's state.
    Status,
}

/// A line that is no command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineError {
    Unknown,
    TooLong,
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "unknown command",
            Self::TooLong => "line too long",
        })
    }
}

impl core::error::Error for LineError {}

/// The terminal's side of the serial line: gathers bytes into lines, one
/// command a line, and ends each line at `\n` (a `\r` before it is ignored).
#[derive(Clone, Debug, Default)]
pub struct Terminal {
    line: heapless::String<LINE>,
    overflowed: bool,
}

impl Terminal {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one byte; at the end of a line, the command it held. An empty
    /// line is no command and gets no answer.
    pub fn push(&mut self, byte: u8) -> Option<Result<Command, LineError>> {
        match byte {
            b'\r' => None,
            b'\n' => {
                let command = match (self.overflowed, self.line.trim()) {
                    (true, _) => Some(Err(LineError::TooLong)),
                    (false, "") => None,
                    (false, "status") => Some(Ok(Command::Status)),
                    (false, _) => Some(Err(LineError::Unknown)),
                };
                self.line.clear();
                self.overflowed = false;
                command
            }
            _ => {
                // Bytes past the limit are dropped; the line is refused whole.
                self.overflowed |= self.line.push(char::from(byte)).is_err();
                None
            }
        }
    }
}

/// The rig's state, as the terminal reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub temperature: Temperature,
    pub heating: bool,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let heater = if self.heating { "on" } else { "off" };
        write!(f, "{}, heater {heater}", self.temperature)
    }
}
// ANCHOR_END: terminal

#[cfg(test)]
mod tests {
    use super::*;

    /// Every command the terminal finds in `bytes`, in order.
    fn commands(bytes: &[u8]) -> heapless::Vec<Result<Command, LineError>, 8> {
        let mut terminal = Terminal::new();
        bytes
            .iter()
            .filter_map(|&byte| terminal.push(byte))
            .collect()
    }

    #[test]
    fn the_terminal_takes_one_command_a_line() {
        assert_eq!(
            commands(b"status\n\r\nstatus\r\ntemp?\n  status \n"),
            [
                Ok(Command::Status),
                Ok(Command::Status),
                Err(LineError::Unknown),
                Ok(Command::Status),
            ]
        );
        // No line ending yet, no command.
        assert!(commands(b"status").is_empty());
    }

    #[test]
    fn a_line_too_long_is_refused_whole_and_the_next_one_counts() {
        let mut bytes = [b'x'; LINE + 8].to_vec();
        bytes.extend_from_slice(b"\nstatus\n");
        assert_eq!(
            commands(&bytes),
            [Err(LineError::TooLong), Ok(Command::Status)]
        );
    }

    #[test]
    fn the_status_reads_like_the_console() {
        let status = Status {
            temperature: Temperature::from_centi(4560),
            heating: false,
        };
        assert_eq!(status.to_string(), "45.60 °C, heater off");
    }

    #[test]
    fn the_datasheets_nominal_pulse_is_25_degrees() {
        // TH = 40 ms, TL = 76 ms: 421 - 751 * 40 / 76 = 25.74 °C.
        assert_eq!(tmp05(40_000, 76_000), Ok(Temperature::from_centi(2574)));
        assert_eq!(
            tmp05(0, 76_000).map(|t| t.centi()),
            Err(OutOfRange {
                high_micros: 0,
                low_micros: 76_000
            })
        );
    }

    #[test]
    fn a_pulse_outside_the_parts_range_is_refused() {
        assert!(tmp05(40_000, 0).is_err());
        // 421 - 751 * 50 / 76 = -73.1 °C, and 421 - 751 * 5 / 76 = 371.6 °C.
        assert!(tmp05(50_000, 76_000).is_err());
        assert!(tmp05(5_000, 76_000).is_err());
        assert!(tmp05(28_000, 76_000).is_ok());
        assert!(tmp05(u64::MAX, 76_000).is_err());
    }

    #[test]
    fn the_thermostat_switches_at_its_limits() {
        let t = Temperature::from_centi;
        let mut thermostat = Thermostat::new(t(4450), t(4550)).unwrap();
        assert!(thermostat.heating());
        assert_eq!(thermostat.update(t(3000)), None);
        assert_eq!(thermostat.update(t(4550)), None);
        assert_eq!(thermostat.update(t(4551)), Some(false));
        assert!(!thermostat.heating());
        assert_eq!(thermostat.update(t(4450)), None);
        assert_eq!(thermostat.update(t(4449)), Some(true));
        assert!(Thermostat::new(t(4600), t(4500)).is_err());
    }
}
