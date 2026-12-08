//! The device's state in one color. The panel draws it around its edge on
//! both boards; on the Waveshare board a ring of twelve WS2812s shows it too,
//! driven by the RMT as in Chapter 12; and the console prints each change.

use core::fmt;

// ANCHOR: status
/// What the tasks report about the device: the lab task its alarms, the
/// network task the link, the updater a trial, the boot safe mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Alarms that are raised and nobody has acknowledged.
    pub unacknowledged: usize,
    /// An alarm still raised, acknowledged or not.
    pub raised: bool,
    pub online: bool,
    /// The firmware is an update on trial, not yet confirmed.
    pub on_trial: bool,
    /// Three crashes in a row (Chapter 23): the sensors are off.
    pub safe_mode: bool,
}

/// The ring's colors, the most urgent first: one color, one meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ring {
    /// An alarm nobody has seen: red.
    Alarm,
    /// Safe mode: magenta.
    Safe,
    /// An alarm seen but still raised: orange.
    Raised,
    /// No network: blue.
    Offline,
    /// An update on trial: cyan.
    Trial,
    /// All is well: green.
    Calm,
}

impl Status {
    /// The color that says the most urgent thing about the device.
    pub fn ring(&self) -> Ring {
        if self.unacknowledged > 0 {
            Ring::Alarm
        } else if self.safe_mode {
            Ring::Safe
        } else if self.raised {
            Ring::Raised
        } else if !self.online {
            Ring::Offline
        } else if self.on_trial {
            Ring::Trial
        } else {
            Ring::Calm
        }
    }
}

impl Ring {
    /// Every color, the most urgent first.
    pub const ALL: [Self; 6] = [
        Self::Alarm,
        Self::Safe,
        Self::Raised,
        Self::Offline,
        Self::Trial,
        Self::Calm,
    ];

    /// The color, as `0xRRGGBB`.
    pub const fn rgb(self) -> u32 {
        match self {
            Self::Alarm => 0xe5_39_35,
            Self::Safe => 0xd8_1b_60,
            Self::Raised => 0xff_98_00,
            Self::Offline => 0x1e_88_e5,
            Self::Trial => 0x00_ac_c1,
            Self::Calm => 0x43_a0_47,
        }
    }

    /// One LED's color, red, green and blue: the panel's color at a quarter
    /// of its value, since a WS2812 at full current dazzles at arm's length.
    pub fn led(self) -> [u8; 3] {
        let [_, r, g, b] = self.rgb().to_be_bytes();
        [r / 4, g / 4, b / 4]
    }
}
// ANCHOR_END: status

impl fmt::Display for Ring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Alarm => "red: an alarm nobody has acknowledged",
            Self::Safe => "magenta: safe mode",
            Self::Raised => "orange: an alarm is still raised",
            Self::Offline => "blue: offline",
            Self::Trial => "cyan: an update on trial",
            Self::Calm => "green: all is well",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_urgent_state_wins() {
        let calm = Status {
            online: true,
            ..Status::default()
        };
        assert_eq!(calm.ring(), Ring::Calm);
        assert_eq!(Status::default().ring(), Ring::Offline);
        let trial = Status {
            on_trial: true,
            ..calm
        };
        assert_eq!(trial.ring(), Ring::Trial);
        let raised = Status {
            raised: true,
            ..Status::default()
        };
        assert_eq!(raised.ring(), Ring::Raised);
        let unseen = Status {
            unacknowledged: 1,
            safe_mode: true,
            ..raised
        };
        assert_eq!(unseen.ring(), Ring::Alarm);
        let safe = Status {
            safe_mode: true,
            ..calm
        };
        assert_eq!(safe.ring(), Ring::Safe);
    }

    #[test]
    fn an_led_glows_at_a_quarter_of_the_panels_color() {
        assert_eq!(Ring::Calm.led(), [0x10, 0x28, 0x11]);
        assert_eq!(Ring::Alarm.led(), [0x39, 0x0e, 0x0d]);
    }
}
