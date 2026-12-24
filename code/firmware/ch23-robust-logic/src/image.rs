//! An application image, as ESP-IDF's bootloader reads it from an app
//! partition, checked a piece at a time as it arrives over the network:
//!
//! ```text
//! header (24 bytes)  magic 0xE9, segment count, flash settings, entry point,
//!                    chip ID, chip revisions, "SHA-256 appended" flag
//! segments           each an 8-byte header (load address, length) and its
//!                    data; the first segment begins with the app descriptor
//! padding, checksum  zeros up to the last byte of a 16-byte block, which is
//!                    0xEF XOR every byte of the segments' data
//! SHA-256 (32 bytes) of everything before it
//! ```
//!
//! The check needs no buffer for the image: it keeps a running checksum and a
//! running SHA-256, and the 256 bytes of the descriptor.

use core::fmt;

use sha2::{Digest, Sha256};

/// The image header's length.
pub const HEADER_LEN: usize = 24;
/// A segment header's length: load address and length, both `u32`.
const SEGMENT_HEADER_LEN: usize = 8;
/// The SHA-256 digest after the checksum.
pub const DIGEST_LEN: usize = 32;
/// The app descriptor's length, at the start of the first segment's data.
const DESCRIPTOR_LEN: usize = 256;
const IMAGE_MAGIC: u8 = 0xE9;
const DESCRIPTOR_MAGIC: u32 = 0xABCD_5432;
const CHECKSUM_SEED: u8 = 0xEF;
/// ESP-IDF's bootloader takes at most 16 segments.
const MAX_SEGMENTS: u8 = 16;

// ANCHOR: info
/// What an image says about itself: the chip it is for, from its header, and
/// its project and version, from its app descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    pub chip_id: u16,
    pub project: heapless::String<32>,
    pub version: heapless::String<32>,
}

/// An image that passed every check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub info: AppInfo,
    /// Its length with the digest: the bytes to write to the slot.
    pub len: u32,
    pub digest: [u8; DIGEST_LEN],
}
// ANCHOR_END: info

// ANCHOR: error
/// Why an image is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageError {
    /// The first byte is not 0xE9.
    NotAnImage,
    /// More segments than the bootloader takes, or none.
    Segments(u8),
    /// The header does not say that a SHA-256 follows.
    NoDigest,
    /// The first segment does not begin with an app descriptor.
    NoDescriptor,
    /// The checksum byte does not match the segments' data.
    Checksum { expected: u8, found: u8 },
    /// The SHA-256 does not match: a byte changed on the way.
    Digest,
    /// Bytes after the digest.
    TooLong,
    /// The image ended before its digest.
    Truncated,
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnImage => f.write_str("not an application image"),
            Self::Segments(count) => write!(f, "{count} segments"),
            Self::NoDigest => f.write_str("no SHA-256 appended"),
            Self::NoDescriptor => f.write_str("no app descriptor"),
            Self::Checksum { expected, found } => {
                write!(f, "checksum {found:#04x}, expected {expected:#04x}")
            }
            Self::Digest => f.write_str("the SHA-256 does not match"),
            Self::TooLong => f.write_str("bytes after the SHA-256"),
            Self::Truncated => f.write_str("the image ended early"),
        }
    }
}

impl core::error::Error for ImageError {}
// ANCHOR_END: error

/// Where the check is in the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Header,
    SegmentHeader,
    SegmentData {
        left: u32,
    },
    /// The padding and the checksum byte, which is the last of them.
    Tail {
        left: u32,
    },
    Digest,
    Done,
}

// ANCHOR: check
/// Checks an image as its bytes arrive, in pieces of any size.
#[derive(Clone, Debug)]
pub struct ImageCheck {
    stage: Stage,
    /// The header, a segment header or the digest, as it fills.
    gathered: [u8; DIGEST_LEN],
    filled: usize,
    segments_left: u8,
    chip_id: u16,
    /// The first segment's first bytes: the app descriptor.
    descriptor: [u8; DESCRIPTOR_LEN],
    descriptor_filled: usize,
    info: Option<AppInfo>,
    checksum: u8,
    sha: Sha256,
    /// Bytes before the digest.
    len: u32,
    computed: [u8; DIGEST_LEN],
}

impl Default for ImageCheck {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageCheck {
    #[must_use]
    pub fn new() -> Self {
        Self {
            stage: Stage::Header,
            gathered: [0; DIGEST_LEN],
            filled: 0,
            segments_left: 0,
            chip_id: 0,
            descriptor: [0; DESCRIPTOR_LEN],
            descriptor_filled: 0,
            info: None,
            checksum: CHECKSUM_SEED,
            sha: Sha256::new(),
            len: 0,
            computed: [0; DIGEST_LEN],
        }
    }

    /// Checks the next bytes of the image.
    pub fn feed(&mut self, mut bytes: &[u8]) -> Result<(), ImageError> {
        while !bytes.is_empty() {
            let taken = self.step(bytes)?;
            bytes = &bytes[taken..];
        }
        Ok(())
    }

    /// The image's project, version and chip, once its descriptor has
    /// arrived: in the first kilobyte, so a download can stop early.
    #[must_use]
    pub fn info(&self) -> Option<&AppInfo> {
        self.info.as_ref()
    }

    /// Whether the whole image, digest included, has arrived.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.stage == Stage::Done
    }

    /// The verdict, once every byte has been fed.
    pub fn finish(self) -> Result<Checked, ImageError> {
        match (self.stage, self.info) {
            (Stage::Done, Some(info)) => Ok(Checked {
                info,
                // DIGEST_LEN is 32: the cast cannot truncate.
                len: self.len + DIGEST_LEN as u32,
                digest: self.computed,
            }),
            _ => Err(ImageError::Truncated),
        }
    }
    // ANCHOR_END: check

    /// Checks the image at the start of `bytes`, which may go on past its end
    /// (a slot, or a whole flash).
    pub fn check_prefix(bytes: &[u8]) -> Result<Checked, ImageError> {
        let mut check = Self::new();
        let mut rest = bytes;
        while !check.is_done() {
            if rest.is_empty() {
                return Err(ImageError::Truncated);
            }
            let taken = check.step(rest)?;
            rest = &rest[taken..];
        }
        check.finish()
    }

    /// Takes as much of `bytes` as the current stage wants, and moves on.
    fn step(&mut self, bytes: &[u8]) -> Result<usize, ImageError> {
        let taken = match self.stage {
            Stage::Header => self.gather(bytes, HEADER_LEN),
            Stage::SegmentHeader => self.gather(bytes, SEGMENT_HEADER_LEN),
            Stage::Digest => self.gather(bytes, DIGEST_LEN),
            Stage::SegmentData { left } | Stage::Tail { left } => {
                bytes.len().min(usize::try_from(left).unwrap_or(usize::MAX))
            }
            Stage::Done => return Err(ImageError::TooLong),
        };
        let chunk = &bytes[..taken];
        if self.stage != Stage::Digest {
            self.sha.update(chunk);
            self.len += u32::try_from(taken).unwrap_or(u32::MAX);
        }
        self.stage = match self.stage {
            Stage::Header if self.filled == HEADER_LEN => self.header()?,
            Stage::SegmentHeader if self.filled == SEGMENT_HEADER_LEN => {
                self.segment_header()
            }
            Stage::SegmentData { left } => self.segment_data(chunk, left)?,
            Stage::Tail { left } => self.tail(chunk, left)?,
            Stage::Digest if self.filled == DIGEST_LEN => {
                if self.gathered != self.computed {
                    return Err(ImageError::Digest);
                }
                Stage::Done
            }
            stage => stage,
        };
        Ok(taken)
    }

    /// Copies what is still missing of a `len`-byte field from `bytes`.
    fn gather(&mut self, bytes: &[u8], len: usize) -> usize {
        let taken = bytes.len().min(len - self.filled);
        self.gathered[self.filled..self.filled + taken]
            .copy_from_slice(&bytes[..taken]);
        self.filled += taken;
        taken
    }

    fn header(&mut self) -> Result<Stage, ImageError> {
        let header = self.gathered;
        self.filled = 0;
        if header[0] != IMAGE_MAGIC {
            return Err(ImageError::NotAnImage);
        }
        if !(1..=MAX_SEGMENTS).contains(&header[1]) {
            return Err(ImageError::Segments(header[1]));
        }
        if header[23] != 1 {
            return Err(ImageError::NoDigest);
        }
        self.segments_left = header[1];
        self.chip_id = u16::from_le_bytes([header[12], header[13]]);
        Ok(Stage::SegmentHeader)
    }

    fn segment_header(&mut self) -> Stage {
        let [_, _, _, _, a, b, c, d, ..] = self.gathered;
        self.filled = 0;
        self.segments_left -= 1;
        match u32::from_le_bytes([a, b, c, d]) {
            0 => self.after_segment(),
            left => Stage::SegmentData { left },
        }
    }

    fn segment_data(&mut self, chunk: &[u8], left: u32) -> Result<Stage, ImageError> {
        self.checksum = chunk.iter().fold(self.checksum, |sum, byte| sum ^ byte);
        if self.info.is_none() {
            let wanted = (DESCRIPTOR_LEN - self.descriptor_filled).min(chunk.len());
            self.descriptor[self.descriptor_filled..][..wanted]
                .copy_from_slice(&chunk[..wanted]);
            self.descriptor_filled += wanted;
            if self.descriptor_filled == DESCRIPTOR_LEN {
                self.info = Some(self.descriptor()?);
            }
        }
        let left = left - u32::try_from(chunk.len()).unwrap_or(u32::MAX);
        match left {
            0 if self.info.is_none() => Err(ImageError::NoDescriptor),
            0 => Ok(self.after_segment()),
            left => Ok(Stage::SegmentData { left }),
        }
    }

    /// The next segment, or the padding and checksum after the last one: up to
    /// the last byte of a 16-byte block.
    fn after_segment(&self) -> Stage {
        match self.segments_left {
            0 => Stage::Tail {
                left: 16 - self.len % 16,
            },
            _ => Stage::SegmentHeader,
        }
    }

    fn tail(&mut self, chunk: &[u8], left: u32) -> Result<Stage, ImageError> {
        let left = left - u32::try_from(chunk.len()).unwrap_or(u32::MAX);
        match (left, chunk.last()) {
            (0, Some(&found)) if found != self.checksum => Err(ImageError::Checksum {
                expected: self.checksum,
                found,
            }),
            (0, _) => {
                self.computed = core::mem::take(&mut self.sha).finalize().into();
                Ok(Stage::Digest)
            }
            (left, _) => Ok(Stage::Tail { left }),
        }
    }

    /// The app descriptor: its magic number, then the version and the
    /// project's name, each a C string in 32 bytes.
    fn descriptor(&self) -> Result<AppInfo, ImageError> {
        let d = &self.descriptor;
        if u32::from_le_bytes([d[0], d[1], d[2], d[3]]) != DESCRIPTOR_MAGIC {
            return Err(ImageError::NoDescriptor);
        }
        Ok(AppInfo {
            chip_id: self.chip_id,
            version: c_string(&d[16..48]),
            project: c_string(&d[48..80]),
        })
    }
}

/// The text before the first zero byte, as far as it is UTF-8.
fn c_string(bytes: &[u8]) -> heapless::String<32> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let text = match core::str::from_utf8(&bytes[..end]) {
        Ok(text) => text,
        Err(error) => core::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or(""),
    };
    let mut string = heapless::String::new();
    // At most 32 bytes from a 32-byte field: it always fits.
    let _ = string.push_str(text);
    string
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::vec::Vec;

    /// An image as espflash writes one: a descriptor segment, a code segment,
    /// padding, checksum and SHA-256.
    pub(crate) fn image(version: &str, chip_id: u16) -> Vec<u8> {
        let mut descriptor = [0u8; DESCRIPTOR_LEN];
        descriptor[..4].copy_from_slice(&DESCRIPTOR_MAGIC.to_le_bytes());
        descriptor[16..16 + version.len()].copy_from_slice(version.as_bytes());
        descriptor[48..59].copy_from_slice(b"ch23-robust");
        let code: Vec<u8> = (0..1000u32)
            .map(|n| u8::try_from(n * 7 % 251).expect("below 251"))
            .collect();

        let mut bytes = std::vec![0u8; HEADER_LEN];
        bytes[0] = IMAGE_MAGIC;
        bytes[1] = 2;
        bytes[12..14].copy_from_slice(&chip_id.to_le_bytes());
        bytes[23] = 1;
        let mut checksum = CHECKSUM_SEED;
        for (address, data) in [(0x3c00_0020u32, &descriptor[..]), (0x4200_0020, &code)]
        {
            bytes.extend_from_slice(&address.to_le_bytes());
            bytes.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
            bytes.extend_from_slice(data);
            checksum = data.iter().fold(checksum, |sum, byte| sum ^ byte);
        }
        bytes.resize(bytes.len() + 15 - bytes.len() % 16, 0);
        bytes.push(checksum);
        let digest = Sha256::digest(&bytes);
        bytes.extend_from_slice(&digest);
        bytes
    }

    #[test]
    fn a_good_image_passes_in_pieces_of_any_size() {
        let bytes = image("2.0.0", 9);
        for piece in [1, 7, 24, 100, 4096] {
            let mut check = ImageCheck::new();
            for chunk in bytes.chunks(piece) {
                check.feed(chunk).unwrap();
            }
            let checked = check.finish().unwrap();
            assert_eq!(usize::try_from(checked.len), Ok(bytes.len()));
            assert_eq!(checked.info.version, "2.0.0");
            assert_eq!(checked.info.project, "ch23-robust");
            assert_eq!(checked.info.chip_id, 9);
        }
    }

    #[test]
    fn the_descriptor_is_known_after_the_first_kilobyte() {
        let bytes = image("2.0.0", 32);
        let mut check = ImageCheck::new();
        check.feed(&bytes[..300]).unwrap();
        assert_eq!(check.info().map(|info| info.chip_id), Some(32));
    }

    #[test]
    fn a_prefix_of_a_longer_flash_is_measured() {
        let mut bytes = image("1.0.0", 9);
        let len = bytes.len();
        bytes.resize(len + 5000, 0xff);
        let checked = ImageCheck::check_prefix(&bytes).unwrap();
        assert_eq!(usize::try_from(checked.len), Ok(len));
    }

    #[test]
    fn damage_is_found() {
        let good = image("2.0.0", 9);
        let mut not_image = good.clone();
        not_image[0] = 0x7f;
        let mut no_digest = good.clone();
        no_digest[23] = 0;
        let mut code = good.clone();
        code[600] ^= 0x10;
        let mut digest = good.clone();
        *digest.last_mut().unwrap() ^= 1;
        let cases = [
            (not_image, ImageError::NotAnImage),
            (no_digest, ImageError::NoDigest),
            (digest, ImageError::Digest),
        ];
        for (bytes, error) in cases {
            let mut check = ImageCheck::new();
            assert_eq!(check.feed(&bytes), Err(error));
        }
        // A changed byte in a segment fails the checksum first.
        let mut check = ImageCheck::new();
        assert!(matches!(
            check.feed(&code),
            Err(ImageError::Checksum { .. })
        ));
    }

    #[test]
    fn a_short_or_long_image_is_refused() {
        let bytes = image("2.0.0", 9);
        let mut check = ImageCheck::new();
        check.feed(&bytes[..bytes.len() - 1]).unwrap();
        assert_eq!(check.finish(), Err(ImageError::Truncated));
        let mut check = ImageCheck::new();
        assert_eq!(
            check.feed(&[bytes.as_slice(), &[0]].concat()),
            Err(ImageError::TooLong)
        );
    }

    proptest! {
        #[test]
        fn any_changed_byte_is_refused(at in 0usize..1360, bit in 0..8u32) {
            let mut bytes = image("2.0.0", 9);
            let at = at % bytes.len();
            bytes[at] ^= 1 << bit;
            let mut check = ImageCheck::new();
            let fed = check.feed(&bytes);
            prop_assert!(fed.is_err() || check.finish().is_err());
        }
    }
}
