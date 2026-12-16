//! A GATT client small enough to read: the ATT requests a phone sends to find a
//! service, read and write its characteristics and subscribe to them, built and
//! parsed by hand. The Bluetooth Core specification, Volume 3, Part F, has the
//! PDUs; Part G has the procedures built from them.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;

use crate::Central;

/// ATT opcodes the client sends and receives: each request's response is
/// the next opcode.
mod att {
    pub const ERROR_RSP: u8 = 0x01;
    pub const EXCHANGE_MTU_REQ: u8 = 0x02;
    pub const EXCHANGE_MTU_RSP: u8 = 0x03;
    pub const FIND_INFORMATION_REQ: u8 = 0x04;
    pub const FIND_INFORMATION_RSP: u8 = 0x05;
    pub const READ_BY_TYPE_REQ: u8 = 0x08;
    pub const READ_BY_TYPE_RSP: u8 = 0x09;
    pub const READ_REQ: u8 = 0x0a;
    pub const READ_RSP: u8 = 0x0b;
    pub const READ_BY_GROUP_TYPE_REQ: u8 = 0x10;
    pub const READ_BY_GROUP_TYPE_RSP: u8 = 0x11;
    pub const WRITE_REQ: u8 = 0x12;
    pub const WRITE_RSP: u8 = 0x13;
    pub const HANDLE_VALUE_NTF: u8 = 0x1b;
    pub const HANDLE_VALUE_IND: u8 = 0x1d;
    pub const HANDLE_VALUE_CFM: u8 = 0x1e;
}

/// GATT's own attribute types.
const PRIMARY_SERVICE: u16 = 0x2800;
const CHARACTERISTIC: u16 = 0x2803;
const CLIENT_CHARACTERISTIC_CONFIGURATION: u16 = 0x2902;
/// The error a server answers when a search finds nothing more.
const ATTRIBUTE_NOT_FOUND: u8 = 0x0a;

/// A UUID as GATT carries it: 16 bits for the SIG's assigned numbers, 128 for
/// everyone else's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Uuid {
    Short(u16),
    Long(u128),
}

impl Uuid {
    /// A UUID from the bytes of a PDU, least significant byte first.
    fn from_le_bytes(bytes: &[u8]) -> Option<Self> {
        if let Ok(short) = <[u8; 2]>::try_from(bytes) {
            Some(Self::Short(u16::from_le_bytes(short)))
        } else {
            <[u8; 16]>::try_from(bytes)
                .ok()
                .map(|long| Self::Long(u128::from_le_bytes(long)))
        }
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Short(uuid) => write!(f, "{uuid:#06x}"),
            Self::Long(uuid) => {
                let hex = format!("{uuid:032x}");
                write!(
                    f,
                    "{}-{}-{}-{}-{}",
                    &hex[..8],
                    &hex[8..12],
                    &hex[12..16],
                    &hex[16..20],
                    &hex[20..]
                )
            }
        }
    }
}

/// A primary service: the handles of its attributes, and its type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Service {
    pub start: u16,
    pub end: u16,
    pub uuid: Uuid,
}

/// A characteristic: its declaration's handle, its properties, the handle of
/// its value, the last handle of its descriptors, and its type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Characteristic {
    pub handle: u16,
    pub properties: u8,
    pub value_handle: u16,
    pub end: u16,
    pub uuid: Uuid,
}

/// Properties of a characteristic, as bits of [`Characteristic::properties`].
pub mod properties {
    pub const READ: u8 = 0x02;
    pub const WRITE: u8 = 0x08;
    pub const NOTIFY: u8 = 0x10;
}

/// A value the server sent without being asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub handle: u16,
    pub value: Vec<u8>,
}

/// Why a request failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttError {
    /// The server answered with an Error Response.
    Response { request: u8, handle: u16, code: u8 },
    /// The connection ended before the answer came.
    Closed,
    /// The answer was not the PDU the request expects.
    Unexpected { opcode: u8 },
    /// No service or characteristic of that UUID.
    Missing(Uuid),
}

impl AttError {
    /// The error code of an Error Response, if this is one.
    #[must_use]
    pub fn code(&self) -> Option<u8> {
        match *self {
            Self::Response { code, .. } => Some(code),
            _ => None,
        }
    }
}

impl fmt::Display for AttError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Response {
                request,
                handle,
                code,
            } => {
                let name = match code {
                    0x01 => "invalid handle",
                    0x02 => "read not permitted",
                    0x03 => "write not permitted",
                    0x06 => "request not supported",
                    0x0a => "attribute not found",
                    0x0d => "invalid attribute value length",
                    0x13 => "value not allowed",
                    _ => "error",
                };
                write!(f, "request {request:#04x} on handle {handle:#06x}: ")?;
                write!(f, "{name} ({code:#04x})")
            }
            Self::Closed => f.write_str("the connection ended"),
            Self::Unexpected { opcode } => write!(f, "unexpected PDU {opcode:#04x}"),
            Self::Missing(uuid) => write!(f, "nothing of type {uuid}"),
        }
    }
}

impl std::error::Error for AttError {}

/// A handle as two bytes, least significant first.
fn le(value: u16) -> [u8; 2] {
    value.to_le_bytes()
}

/// The entries of a list answer, each `len` bytes long; none if `len` is 0.
fn list_entries(list: &[u8], len: u8) -> impl Iterator<Item = &[u8]> {
    list.chunks_exact(usize::from(len).max(1))
        .filter(move |_| len > 0)
}

// ANCHOR: client
/// A GATT client on a connected [`Central`].
pub struct Client<'c> {
    central: &'c Central,
    notifications: RefCell<VecDeque<Notification>>,
}

impl<'c> Client<'c> {
    #[must_use]
    pub fn new(central: &'c Central) -> Self {
        Self {
            central,
            notifications: RefCell::new(VecDeque::new()),
        }
    }

    /// Sends a request and waits for its answer. Notifications that arrive in
    /// between are kept for [`Client::notification`].
    pub async fn request(&self, pdu: &[u8]) -> Result<Vec<u8>, AttError> {
        self.central.send(pdu).map_err(|_| AttError::Closed)?;
        loop {
            let answer = self.central.receive().await.ok_or(AttError::Closed)?;
            match answer.as_slice() {
                [att::HANDLE_VALUE_NTF | att::HANDLE_VALUE_IND, ..] => {
                    self.keep(&answer)
                }
                [att::ERROR_RSP, request, h0, h1, code] => {
                    return Err(AttError::Response {
                        request: *request,
                        handle: u16::from_le_bytes([*h0, *h1]),
                        code: *code,
                    });
                }
                _ => return Ok(answer),
            }
        }
    }

    /// The next notification, once the server sends one; `None` if the
    /// connection ends first.
    pub async fn notification(&self) -> Option<Notification> {
        loop {
            if let Some(notification) = self.notifications.borrow_mut().pop_front() {
                return Some(notification);
            }
            let pdu = self.central.receive().await?;
            self.keep(&pdu);
        }
    }

    /// Keeps a notification, and confirms an indication.
    fn keep(&self, pdu: &[u8]) {
        if let [opcode, h0, h1, value @ ..] = pdu {
            if *opcode == att::HANDLE_VALUE_IND {
                let _ = self.central.send(&[att::HANDLE_VALUE_CFM]);
            }
            self.notifications.borrow_mut().push_back(Notification {
                handle: u16::from_le_bytes([*h0, *h1]),
                value: value.to_vec(),
            });
        }
    }
    // ANCHOR_END: client

    /// Exchange MTU: offers `mtu`, returns the server's.
    pub async fn exchange_mtu(&self, mtu: u16) -> Result<u16, AttError> {
        let [lo, hi] = le(mtu);
        match self
            .request(&[att::EXCHANGE_MTU_REQ, lo, hi])
            .await?
            .as_slice()
        {
            [att::EXCHANGE_MTU_RSP, lo, hi] => Ok(u16::from_le_bytes([*lo, *hi])),
            other => Err(unexpected(other)),
        }
    }

    // ANCHOR: services
    /// Every primary service: Read By Group Type over all handles, again and
    /// again from where the last answer ended, until the server finds no more.
    pub async fn services(&self) -> Result<Vec<Service>, AttError> {
        let mut services = Vec::new();
        let mut start = 0x0001;
        loop {
            let mut request = vec![att::READ_BY_GROUP_TYPE_REQ];
            request.extend(le(start));
            request.extend(le(0xffff));
            request.extend(le(PRIMARY_SERVICE));
            let answer = match self.request(&request).await {
                Err(error) if error.code() == Some(ATTRIBUTE_NOT_FOUND) => break,
                answer => answer?,
            };
            // The response, the length of each entry, then start, end and UUID
            // in each.
            let [att::READ_BY_GROUP_TYPE_RSP, len, entries @ ..] = answer.as_slice()
            else {
                return Err(unexpected(&answer));
            };
            for entry in list_entries(entries, *len) {
                let [s0, s1, e0, e1, uuid @ ..] = entry else {
                    return Err(unexpected(&answer));
                };
                services.push(Service {
                    start: u16::from_le_bytes([*s0, *s1]),
                    end: u16::from_le_bytes([*e0, *e1]),
                    uuid: Uuid::from_le_bytes(uuid)
                        .ok_or_else(|| unexpected(&answer))?,
                });
            }
            // On past the last service found; a server that goes back ends the
            // search instead of looping.
            match services.last().and_then(|last| last.end.checked_add(1)) {
                Some(next) if next > start => start = next,
                _ => break,
            }
        }
        Ok(services)
    }
    // ANCHOR_END: services

    /// The characteristics of `service`: Read By Type for characteristic
    /// declarations within its handles.
    pub async fn characteristics(
        &self,
        service: &Service,
    ) -> Result<Vec<Characteristic>, AttError> {
        let mut found: Vec<Characteristic> = Vec::new();
        let mut start = service.start;
        while start <= service.end {
            let mut request = vec![att::READ_BY_TYPE_REQ];
            request.extend(le(start));
            request.extend(le(service.end));
            request.extend(le(CHARACTERISTIC));
            let answer = match self.request(&request).await {
                Err(error) if error.code() == Some(ATTRIBUTE_NOT_FOUND) => break,
                answer => answer?,
            };
            // The response, the length of each entry, then the declaration's
            // handle, and its value: properties, value handle, UUID.
            let [att::READ_BY_TYPE_RSP, len, entries @ ..] = answer.as_slice() else {
                return Err(unexpected(&answer));
            };
            for entry in list_entries(entries, *len) {
                let [h0, h1, properties, v0, v1, uuid @ ..] = entry else {
                    return Err(unexpected(&answer));
                };
                found.push(Characteristic {
                    handle: u16::from_le_bytes([*h0, *h1]),
                    properties: *properties,
                    value_handle: u16::from_le_bytes([*v0, *v1]),
                    end: service.end,
                    uuid: Uuid::from_le_bytes(uuid)
                        .ok_or_else(|| unexpected(&answer))?,
                });
            }
            match found.last().and_then(|last| last.handle.checked_add(1)) {
                Some(next) if next > start => start = next,
                _ => break,
            }
        }
        // Each characteristic's descriptors end where the next one begins.
        let next_handles: Vec<u16> = found
            .iter()
            .skip(1)
            .map(|c| c.handle.saturating_sub(1))
            .collect();
        for (characteristic, end) in found.iter_mut().zip(next_handles) {
            characteristic.end = end;
        }
        Ok(found)
    }

    /// The descriptors of `characteristic`, by handle and type: Find
    /// Information between its value and its end.
    pub async fn descriptors(
        &self,
        characteristic: &Characteristic,
    ) -> Result<Vec<(u16, Uuid)>, AttError> {
        let mut found = Vec::new();
        let Some(mut start) = characteristic.value_handle.checked_add(1) else {
            return Ok(Vec::new());
        };
        while start <= characteristic.end {
            let mut request = vec![att::FIND_INFORMATION_REQ];
            request.extend(le(start));
            request.extend(le(characteristic.end));
            let answer = match self.request(&request).await {
                Err(error) if error.code() == Some(ATTRIBUTE_NOT_FOUND) => break,
                answer => answer?,
            };
            // The response, the format (1: 16-bit UUIDs, 2: 128-bit), then
            // pairs of a handle and a UUID.
            let (size, entries) = match answer.as_slice() {
                [att::FIND_INFORMATION_RSP, 1, entries @ ..] => (4, entries),
                [att::FIND_INFORMATION_RSP, 2, entries @ ..] => (18, entries),
                other => return Err(unexpected(other)),
            };
            for entry in list_entries(entries, size) {
                let [h0, h1, uuid @ ..] = entry else {
                    return Err(unexpected(&answer));
                };
                let uuid =
                    Uuid::from_le_bytes(uuid).ok_or_else(|| unexpected(&answer))?;
                found.push((u16::from_le_bytes([*h0, *h1]), uuid));
            }
            match found.last().and_then(|(handle, _)| handle.checked_add(1)) {
                Some(next) if next > start => start = next,
                _ => break,
            }
        }
        Ok(found)
    }

    // ANCHOR: find
    /// The characteristic of type `uuid` in the service of type `service`.
    pub async fn find(
        &self,
        service: Uuid,
        uuid: Uuid,
    ) -> Result<Characteristic, AttError> {
        let services = self.services().await?;
        let service = services
            .iter()
            .find(|s| s.uuid == service)
            .ok_or(AttError::Missing(service))?;
        self.characteristics(service)
            .await?
            .into_iter()
            .find(|c| c.uuid == uuid)
            .ok_or(AttError::Missing(uuid))
    }
    // ANCHOR_END: find

    /// Read Request: the value of the attribute at `handle`.
    pub async fn read(&self, handle: u16) -> Result<Vec<u8>, AttError> {
        let [lo, hi] = le(handle);
        let answer = self.request(&[att::READ_REQ, lo, hi]).await?;
        match answer.split_first() {
            Some((&att::READ_RSP, value)) => Ok(value.to_vec()),
            _ => Err(unexpected(&answer)),
        }
    }

    /// Write Request: `value` into the attribute at `handle`.
    pub async fn write(&self, handle: u16, value: &[u8]) -> Result<(), AttError> {
        let mut request = vec![att::WRITE_REQ];
        request.extend(le(handle));
        request.extend_from_slice(value);
        match self.request(&request).await?.as_slice() {
            [att::WRITE_RSP] => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    // ANCHOR: subscribe
    /// Turns on notifications of `characteristic`: 0x0001 into its Client
    /// Characteristic Configuration descriptor.
    pub async fn subscribe(
        &self,
        characteristic: &Characteristic,
    ) -> Result<(), AttError> {
        let uuid = Uuid::Short(CLIENT_CHARACTERISTIC_CONFIGURATION);
        let (cccd, _) = self
            .descriptors(characteristic)
            .await?
            .into_iter()
            .find(|(_, kind)| *kind == uuid)
            .ok_or(AttError::Missing(uuid))?;
        self.write(cccd, &[0x01, 0x00]).await
    }
    // ANCHOR_END: subscribe
}

fn unexpected(pdu: &[u8]) -> AttError {
    AttError::Unexpected {
        opcode: pdu.first().copied().unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_read_as_the_sig_writes_them() {
        assert_eq!(Uuid::Short(0x181a).to_string(), "0x181a");
        let long = Uuid::Long(0x1ab5_0001_c0de_4e20_8b1e_2026_b0a0_d000);
        assert_eq!(long.to_string(), "1ab50001-c0de-4e20-8b1e-2026b0a0d000");
        let bytes = 0x1ab5_0001_c0de_4e20_8b1e_2026_b0a0_d000_u128.to_le_bytes();
        assert_eq!(Uuid::from_le_bytes(&bytes), Some(long));
    }
}
