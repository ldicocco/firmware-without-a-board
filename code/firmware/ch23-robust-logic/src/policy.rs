//! Which offered image the device takes: one of its own project, for its own
//! chip, newer than what runs, and not a version that already failed here.

use core::fmt;

use crate::{AppInfo, Version};

// ANCHOR: policy
/// What runs now, as its own app descriptor says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Running<'a> {
    pub project: &'a str,
    pub version: Version,
    /// The image header's chip ID: 9 for the ESP32-S3, 32 for the ESP32-S31.
    pub chip_id: u16,
    /// A version that was installed here and rolled back, if any.
    pub rolled_back: Option<Version>,
}

/// Why an offered image is not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    OtherProject(heapless::String<32>),
    OtherChip(u16),
    BadVersion(heapless::String<32>),
    NotNewer(Version),
    RolledBack(Version),
}

impl Running<'_> {
    /// The offered image's version, if the device should install it.
    pub fn judge(&self, offered: &AppInfo) -> Result<Version, Refusal> {
        if offered.project != self.project {
            return Err(Refusal::OtherProject(offered.project.clone()));
        }
        if offered.chip_id != self.chip_id {
            return Err(Refusal::OtherChip(offered.chip_id));
        }
        let version = offered
            .version
            .parse()
            .map_err(|_| Refusal::BadVersion(offered.version.clone()))?;
        if self.rolled_back == Some(version) {
            return Err(Refusal::RolledBack(version));
        }
        if version <= self.version {
            return Err(Refusal::NotNewer(version));
        }
        Ok(version)
    }
}
// ANCHOR_END: policy

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OtherProject(project) => {
                write!(f, "it is {project}, not this firmware")
            }
            Self::OtherChip(chip_id) => write!(f, "it is for chip {chip_id}"),
            Self::BadVersion(version) => {
                write!(f, "its version {version:?} is unreadable")
            }
            Self::NotNewer(version) => write!(f, "{version} is not newer"),
            Self::RolledBack(version) => {
                write!(f, "{version} was installed before and rolled back")
            }
        }
    }
}

impl core::error::Error for Refusal {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::ToString;

    fn offered(project: &str, version: &str, chip_id: u16) -> AppInfo {
        AppInfo {
            chip_id,
            project: project.try_into().unwrap(),
            version: version.try_into().unwrap(),
        }
    }

    const RUNNING: Running = Running {
        project: "ch23-robust",
        version: Version::new(1, 0, 0),
        chip_id: 9,
        rolled_back: None,
    };

    #[test]
    fn a_newer_image_of_the_same_firmware_is_taken() {
        let image = offered("ch23-robust", "2.0.0", 9);
        assert_eq!(RUNNING.judge(&image), Ok(Version::new(2, 0, 0)));
    }

    #[test]
    fn other_firmware_other_chips_and_old_versions_are_refused() {
        let cases = [
            (
                offered("ch19-protocols", "2.0.0", 9),
                "it is ch19-protocols, not this firmware",
            ),
            (offered("ch23-robust", "2.0.0", 32), "it is for chip 32"),
            (offered("ch23-robust", "1.0.0", 9), "1.0.0 is not newer"),
            (offered("ch23-robust", "0.9.0", 9), "0.9.0 is not newer"),
            (
                offered("ch23-robust", "two", 9),
                "its version \"two\" is unreadable",
            ),
        ];
        for (image, why) in cases {
            let refusal = RUNNING.judge(&image).unwrap_err();
            assert_eq!(refusal.to_string(), why);
        }
    }

    #[test]
    fn a_version_that_was_rolled_back_is_not_taken_again() {
        let running = Running {
            rolled_back: Some(Version::new(2, 0, 1)),
            ..RUNNING
        };
        let again = offered("ch23-robust", "2.0.1", 9);
        assert_eq!(
            running.judge(&again),
            Err(Refusal::RolledBack(Version::new(2, 0, 1)))
        );
        let fixed = offered("ch23-robust", "2.0.2", 9);
        assert_eq!(running.judge(&fixed), Ok(Version::new(2, 0, 2)));
    }
}
