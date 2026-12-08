//! What the firmware keeps across a reset in memory that the reset does not
//! clear: how many times it has started, how many of those starts followed a
//! crash, and a record of the last crash. The memory may hold anything after a
//! power-on, or a half-written block after a reset in the middle of a write, so
//! the words carry a magic number and a checksum, and anything that fails
//! either is read as nothing.

use core::fmt;

use crate::Task;

// ANCHOR: record
/// What ended the last run, as the firmware wrote it down before the reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// A task panicked.
    Panic,
    /// The supervisor found a task silent and stopped feeding the watchdog.
    Stall,
}

/// The crash record: what happened, in which task, in which boot and how long
/// after it began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrashRecord {
    pub cause: Cause,
    /// The silent task, or the last task that started a step before a panic.
    pub task: Option<Task>,
    pub boot: u32,
    pub uptime_ms: u32,
}

/// Everything kept across a reset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// Starts since the last power-on, this one included.
    pub boots: u32,
    /// Starts in a row that followed a crash, without a stable run between.
    pub crashes_in_a_row: u32,
    pub record: Option<CrashRecord>,
}
// ANCHOR_END: record

// ANCHOR: words
/// The block's size in 32-bit words: magic, boots, crashes, the record's
/// cause and task, its boot, its uptime, and the checksum.
pub const WORDS: usize = 7;

/// "LMC1": the Lab Monitor's crash block, layout 1. A new layout gets a new
/// magic number, and an old block then reads as blank.
const MAGIC: u32 = u32::from_le_bytes(*b"LMC1");

impl Memory {
    /// The block as words, its checksum last.
    #[must_use]
    pub fn to_words(&self) -> [u32; WORDS] {
        let (kind, boot, uptime_ms) = match self.record {
            None => (0, 0, 0),
            Some(record) => {
                let cause = match record.cause {
                    Cause::Panic => 1,
                    Cause::Stall => 2,
                };
                let task = record.task.map_or(0, u8::from);
                (cause | u32::from(task) << 8, record.boot, record.uptime_ms)
            }
        };
        let mut words = [
            MAGIC,
            self.boots,
            self.crashes_in_a_row,
            kind,
            boot,
            uptime_ms,
            0,
        ];
        words[WORDS - 1] = crc32(&words[..WORDS - 1]);
        words
    }

    /// The block in `words`, if it is one: the magic number, the checksum, and
    /// values that mean something.
    pub fn from_words(words: &[u32; WORDS]) -> Result<Self, Unreadable> {
        let [
            magic,
            boots,
            crashes_in_a_row,
            kind,
            boot,
            uptime_ms,
            checksum,
        ] = *words;
        if magic != MAGIC {
            return Err(Unreadable::Blank);
        }
        if checksum != crc32(&words[..WORDS - 1]) {
            return Err(Unreadable::Damaged);
        }
        let task = match (kind >> 8) & 0xff {
            0 => None,
            number => Some(
                u8::try_from(number)
                    .ok()
                    .and_then(|number| Task::try_from(number).ok())
                    .ok_or(Unreadable::Damaged)?,
            ),
        };
        let cause = match kind & 0xff {
            0 => None,
            1 => Some(Cause::Panic),
            2 => Some(Cause::Stall),
            _ => return Err(Unreadable::Damaged),
        };
        let record = cause.map(|cause| CrashRecord {
            cause,
            task,
            boot,
            uptime_ms,
        });
        Ok(Self {
            boots,
            crashes_in_a_row,
            record,
        })
    }
}
// ANCHOR_END: words

/// Why a block could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// No block: the magic number is missing, as after a power-on.
    Blank,
    /// A block whose checksum or values are wrong: a write cut short.
    Damaged,
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blank => f.write_str("nothing was kept"),
            Self::Damaged => f.write_str("what was kept is damaged"),
        }
    }
}

impl core::error::Error for Unreadable {}

// ANCHOR: crc
/// CRC-32 (the polynomial of Ethernet and zip) of the words' bytes, least
/// significant byte first. A bit at a time: 24 bytes do not need a table.
fn crc32(words: &[u32]) -> u32 {
    !words
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .fold(!0, |crc, byte| {
            (0..8).fold(crc ^ u32::from(byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1))
            })
        })
}
// ANCHOR_END: crc

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn crashed() -> Memory {
        Memory {
            boots: 4,
            crashes_in_a_row: 2,
            record: Some(CrashRecord {
                cause: Cause::Stall,
                task: Some(Task::Sensors),
                boot: 3,
                uptime_ms: 1250,
            }),
        }
    }

    #[test]
    fn the_checksum_is_crc32() {
        // The values zlib gives for the same bytes: the digits 1 to 8, and 1
        // to 9 with three zero bytes after them.
        let words = [
            u32::from_le_bytes(*b"1234"),
            u32::from_le_bytes(*b"5678"),
            u32::from(b'9'),
        ];
        assert_eq!(crc32(&words), 0x77D5_5834);
        assert_eq!(crc32(&words[..2]), 0x9AE0_DAAF);
    }

    #[test]
    fn a_block_reads_back_as_it_was_written() {
        for memory in [Memory::default(), crashed()] {
            assert_eq!(Memory::from_words(&memory.to_words()), Ok(memory));
        }
    }

    #[test]
    fn zeroed_memory_is_blank() {
        assert_eq!(Memory::from_words(&[0; WORDS]), Err(Unreadable::Blank));
    }

    #[test]
    fn a_word_written_halfway_is_found() {
        let mut words = crashed().to_words();
        words[5] = 0x0000_04e2 | 0xffff_0000;
        assert_eq!(Memory::from_words(&words), Err(Unreadable::Damaged));
    }

    proptest! {
        #[test]
        fn any_flipped_bit_is_found(word in 1..WORDS, bit in 0..32u32) {
            let mut words = crashed().to_words();
            words[word] ^= 1 << bit;
            prop_assert_eq!(Memory::from_words(&words), Err(Unreadable::Damaged));
        }

        #[test]
        fn random_words_never_panic(words in any::<[u32; WORDS]>()) {
            let _ = Memory::from_words(&words);
        }
    }
}
