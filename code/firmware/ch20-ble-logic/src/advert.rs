//! How the Lab Monitor presents itself before anyone connects: its address, its
//! name, and the 31 bytes of an advertisement.

use core::fmt::Write as _;

use embassy_time::Duration;
use heapless::String;
use trouble_host::prelude::*;

/// Every legacy advertisement and scan response holds at most 31 bytes.
pub const LEGACY_LEN: usize = 31;

/// "LabMonitor-" and four hex digits.
pub type Name = String<15>;

// ANCHOR: advertising
/// How the peripheral advertises: with which address, and in rounds of what
/// length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Advertising {
    /// The static random address, least significant byte first.
    pub address: [u8; 6],
    /// How long one round of advertising lasts. A round with no connection
    /// ends, and a new one begins: see `serve`.
    pub round: Duration,
}

impl Advertising {
    /// Rounds of 30 seconds: a pause of a few milliseconds twice a minute.
    pub const ROUND: Duration = Duration::from_secs(30);

    /// Advertising with `address`, in rounds of [`Advertising::ROUND`].
    #[must_use]
    pub const fn new(address: [u8; 6]) -> Self {
        Self {
            address,
            round: Self::ROUND,
        }
    }
}
// ANCHOR_END: advertising

// ANCHOR: address
/// A static random address from the chip's Bluetooth MAC address. esp-hal
/// gives the MAC most significant byte first; HCI wants the address least
/// significant byte first, and a static random address has the top two bits
/// of its most significant byte set. The same chip gets the same address on
/// every boot, so a phone that knew it finds it again.
#[must_use]
pub fn static_address(mac: [u8; 6]) -> [u8; 6] {
    let mut address = mac;
    address.reverse();
    address[5] |= 0b1100_0000;
    address
}

/// The name a scanner shows: the address's last four hex digits as a phone
/// writes the address, most significant byte first.
#[must_use]
pub fn name(address: [u8; 6]) -> Name {
    let mut name = Name::new();
    // 11 + 4 characters: the name always fits.
    let _ = write!(name, "LabMonitor-{:02X}{:02X}", address[1], address[0]);
    name
}
// ANCHOR_END: address

// ANCHOR: advertisement
/// The advertisement: general discoverable, LE only, and the service a
/// scanner can filter on. The name goes in the scan response, which only a
/// scanner that asks receives, to keep the advertisement short.
#[must_use]
pub fn advertising_data() -> heapless::Vec<u8, LEGACY_LEN> {
    let services = [service::ENVIRONMENTAL_SENSING.to_u16().to_le_bytes()];
    encode(&[
        AdStructure::Flags(LE_GENERAL_DISCOVERABLE | BR_EDR_NOT_SUPPORTED),
        AdStructure::CompleteServiceUuids16(&services),
    ])
}

/// The scan response: the complete local name.
#[must_use]
pub fn scan_response(name: &str) -> heapless::Vec<u8, LEGACY_LEN> {
    encode(&[AdStructure::CompleteLocalName(name.as_bytes())])
}

/// AD structures encoded into one legacy payload. What does not fit is left
/// out, as trouble-host refuses it: the structures here are short.
fn encode(structures: &[AdStructure<'_>]) -> heapless::Vec<u8, LEGACY_LEN> {
    let mut buf = [0; LEGACY_LEN];
    let len = AdStructure::encode_slice(structures, &mut buf).unwrap_or(0);
    buf.get(..len)
        .and_then(|bytes| heapless::Vec::from_slice(bytes).ok())
        .unwrap_or_default()
}
// ANCHOR_END: advertisement

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_a_static_random_one_from_the_mac() {
        let address = static_address([0x24, 0x58, 0x7c, 0x12, 0x1a, 0x2b]);
        assert_eq!(address, [0x2b, 0x1a, 0x12, 0x7c, 0x58, 0xe4]);
        assert_eq!(address[5] >> 6, 0b11);
        assert_eq!(name(address).as_str(), "LabMonitor-1A2B");
    }

    // ANCHOR: test_advertisement
    #[test]
    fn the_advertisement_lists_environmental_sensing() {
        let data = advertising_data();
        // Flags: length 2, type 0x01, LE General Discoverable and no BR/EDR.
        // Complete 16-bit service UUIDs: length 3, type 0x03, 0x181A.
        assert_eq!(data.as_slice(), [2, 0x01, 0x06, 3, 0x03, 0x1a, 0x18]);
        let response = scan_response("LabMonitor-1A2B");
        assert_eq!(response.len(), 2 + 15);
        assert_eq!(&response[..2], [16, 0x09]);
    }
    // ANCHOR_END: test_advertisement
}
