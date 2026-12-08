//! The lab's profile, which the device fetches from a server at start-up.

use serde::Deserialize;

// ANCHOR: profile
/// What the lab's server says about the lab: its name, and its offset from UTC
/// for the panel's clock. The strings borrow from the buffer the JSON was read
/// into, so parsing copies nothing.
#[derive(Debug, PartialEq, Deserialize)]
pub struct Profile<'a> {
    pub name: &'a str,
    pub timezone: &'a str,
    pub utc_offset_minutes: i16,
}
// ANCHOR_END: profile

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_borrows_from_its_json() {
        let json =
            br#"{"name":"Bench 3","timezone":"Europe/Berlin","utc_offset_minutes":60}"#;
        let (profile, used) = serde_json_core::from_slice::<Profile>(json).unwrap();
        assert_eq!(used, json.len());
        assert_eq!(
            profile,
            Profile {
                name: "Bench 3",
                timezone: "Europe/Berlin",
                utc_offset_minutes: 60
            }
        );
    }

    // ANCHOR: escapes
    #[test]
    fn unknown_fields_are_skipped_and_escapes_are_kept() {
        let json =
            br#"{"name":"Bench 3","floor":2,"timezone":"UTC","utc_offset_minutes":0}"#;
        assert!(serde_json_core::from_slice::<Profile>(json).is_ok());
        // A borrowed `&str` points into the JSON, so it cannot hold the
        // unescaped text: without a buffer to unescape into, the escapes stay.
        let escaped =
            br#"{"name":"Bench \"3\"","timezone":"UTC","utc_offset_minutes":0}"#;
        let (profile, _) = serde_json_core::from_slice::<Profile>(escaped).unwrap();
        assert_eq!(profile.name, r#"Bench \"3\""#);
    }
    // ANCHOR_END: escapes
}
