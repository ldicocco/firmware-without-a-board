//! SNTP (RFC 4330): one 48-byte request, one 48-byte answer, and the time in it.

use core::fmt;

/// The port an SNTP server listens on.
pub const PORT: u16 = 123;

/// The length of a request and of an answer without extensions.
pub const PACKET_LEN: usize = 48;

/// Seconds from NTP's epoch (1 January 1900) to Unix's (1 January 1970).
const NTP_TO_UNIX: u64 = 2_208_988_800;

// ANCHOR: request
/// A client's request: leap indicator 0, version 4, mode 3 (client), and
/// nothing else. A server copies nothing from it that we need.
pub const fn request() -> [u8; PACKET_LEN] {
    let mut packet = [0; PACKET_LEN];
    packet[0] = (4 << 3) | 3;
    packet
}
// ANCHOR_END: request

/// A moment in Unix time, to the microsecond.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnixTime {
    micros: u64,
}

impl UnixTime {
    pub const fn from_micros(micros: u64) -> Self {
        Self { micros }
    }

    pub const fn from_secs(secs: u64) -> Self {
        Self {
            micros: secs * 1_000_000,
        }
    }

    pub const fn as_micros(self) -> u64 {
        self.micros
    }

    pub const fn as_secs(self) -> u64 {
        self.micros / 1_000_000
    }
}

// ANCHOR: display
/// UTC as ISO 8601, to the second: `2026-12-01T00:00:05Z`.
impl fmt::Display for UnixTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secs = self.as_secs();
        let (year, month, day) = civil_from_days(secs / 86_400);
        let of_day = secs % 86_400;
        write!(
            f,
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            of_day / 3600,
            of_day / 60 % 60,
            of_day % 60
        )
    }
}

/// The date `days` after 1 January 1970, in the proleptic Gregorian calendar
/// (Howard Hinnant's `civil_from_days`, for days on or after the epoch).
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    // Count from 1 March 0000, so that the leap day ends a year.
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}
// ANCHOR_END: display

// ANCHOR: error
/// Why an answer carries no time we can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SntpError {
    /// Fewer than 48 bytes.
    Short(usize),
    /// Not mode 4, a server's answer.
    NotAServer(u8),
    /// Stratum 0: a "kiss-o'-death", the server asking us to go away. Its
    /// four-letter code says why (`RATE`, `DENY`).
    Kiss([u8; 4]),
    /// The server says its own clock is not synchronized (leap indicator 3).
    Unsynchronized,
}

impl fmt::Display for SntpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SntpError::Short(len) => write!(f, "an answer of {len} bytes"),
            SntpError::NotAServer(mode) => {
                write!(f, "mode {mode}, not a server's answer")
            }
            SntpError::Kiss(code) => match core::str::from_utf8(code) {
                Ok(code) => write!(f, "the server sent the kiss code {code}"),
                Err(_) => write!(f, "the server sent a kiss code {code:?}"),
            },
            SntpError::Unsynchronized => f.write_str("the server's clock is not set"),
        }
    }
}

impl core::error::Error for SntpError {}
// ANCHOR_END: error

// ANCHOR: parse
/// The server's transmit time from an answer.
pub fn parse(answer: &[u8]) -> Result<UnixTime, SntpError> {
    let Some(packet) = answer.first_chunk::<PACKET_LEN>() else {
        return Err(SntpError::Short(answer.len()));
    };
    // A 32-bit field of the packet, from its byte offset.
    let field =
        |at: usize| [packet[at], packet[at + 1], packet[at + 2], packet[at + 3]];
    let (leap, mode, stratum) = (packet[0] >> 6, packet[0] & 0b111, packet[1]);
    if mode != 4 {
        return Err(SntpError::NotAServer(mode));
    }
    if stratum == 0 {
        // The reference ID carries the kiss code.
        return Err(SntpError::Kiss(field(12)));
    }
    if leap == 3 {
        return Err(SntpError::Unsynchronized);
    }
    // The transmit timestamp: seconds since 1900, then a 32-bit fraction.
    let seconds = u32::from_be_bytes(field(40));
    let fraction = u32::from_be_bytes(field(44));
    Ok(UnixTime::from_micros(
        unix_seconds(seconds) * 1_000_000 + fraction_to_micros(fraction),
    ))
}

/// NTP's 32-bit seconds wrap on 7 February 2036. RFC 4330 reads a value with
/// the top bit clear as the next era, which keeps this right until 2104.
fn unix_seconds(ntp: u32) -> u64 {
    let since_1900 = if ntp & 0x8000_0000 == 0 {
        u64::from(ntp) + (1 << 32)
    } else {
        u64::from(ntp)
    };
    since_1900 - NTP_TO_UNIX
}
// ANCHOR_END: parse

/// A fraction of a second in units of 2^-32 s, in whole microseconds.
fn fraction_to_micros(fraction: u32) -> u64 {
    (u64::from(fraction) * 1_000_000) >> 32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server's answer with the transmit time `seconds`.`fraction`.
    fn answer(seconds: u32, fraction: u32) -> [u8; PACKET_LEN] {
        let mut packet = [0; PACKET_LEN];
        packet[0] = (4 << 3) | 4;
        packet[1] = 1;
        packet[40..44].copy_from_slice(&seconds.to_be_bytes());
        packet[44..48].copy_from_slice(&fraction.to_be_bytes());
        packet
    }

    #[test]
    fn the_request_is_version_4_client_mode() {
        let request = request();
        assert_eq!(request[0], 0x23);
        assert!(request[1..].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn the_transmit_time_becomes_unix_time() {
        // 1 December 2026, 00:00:02.5 UTC.
        let unix = 1_796_083_202_u64;
        let ntp = u32::try_from(unix + NTP_TO_UNIX).unwrap();
        let time = parse(&answer(ntp, 0x8000_0000)).unwrap();
        assert_eq!(time.as_micros(), unix * 1_000_000 + 500_000);
        assert_eq!(time.to_string(), "2026-12-01T00:00:02Z");
    }

    #[test]
    fn after_2036_the_seconds_belong_to_the_next_era() {
        // NTP's seconds wrap at 2036-02-07T06:28:16Z; 100 s later they read 100.
        let time = parse(&answer(100, 0)).unwrap();
        assert_eq!(time.to_string(), "2036-02-07T06:29:56Z");
    }

    #[test]
    fn bad_answers_are_refused() {
        assert_eq!(parse(&[0; 47]), Err(SntpError::Short(47)));
        assert_eq!(parse(&request()), Err(SntpError::NotAServer(3)));
        let mut kiss = answer(0, 0);
        kiss[1] = 0;
        kiss[12..16].copy_from_slice(b"RATE");
        assert_eq!(parse(&kiss), Err(SntpError::Kiss(*b"RATE")));
        assert_eq!(
            SntpError::Kiss(*b"RATE").to_string(),
            "the server sent the kiss code RATE"
        );
        let mut alarm = answer(0xe000_0000, 0);
        alarm[0] |= 0b1100_0000;
        assert_eq!(parse(&alarm), Err(SntpError::Unsynchronized));
    }

    #[test]
    fn dates_come_out_right_around_leap_days() {
        for (secs, shown) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_709_164_799, "2024-02-28T23:59:59Z"),
            (1_709_251_200, "2024-03-01T00:00:00Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(UnixTime::from_secs(secs).to_string(), shown);
        }
    }

    proptest::proptest! {
        #[test]
        fn a_fraction_is_less_than_a_second(fraction: u32) {
            proptest::prop_assert!(fraction_to_micros(fraction) < 1_000_000);
        }
    }
}
