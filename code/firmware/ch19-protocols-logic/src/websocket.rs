//! RFC 6455 by hand: the handshake's accept key and the frame header, the two
//! pieces of a WebSocket that are not plain bytes. picoserve has its own; the
//! harness's WebSocket client uses this one to talk to it, and the tests
//! below check it against the RFC's own examples.

// ANCHOR: accept
/// The GUID every server appends to the client's key (RFC 6455, section 1.3).
const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The `Sec-WebSocket-Accept` a server must answer for the client's
/// `Sec-WebSocket-Key`: the SHA-1 of the key and the GUID, in base64. It
/// proves the server read the request, so a cache or a server that knows
/// nothing of WebSockets cannot answer by accident.
pub fn accept_key(key: &str) -> [u8; 28] {
    let mut sha1 = sha1_smol::Sha1::new();
    sha1.update(key.trim().as_bytes());
    sha1.update(GUID);
    base64(&sha1.digest().bytes())
}

/// Twenty bytes in base64: 27 characters and one `=` of padding.
fn base64(bytes: &[u8; 20]) -> [u8; 28] {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = [b'='; 28];
    // Every three bytes are four characters of six bits; the last group has two
    // bytes, padded with a zero byte, and its fourth character is the `=`.
    for (group, chunk) in bytes.chunks(3).enumerate() {
        let [a, b, c] =
            [0, 1, 2].map(|i| u32::from(chunk.get(i).copied().unwrap_or(0)));
        let bits = a << 16 | b << 8 | c;
        for (i, slot) in out[group * 4..][..=chunk.len()].iter_mut().enumerate() {
            *slot = ALPHABET[usize::try_from(bits >> (18 - 6 * i) & 0x3f).unwrap_or(0)];
        }
    }
    out
}
// ANCHOR_END: accept

// ANCHOR: header
/// What a frame carries (RFC 6455, section 5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opcode {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

impl From<Opcode> for u8 {
    fn from(opcode: Opcode) -> Self {
        match opcode {
            Opcode::Continuation => 0x0,
            Opcode::Text => 0x1,
            Opcode::Binary => 0x2,
            Opcode::Close => 0x8,
            Opcode::Ping => 0x9,
            Opcode::Pong => 0xa,
        }
    }
}

impl TryFrom<u8> for Opcode {
    type Error = FrameError;

    fn try_from(bits: u8) -> Result<Self, FrameError> {
        Ok(match bits {
            0x0 => Self::Continuation,
            0x1 => Self::Text,
            0x2 => Self::Binary,
            0x8 => Self::Close,
            0x9 => Self::Ping,
            0xa => Self::Pong,
            _ => return Err(FrameError::ReservedOpcode(bits)),
        })
    }
}

/// A frame's header: whether it ends a message, what it carries, the mask a
/// client must apply, and the payload's length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub fin: bool,
    pub opcode: Opcode,
    pub mask: Option<[u8; 4]>,
    pub len: u64,
}

/// Why bytes are not a frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// An opcode RFC 6455 keeps for later use.
    ReservedOpcode(u8),
    /// RSV1 to RSV3 are set, which only a negotiated extension may do.
    ReservedBits,
    /// A control frame (close, ping, pong) longer than 125 bytes or split.
    BadControlFrame,
}

impl Header {
    /// The header as bytes: 2 to 14 of them, in `out`.
    pub fn encode(self, out: &mut [u8; 14]) -> &[u8] {
        out[0] = u8::from(self.fin) << 7 | u8::from(self.opcode);
        let mask_bit = if self.mask.is_some() { 0x80 } else { 0 };
        // The length takes 7 bits up to 125, then 126 and 16 bits, then 127
        // and 64 bits.
        let mut end = match (u8::try_from(self.len), u16::try_from(self.len)) {
            (Ok(short @ 0..=125), _) => {
                out[1] = mask_bit | short;
                2
            }
            (_, Ok(medium)) => {
                out[1] = mask_bit | 126;
                out[2..4].copy_from_slice(&medium.to_be_bytes());
                4
            }
            _ => {
                out[1] = mask_bit | 127;
                out[2..10].copy_from_slice(&self.len.to_be_bytes());
                10
            }
        };
        if let Some(mask) = self.mask {
            out[end..end + 4].copy_from_slice(&mask);
            end += 4;
        }
        &out[..end]
    }

    /// The header at the start of `bytes` and its length, `Ok(None)` if more
    /// bytes are needed to tell.
    pub fn decode(bytes: &[u8]) -> Result<Option<(Self, usize)>, FrameError> {
        let [first, second, rest @ ..] = bytes else {
            return Ok(None);
        };
        if first & 0x70 != 0 {
            return Err(FrameError::ReservedBits);
        }
        let fin = first & 0x80 != 0;
        let opcode = Opcode::try_from(first & 0x0f)?;
        let (len, rest) = match second & 0x7f {
            126 => match rest.split_first_chunk::<2>() {
                Some((len, rest)) => (u64::from(u16::from_be_bytes(*len)), rest),
                None => return Ok(None),
            },
            127 => match rest.split_first_chunk::<8>() {
                Some((len, rest)) => (u64::from_be_bytes(*len), rest),
                None => return Ok(None),
            },
            len => (u64::from(len), rest),
        };
        let control = matches!(opcode, Opcode::Close | Opcode::Ping | Opcode::Pong);
        if control && (len > 125 || !fin) {
            return Err(FrameError::BadControlFrame);
        }
        let (mask, rest) = if second & 0x80 == 0 {
            (None, rest)
        } else {
            match rest.split_first_chunk::<4>() {
                Some((mask, rest)) => (Some(*mask), rest),
                None => return Ok(None),
            }
        };
        let header = Self {
            fin,
            opcode,
            mask,
            len,
        };
        Ok(Some((header, bytes.len() - rest.len())))
    }
}

/// Masks or unmasks a payload: each byte XOR the mask's byte at its position
/// modulo four. A client masks every frame it sends, so that a proxy on the
/// way cannot mistake its bytes for HTTP it would cache.
pub fn apply_mask(mask: [u8; 4], payload: &mut [u8]) {
    payload
        .iter_mut()
        .zip(mask.iter().cycle())
        .for_each(|(byte, mask)| *byte ^= mask);
}
// ANCHOR_END: header

impl core::fmt::Display for FrameError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ReservedOpcode(bits) => write!(f, "reserved opcode {bits:#x}"),
            Self::ReservedBits => f.write_str("reserved bits set"),
            Self::BadControlFrame => f.write_str("a control frame too long or split"),
        }
    }
}

impl core::error::Error for FrameError {}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    // ANCHOR: rfc_examples
    #[test]
    fn the_rfcs_handshake() {
        // RFC 6455, section 1.3.
        assert_eq!(
            &accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            b"s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn the_rfcs_frames() {
        // RFC 6455, section 5.7: "Hello" unmasked, then masked.
        let (header, len) = Header::decode(&[0x81, 0x05, b'H']).unwrap().unwrap();
        assert_eq!(len, 2);
        assert_eq!(
            header,
            Header {
                fin: true,
                opcode: Opcode::Text,
                mask: None,
                len: 5
            }
        );
        let masked = [
            0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58,
        ];
        let (header, len) = Header::decode(&masked).unwrap().unwrap();
        assert_eq!((header.mask, len), (Some([0x37, 0xfa, 0x21, 0x3d]), 6));
        let mut payload = masked[len..].to_owned();
        apply_mask(header.mask.unwrap(), &mut payload);
        assert_eq!(payload, b"Hello");
        // A fragmented message: "Hel", then "lo" in a continuation.
        let (first, _) = Header::decode(&[0x01, 0x03]).unwrap().unwrap();
        let (last, _) = Header::decode(&[0x80, 0x02]).unwrap().unwrap();
        assert_eq!((first.fin, first.opcode), (false, Opcode::Text));
        assert_eq!((last.fin, last.opcode), (true, Opcode::Continuation));
        // 256 bytes and 64 KiB of binary data: the two longer lengths.
        let header = |len| Header {
            fin: true,
            opcode: Opcode::Binary,
            mask: None,
            len,
        };
        let mut out = [0; 14];
        assert_eq!(header(256).encode(&mut out), [0x82, 0x7e, 0x01, 0x00]);
        assert_eq!(
            header(65_536).encode(&mut out),
            [0x82, 0x7f, 0, 0, 0, 0, 0, 1, 0, 0]
        );
    }
    // ANCHOR_END: rfc_examples

    #[test]
    fn what_is_not_a_header() {
        assert_eq!(Header::decode(&[0x81]), Ok(None));
        assert_eq!(
            Header::decode(&[0x82, 0x7e, 0x01]),
            Ok(None),
            "length cut short"
        );
        assert_eq!(
            Header::decode(&[0x81, 0x85, 1, 2]),
            Ok(None),
            "mask cut short"
        );
        assert_eq!(
            Header::decode(&[0x83, 0x00]),
            Err(FrameError::ReservedOpcode(3))
        );
        assert_eq!(Header::decode(&[0xc1, 0x00]), Err(FrameError::ReservedBits));
        assert_eq!(
            Header::decode(&[0x09, 0x00]),
            Err(FrameError::BadControlFrame),
            "a ping split in two"
        );
        assert_eq!(
            Header::decode(&[0x89, 0x7e, 0x00, 0x7e]),
            Err(FrameError::BadControlFrame),
            "a ping of 126 bytes"
        );
    }

    proptest! {
        #[test]
        fn every_header_reads_back(
            fin in any::<bool>(),
            binary in any::<bool>(),
            mask in proptest::option::of(any::<[u8; 4]>()),
            len in prop_oneof![0_u64..126, 126_u64..=0xffff, 0x1_0000_u64..u64::MAX >> 1],
        ) {
            let opcode = if binary { Opcode::Binary } else { Opcode::Text };
            let header = Header { fin, opcode, mask, len };
            let mut out = [0; 14];
            let bytes = header.encode(&mut out);
            prop_assert_eq!(Header::decode(bytes), Ok(Some((header, bytes.len()))));
        }

        #[test]
        fn masking_twice_gives_the_payload_back(
            mask in any::<[u8; 4]>(),
            payload in proptest::collection::vec(any::<u8>(), 0..64),
        ) {
            let mut masked = payload.clone();
            apply_mask(mask, &mut masked);
            apply_mask(mask, &mut masked);
            prop_assert_eq!(masked, payload);
        }

        #[test]
        fn base64_matches_a_reference(bytes in any::<[u8; 20]>()) {
            let ours = base64(&bytes);
            let theirs = reference_base64(&bytes);
            prop_assert_eq!(&ours[..], theirs.as_bytes());
        }
    }

    /// A slow, obvious base64, bit by bit, to check the fast one against.
    fn reference_base64(bytes: &[u8]) -> std::string::String {
        extern crate std;
        const ALPHABET: &str =
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bits: std::vec::Vec<bool> = bytes
            .iter()
            .flat_map(|byte| (0..8).rev().map(move |i| byte >> i & 1 == 1))
            .collect();
        let mut out: std::string::String = bits
            .chunks(6)
            .map(|six| {
                let value = (0..6).fold(0, |acc, i| {
                    acc << 1 | usize::from(six.get(i) == Some(&true))
                });
                char::from(ALPHABET.as_bytes()[value])
            })
            .collect();
        while !out.len().is_multiple_of(4) {
            out.push('=');
        }
        out
    }
}
