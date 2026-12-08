//! The Lab Monitor's MQTT topics: where it publishes, what it subscribes to, and
//! the commands that arrive there.

use core::fmt::Write as _;

use ch17_lab_model::Command;

use crate::settings::{self, CommandError};

/// A topic name, at most 64 bytes.
pub type Topic = heapless::String<64>;

// ANCHOR: topics
/// The topics of one device, under `lab/<device>/`:
///
/// - `readings`: one JSON report per reading, at least once (QoS 1);
/// - `status`: `online`, retained; the will sets `offline` when the device
///   vanishes;
/// - `settings`: the settings as JSON, retained, after every change;
/// - `set/<setting>`: what the device subscribes to, `set/limit` with `26.5`
///   or `set/armed` with `false`.
#[derive(Clone, Copy, Debug)]
pub struct Topics<'a> {
    device: &'a str,
}

impl<'a> Topics<'a> {
    pub const fn new(device: &'a str) -> Self {
        Self { device }
    }

    pub fn readings(&self) -> Topic {
        self.topic("readings")
    }

    pub fn status(&self) -> Topic {
        self.topic("status")
    }

    pub fn settings(&self) -> Topic {
        self.topic("settings")
    }

    /// The filter the device subscribes to: every setting, `+` matching one
    /// level of the topic.
    pub fn commands(&self) -> Topic {
        self.topic("set/+")
    }

    /// The command a message on one of the device's `set/` topics carries.
    pub fn command(
        &self,
        topic: &str,
        payload: &[u8],
    ) -> Result<Command, CommandError> {
        let setting = topic
            .strip_prefix("lab/")
            .and_then(|rest| rest.strip_prefix(self.device))
            .and_then(|rest| rest.strip_prefix("/set/"))
            .ok_or(CommandError::UnknownSetting)?;
        settings::command(setting, payload)
    }

    fn topic(&self, leaf: &str) -> Topic {
        let mut topic = Topic::new();
        write!(topic, "lab/{}/{leaf}", self.device)
            .expect("a device name under 40 bytes");
        topic
    }
}
// ANCHOR_END: topics

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_live_under_the_device() {
        let topics = Topics::new("bench-3");
        assert_eq!(topics.readings(), "lab/bench-3/readings");
        assert_eq!(topics.status(), "lab/bench-3/status");
        assert_eq!(topics.commands(), "lab/bench-3/set/+");
    }

    #[test]
    fn commands_come_only_from_the_devices_own_topics() {
        let topics = Topics::new("bench-3");
        assert_eq!(
            topics.command("lab/bench-3/set/limit", b"26.5"),
            Ok(Command::Limit(2650))
        );
        assert_eq!(
            topics.command("lab/bench-3/set/armed", b"off"),
            Ok(Command::Armed(false))
        );
        for topic in [
            "lab/bench-4/set/limit",
            "lab/bench-3/readings",
            "lab/bench-3",
        ] {
            assert_eq!(
                topics.command(topic, b"26"),
                Err(CommandError::UnknownSetting),
                "{topic}"
            );
        }
    }
}
