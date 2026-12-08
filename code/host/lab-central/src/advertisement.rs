//! What a scanner hears: an advertisement and its scan response, each a list of
//! AD structures (length, type, data).

use std::fmt;

/// An AD structure: its type (the Bluetooth SIG's assigned number) and data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdField {
    pub kind: u8,
    pub data: Vec<u8>,
}

/// The advertisement a peripheral's controller sends, with the scan response
/// it answers an active scanner with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Advertisement {
    /// The advertiser's address, least significant byte first.
    pub address: [u8; 6],
    /// Whether the address is a random one (set with LE Set Random Address).
    pub random: bool,
    pub data: Vec<u8>,
    pub scan_response: Vec<u8>,
}

/// AD types the book's tests look for.
pub mod ad_type {
    pub const FLAGS: u8 = 0x01;
    pub const COMPLETE_SERVICE_UUIDS_16: u8 = 0x03;
    pub const COMPLETE_LOCAL_NAME: u8 = 0x09;
}

impl Advertisement {
    /// The AD structures of the advertisement and then of the scan response.
    /// A structure whose length runs past the end ends the list, as it would
    /// for a phone.
    #[must_use]
    pub fn fields(&self) -> Vec<AdField> {
        let mut fields = Vec::new();
        for mut rest in [self.data.as_slice(), self.scan_response.as_slice()] {
            while let [len, after @ ..] = rest {
                let len = usize::from(*len);
                let Some((field, next)) = after.split_at_checked(len) else {
                    break;
                };
                if let [kind, data @ ..] = field {
                    fields.push(AdField {
                        kind: *kind,
                        data: data.to_vec(),
                    });
                }
                rest = next;
            }
        }
        fields
    }

    /// The data of the first field of `kind`.
    #[must_use]
    pub fn field(&self, kind: u8) -> Option<Vec<u8>> {
        self.fields()
            .into_iter()
            .find(|field| field.kind == kind)
            .map(|field| field.data)
    }

    /// The device's complete local name.
    #[must_use]
    pub fn name(&self) -> Option<String> {
        self.field(ad_type::COMPLETE_LOCAL_NAME)
            .and_then(|name| String::from_utf8(name).ok())
    }

    /// The 16-bit service UUIDs it lists as complete.
    #[must_use]
    pub fn services(&self) -> Vec<u16> {
        self.field(ad_type::COMPLETE_SERVICE_UUIDS_16)
            .map(|data| {
                let (pairs, _) = data.as_chunks::<2>();
                pairs.iter().copied().map(u16::from_le_bytes).collect()
            })
            .unwrap_or_default()
    }
}

/// The address as a phone shows it: most significant byte first.
impl fmt::Display for Advertisement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (n, byte) in self.address.iter().rev().enumerate() {
            if n > 0 {
                f.write_str(":")?;
            }
            write!(f, "{byte:02X}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_come_from_both_halves_in_order() {
        let advertisement = Advertisement {
            address: [1, 2, 3, 4, 5, 0xc6],
            random: true,
            data: vec![2, 0x01, 0x06, 3, 0x03, 0x1a, 0x18],
            scan_response: vec![4, 0x09, b'L', b'a', b'b'],
        };
        assert_eq!(advertisement.services(), [0x181a]);
        assert_eq!(advertisement.name().as_deref(), Some("Lab"));
        assert_eq!(advertisement.field(ad_type::FLAGS), Some(vec![0x06]));
        assert_eq!(advertisement.to_string(), "C6:05:04:03:02:01");
    }

    #[test]
    fn a_length_past_the_end_ends_the_list() {
        let advertisement = Advertisement {
            address: [0; 6],
            random: false,
            data: vec![2, 0x01, 0x06, 9, 0x09, b'x'],
            scan_response: Vec::new(),
        };
        assert_eq!(advertisement.fields().len(), 1);
    }
}
