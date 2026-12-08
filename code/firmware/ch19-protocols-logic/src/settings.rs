//! The settings the network may change: the temperature alarm's limit and
//! whether the alarms are armed, from the page's form, from MQTT, and back out
//! as JSON.

use core::fmt;
use core::ops::RangeInclusive;

use ch17_lab_model::{Command, LabState, LimitError, parse_limit};
use serde::{Deserialize, Serialize};

/// The limits the network may set, in hundredths of a degree: the same range
/// as the panel's keypad.
pub const LIMIT_RANGE: RangeInclusive<i32> = 1500..=4500;

// ANCHOR: form
/// The page's form as the browser posts it, `limit=28.5&armed=on`. A checkbox
/// that is not ticked is not sent at all, so `armed` is an `Option`.
#[derive(Debug, Deserialize)]
pub struct SettingsForm {
    pub limit: heapless::String<8>,
    pub armed: Option<heapless::String<4>>,
}

impl SettingsForm {
    /// The commands for the lab task, or why the limit was refused.
    pub fn commands(&self) -> Result<[Command; 2], LimitError> {
        let limit = parse_limit(&self.limit, LIMIT_RANGE)?;
        Ok([Command::Limit(limit), Command::Armed(self.armed.is_some())])
    }
}
// ANCHOR_END: form

// ANCHOR: settings
/// The settings as JSON, for the page's API and MQTT's retained message:
/// `{"limit":28.0,"armed":true}`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub limit: f32,
    pub armed: bool,
}

impl From<&LabState> for Settings {
    #[allow(clippy::cast_precision_loss)]
    fn from(state: &LabState) -> Self {
        Self {
            limit: state.limit as f32 / 100.0,
            armed: state.armed,
        }
    }
}
// ANCHOR_END: settings

/// Why a command from the network was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// A topic this device does not take commands on.
    UnknownSetting,
    /// The payload is not UTF-8, or not a value of the setting.
    BadValue,
    /// A limit that is not a temperature in range.
    Limit(LimitError),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSetting => f.write_str("no such setting"),
            Self::BadValue => f.write_str("not a value of the setting"),
            Self::Limit(error) => write!(f, "limit: {error}"),
        }
    }
}

impl core::error::Error for CommandError {}

impl From<LimitError> for CommandError {
    fn from(error: LimitError) -> Self {
        Self::Limit(error)
    }
}

/// The command a setting's name and a text value make: `limit` and `26.5`,
/// `armed` and `false`.
pub fn command(setting: &str, value: &[u8]) -> Result<Command, CommandError> {
    let value = core::str::from_utf8(value).map_err(|_| CommandError::BadValue)?;
    match setting {
        "limit" => Ok(Command::Limit(parse_limit(value, LIMIT_RANGE)?)),
        "armed" => match value.trim() {
            "true" | "on" | "1" => Ok(Command::Armed(true)),
            "false" | "off" | "0" => Ok(Command::Armed(false)),
            _ => Err(CommandError::BadValue),
        },
        _ => Err(CommandError::UnknownSetting),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(limit: &str, armed: Option<&str>) -> SettingsForm {
        SettingsForm {
            limit: limit.try_into().unwrap(),
            armed: armed.map(|value| value.try_into().unwrap()),
        }
    }

    #[test]
    fn a_form_makes_two_commands() {
        assert_eq!(
            form("28.5", Some("on")).commands(),
            Ok([Command::Limit(2850), Command::Armed(true)])
        );
        assert_eq!(
            form("26", None).commands(),
            Ok([Command::Limit(2600), Command::Armed(false)])
        );
        assert_eq!(
            form("90", Some("on")).commands(),
            Err(LimitError::OutOfRange(LIMIT_RANGE))
        );
    }

    #[test]
    fn settings_read_from_the_lab_state() {
        let state = LabState {
            limit: 2850,
            armed: true,
            ..LabState::default()
        };
        let json: heapless::String<64> =
            serde_json_core::to_string(&Settings::from(&state)).unwrap();
        assert_eq!(json, r#"{"limit":28.5,"armed":true}"#);
    }

    #[test]
    fn commands_from_a_name_and_a_value() {
        assert_eq!(command("limit", b"26.5"), Ok(Command::Limit(2650)));
        assert_eq!(command("armed", b"false"), Ok(Command::Armed(false)));
        assert_eq!(command("armed", b"maybe"), Err(CommandError::BadValue));
        assert_eq!(command("armed", &[0xff]), Err(CommandError::BadValue));
        assert_eq!(command("colour", b"red"), Err(CommandError::UnknownSetting));
        assert_eq!(
            command("limit", b"hot"),
            Err(CommandError::Limit(LimitError::NotANumber))
        );
    }
}
