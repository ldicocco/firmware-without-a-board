//! What Chapter 8's programs share: which part of the chip's memory an address
//! belongs to. The ranges come from esp-bootloader-esp-idf's linker scripts
//! (`ld/esp32s3/memory.x`, `ld/esp32s31/memory.x`), the edges of `.data`, `.bss`
//! and the stack from symbols those scripts define, and PSRAM's range from the
//! PSRAM driver at run time.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::fmt;
use core::ops::Range;

/// The parts of memory this chapter's programs report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    /// `.data` and `.bss`: the statics, placed by the linker.
    Statics,
    /// The main stack, from the end of `.bss` to the end of the main RAM.
    Stack,
    /// Internal RAM the bootloader used, free once the application runs.
    Reclaimed,
    /// Other internal RAM, such as code that runs from RAM.
    InternalRam,
    /// RTC fast RAM (S3) or LP SRAM (S31), powered in deep sleep.
    LowPower,
    /// Flash, read through the cache.
    Flash,
    /// External PSRAM, read and written through the cache.
    Psram,
    /// Anything else.
    Elsewhere,
}

impl fmt::Display for Region {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Statics => "internal RAM, statics",
            Self::Stack => "internal RAM, main stack",
            Self::Reclaimed => "internal RAM, reclaimed from the bootloader",
            Self::InternalRam => "internal RAM",
            Self::LowPower => "low-power RAM",
            Self::Flash => "flash",
            Self::Psram => "PSRAM",
            Self::Elsewhere => "elsewhere",
        })
    }
}

/// The chip's fixed regions, most specific first.
#[cfg(feature = "s3")]
const REGIONS: [(Range<usize>, Region); 6] = [
    // `dram2_seg`: from the end of the main RAM, short of the top 8 KiB below the
    // ROM's data, which the second core's start-up uses (esp-bootloader-esp-idf 0.7).
    (0x3fcd_b700..0x3fce_b710, Region::Reclaimed),
    (0x3fc8_8000..0x3fd0_0000, Region::InternalRam),
    (0x4037_0000..0x403e_0000, Region::InternalRam),
    (0x600f_e000..0x6010_0000, Region::LowPower),
    // The data window, where PSRAM is mapped too, after the flash pages in use.
    (0x3c00_0000..0x3e00_0000, Region::Flash),
    (0x4200_0000..0x4400_0000, Region::Flash),
];

/// The chip's fixed regions, most specific first.
#[cfg(feature = "s31")]
const REGIONS: [(Range<usize>, Region); 4] = [
    // `dram2_seg`: the 64 KiB after the main RAM.
    (0x2f06_cfb0..0x2f07_cfb0, Region::Reclaimed),
    (0x2f00_0000..0x2f08_0000, Region::InternalRam),
    (0x2e00_0000..0x2e00_8000, Region::LowPower),
    (0x4000_0000..0x5000_0000, Region::Flash),
];

// Symbols that esp-hal's linker script defines at the edges of sections: their
// addresses are all that is used.
unsafe extern "C" {
    static _data_start: u8;
    static _bss_end: u8;
    static _stack_end: u8;
    static _stack_start: u8;
}

/// Tells which [`Region`] an address belongs to.
#[derive(Clone, Debug, Default)]
pub struct MemoryMap {
    psram: Range<usize>,
}

impl MemoryMap {
    /// A map with PSRAM at `psram`, as the PSRAM driver reports it, or with an
    /// empty range where PSRAM is not used.
    pub const fn new(psram: Range<usize>) -> Self {
        Self { psram }
    }

    // ANCHOR: region_of
    pub fn region_of(&self, address: usize) -> Region {
        let statics = (&raw const _data_start).addr()..(&raw const _bss_end).addr();
        let stack = (&raw const _stack_end).addr()..(&raw const _stack_start).addr();
        if self.psram.contains(&address) {
            Region::Psram
        } else if statics.contains(&address) {
            Region::Statics
        } else if stack.contains(&address) {
            Region::Stack
        } else {
            REGIONS
                .iter()
                .find(|(range, _)| range.contains(&address))
                .map_or(Region::Elsewhere, |&(_, region)| region)
        }
    }
    // ANCHOR_END: region_of

    /// Where `value` is: its address and region, ready to print.
    pub fn place<T: ?Sized>(&self, value: &T) -> Place {
        let address = core::ptr::from_ref(value).addr();
        Place {
            address,
            region: self.region_of(address),
        }
    }
}

/// An address and the region it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub address: usize,
    pub region: Region,
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#010x} ({})", self.address, self.region)
    }
}
