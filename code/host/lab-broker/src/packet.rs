//! MQTT 5's packets, as much of them as the broker needs: the fixed header,
//! the packets a client sends, decoded, and the ones the broker answers with,
//! encoded.

use std::fmt;

/// A packet that breaks MQTT's rules, or one this broker does not support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed;

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a malformed packet")
    }
}

impl std::error::Error for Malformed {}

/// The packet types, the high four bits of the first byte.
pub mod kind {
    pub const CONNECT: u8 = 1;
    pub const CONNACK: u8 = 2;
    pub const PUBLISH: u8 = 3;
    pub const PUBACK: u8 = 4;
    pub const SUBSCRIBE: u8 = 8;
    pub const SUBACK: u8 = 9;
    pub const UNSUBSCRIBE: u8 = 10;
    pub const UNSUBACK: u8 = 11;
    pub const PINGREQ: u8 = 12;
    pub const PINGRESP: u8 = 13;
    pub const DISCONNECT: u8 = 14;
}

/// Reason codes the broker sends.
pub mod reason {
    pub const SUCCESS: u8 = 0x00;
    pub const DISCONNECT_WITH_WILL: u8 = 0x04;
    pub const UNSUPPORTED_VERSION: u8 = 0x84;
    pub const SESSION_TAKEN_OVER: u8 = 0x8e;
    pub const QOS_NOT_SUPPORTED: u8 = 0x9b;
}

/// Where the first complete packet in `buffer` ends: its first byte, where
/// its body starts and how long the body is. `None` until it is complete.
pub fn split(buffer: &[u8]) -> Result<Option<(u8, usize, usize)>, Malformed> {
    let Some((&first, rest)) = buffer.split_first() else {
        return Ok(None);
    };
    // The remaining length: seven bits a byte, least significant first, at
    // most four bytes.
    let mut length = 0usize;
    for (index, &byte) in rest.iter().enumerate().take(4) {
        length |= usize::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            let start = 2 + index;
            let complete = buffer.len() >= start + length;
            return Ok(complete.then_some((first, start, length)));
        }
    }
    if rest.len() >= 4 {
        Err(Malformed)
    } else {
        Ok(None)
    }
}

/// A packet's body, read front to back.
pub struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn bytes(&mut self, len: usize) -> Result<&'a [u8], Malformed> {
        let (head, rest) = self.data.split_at_checked(len).ok_or(Malformed)?;
        self.data = rest;
        Ok(head)
    }

    /// The next `N` bytes, as an array.
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Malformed> {
        let (head, rest) = self.data.split_first_chunk().ok_or(Malformed)?;
        self.data = rest;
        Ok(*head)
    }

    pub fn byte(&mut self) -> Result<u8, Malformed> {
        let [byte] = self.array()?;
        Ok(byte)
    }

    pub fn u16(&mut self) -> Result<u16, Malformed> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, Malformed> {
        self.array().map(u32::from_be_bytes)
    }

    /// A variable byte integer: seven bits a byte, least significant first, at
    /// most four bytes.
    pub fn varint(&mut self) -> Result<u32, Malformed> {
        let mut value = 0;
        for shift in [0, 7, 14, 21] {
            let byte = self.byte()?;
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Malformed)
    }

    pub fn binary(&mut self) -> Result<&'a [u8], Malformed> {
        let len = self.u16()?;
        self.bytes(usize::from(len))
    }

    pub fn string(&mut self) -> Result<&'a str, Malformed> {
        std::str::from_utf8(self.binary()?).map_err(|_| Malformed)
    }

    /// The rest of the body.
    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.data)
    }

    /// A property list, of which the broker keeps only the session expiry
    /// interval: the others are read past, by their types.
    pub fn properties(&mut self) -> Result<Properties, Malformed> {
        let len = self.varint()?;
        let mut list =
            Reader::new(self.bytes(usize::try_from(len).map_err(|_| Malformed)?)?);
        let mut properties = Properties::default();
        while !list.is_empty() {
            match list.varint()? {
                0x11 => properties.session_expiry = list.u32()?,
                0x23 => properties.topic_alias = true,
                0x01 | 0x17 | 0x19 | 0x24 | 0x25 | 0x28 | 0x29 | 0x2a => {
                    list.byte()?;
                }
                0x13 | 0x21 | 0x22 => {
                    list.u16()?;
                }
                0x02 | 0x18 | 0x27 => {
                    list.u32()?;
                }
                0x0b => {
                    list.varint()?;
                }
                0x03 | 0x08 | 0x12 | 0x15 | 0x1a | 0x1c | 0x1f | 0x09 | 0x16 => {
                    list.binary()?;
                }
                0x26 => {
                    list.binary()?;
                    list.binary()?;
                }
                _ => return Err(Malformed),
            }
        }
        Ok(properties)
    }
}

/// The properties the broker acts on.
#[derive(Default)]
pub struct Properties {
    /// How long the session outlives its connection, in seconds.
    pub session_expiry: u32,
    /// The packet uses a topic alias, which this broker does not offer.
    pub topic_alias: bool,
}

/// The message a client leaves with the broker, published if its connection
/// ends without a DISCONNECT.
#[derive(Clone, Debug)]
pub struct Will {
    pub topic: String,
    pub payload: Vec<u8>,
    pub qos: u8,
    pub retain: bool,
}

/// A CONNECT's fields.
pub struct Connect<'a> {
    pub version: u8,
    pub client: &'a str,
    pub clean_start: bool,
    pub keep_alive: u16,
    pub session_expiry: u32,
    pub will: Option<Will>,
}

/// A PUBLISH's fields.
pub struct Publish<'a> {
    pub topic: &'a str,
    pub packet: Option<u16>,
    pub qos: u8,
    pub retain: bool,
    pub dup: bool,
    pub payload: &'a [u8],
}

/// A packet from a client.
pub enum Packet<'a> {
    Connect(Connect<'a>),
    Publish(Publish<'a>),
    /// A client's answer to a QoS 1 message the broker sent it.
    Puback,
    Subscribe(u16, Vec<(&'a str, u8)>),
    Unsubscribe(u16, Vec<&'a str>),
    Pingreq,
    Disconnect(u8),
}

impl<'a> Packet<'a> {
    /// The packet with first byte `first` and body `body`.
    pub fn decode(first: u8, body: &'a [u8]) -> Result<Self, Malformed> {
        let mut reader = Reader::new(body);
        let flags = first & 0x0f;
        match first >> 4 {
            kind::CONNECT => connect(&mut reader).map(Self::Connect),
            kind::PUBLISH => {
                let qos = (flags >> 1) & 3;
                let topic = reader.string()?;
                let packet = if qos > 0 { Some(reader.u16()?) } else { None };
                if reader.properties()?.topic_alias || topic.is_empty() || qos == 3 {
                    return Err(Malformed);
                }
                Ok(Self::Publish(Publish {
                    topic,
                    packet,
                    qos,
                    retain: flags & 1 == 1,
                    dup: flags & 8 == 8,
                    payload: reader.rest(),
                }))
            }
            kind::PUBACK => Ok(Self::Puback),
            kind::SUBSCRIBE => {
                let packet = reader.u16()?;
                reader.properties()?;
                let mut filters = Vec::new();
                while !reader.is_empty() {
                    filters.push((reader.string()?, reader.byte()? & 3));
                }
                Ok(Self::Subscribe(packet, filters))
            }
            kind::UNSUBSCRIBE => {
                let packet = reader.u16()?;
                reader.properties()?;
                let mut filters = Vec::new();
                while !reader.is_empty() {
                    filters.push(reader.string()?);
                }
                Ok(Self::Unsubscribe(packet, filters))
            }
            kind::PINGREQ => Ok(Self::Pingreq),
            kind::DISCONNECT if reader.is_empty() => {
                Ok(Self::Disconnect(reason::SUCCESS))
            }
            kind::DISCONNECT => reader.byte().map(Self::Disconnect),
            _ => Err(Malformed),
        }
    }
}

fn connect<'a>(reader: &mut Reader<'a>) -> Result<Connect<'a>, Malformed> {
    if reader.string()? != "MQTT" {
        return Err(Malformed);
    }
    let version = reader.byte()?;
    let flags = reader.byte()?;
    let keep_alive = reader.u16()?;
    let properties = if version == 5 {
        reader.properties()?
    } else {
        // An older client: the broker answers that it speaks only MQTT 5.
        Properties::default()
    };
    let client = if version == 5 { reader.string()? } else { "" };
    let will = if version == 5 && flags & 0x04 != 0 {
        reader.properties()?;
        let topic = reader.string()?.to_owned();
        let payload = reader.binary()?.to_vec();
        Some(Will {
            topic,
            payload,
            qos: (flags >> 3) & 3,
            retain: flags & 0x20 != 0,
        })
    } else {
        None
    };
    Ok(Connect {
        version,
        client,
        clean_start: flags & 0x02 != 0,
        keep_alive,
        session_expiry: properties.session_expiry,
        will,
    })
}

/// A packet: the first byte, the remaining length, the body.
pub fn encode(first: u8, body: &[u8]) -> Vec<u8> {
    let mut packet = vec![first];
    let mut len = body.len();
    loop {
        let byte = u8::try_from(len & 0x7f).expect("seven bits");
        len >>= 7;
        packet.push(if len > 0 { byte | 0x80 } else { byte });
        if len == 0 {
            break;
        }
    }
    packet.extend_from_slice(body);
    packet
}

/// A string as MQTT writes it: its length in two bytes, then its bytes.
pub fn put_string(body: &mut Vec<u8>, text: &str) {
    let len = u16::try_from(text.len()).expect("a topic under 64 KiB");
    body.extend_from_slice(&len.to_be_bytes());
    body.extend_from_slice(text.as_bytes());
}

/// A CONNACK. Its one property says that the broker takes QoS 0 and 1 only.
pub fn connack(session_present: bool, code: u8) -> Vec<u8> {
    const MAXIMUM_QOS: u8 = 0x24;
    encode(
        kind::CONNACK << 4,
        &[u8::from(session_present), code, 2, MAXIMUM_QOS, 1],
    )
}

/// A PUBLISH from the broker to a subscriber.
pub fn publish(
    topic: &str,
    packet: Option<u16>,
    retain: bool,
    payload: &[u8],
) -> Vec<u8> {
    let qos = u8::from(packet.is_some());
    let mut body = Vec::new();
    put_string(&mut body, topic);
    if let Some(packet) = packet {
        body.extend_from_slice(&packet.to_be_bytes());
    }
    // No properties.
    body.push(0);
    body.extend_from_slice(payload);
    encode(kind::PUBLISH << 4 | qos << 1 | u8::from(retain), &body)
}

/// A PUBACK with success, which may leave out its reason code.
pub fn puback(packet: u16) -> Vec<u8> {
    encode(kind::PUBACK << 4, &packet.to_be_bytes())
}

/// A SUBACK or UNSUBACK: the packet identifier, no properties, a reason code
/// for each filter.
pub fn suback(first: u8, packet: u16, codes: &[u8]) -> Vec<u8> {
    let mut body = packet.to_be_bytes().to_vec();
    body.push(0);
    body.extend_from_slice(codes);
    encode(first, &body)
}

pub fn pingresp() -> Vec<u8> {
    encode(kind::PINGRESP << 4, &[])
}

/// A DISCONNECT from the broker, with a reason code and no properties.
pub fn disconnect(code: u8) -> Vec<u8> {
    encode(kind::DISCONNECT << 4, &[code])
}

/// Whether `topic` matches `filter`: `+` matches one level, `#` at the end
/// matches the rest, and a topic that starts with `$` matches neither at its
/// first level.
pub fn matches(filter: &str, topic: &str) -> bool {
    if topic.starts_with('$') && (filter.starts_with('+') || filter.starts_with('#')) {
        return false;
    }
    let mut levels = topic.split('/');
    for pattern in filter.split('/') {
        match (pattern, levels.next()) {
            ("#", _) => return true,
            ("+", Some(_)) => {}
            (pattern, Some(level)) if pattern == level => {}
            _ => return false,
        }
    }
    levels.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_match_by_level() {
        assert!(matches("lab/bench-3/set/+", "lab/bench-3/set/limit"));
        assert!(!matches("lab/bench-3/set/+", "lab/bench-3/set"));
        assert!(!matches("lab/bench-3/set/+", "lab/bench-3/set/limit/x"));
        assert!(matches("lab/#", "lab/bench-3/readings"));
        assert!(matches("lab/#", "lab"));
        assert!(matches("+/+/status", "lab/bench-3/status"));
        assert!(!matches("#", "$SYS/uptime"));
        assert!(matches("lab/bench-3/status", "lab/bench-3/status"));
    }

    #[test]
    fn lengths_take_up_to_four_bytes() {
        let packet = encode(0x30, &[7; 321]);
        assert_eq!(&packet[..3], [0x30, 0xc1, 0x02]);
        assert_eq!(split(&packet), Ok(Some((0x30, 3, 321))));
        assert_eq!(split(&packet[..100]), Ok(None));
        assert_eq!(split(&[0x30, 0xff, 0xff, 0xff, 0xff]), Err(Malformed));
    }

    #[test]
    fn a_publish_reads_back() {
        let packet = publish("lab/x", Some(9), true, b"on");
        let (first, start, len) = split(&packet).unwrap().unwrap();
        let Ok(Packet::Publish(publish)) =
            Packet::decode(first, &packet[start..start + len])
        else {
            panic!("a publish");
        };
        assert_eq!(
            (
                publish.topic,
                publish.packet,
                publish.qos,
                publish.retain,
                publish.payload
            ),
            ("lab/x", Some(9), 1, true, &b"on"[..])
        );
    }
}
