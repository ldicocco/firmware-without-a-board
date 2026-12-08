//! The two chips of the book, and what each needs to build and boot.

use std::fmt;
use std::str::FromStr;

/// A chip the book's firmware runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chip {
    /// The ESP32-S3: two Xtensa LX7 cores at 240 MHz.
    S3,
    /// The ESP32-S31: two RISC-V harts at 320 MHz.
    S31,
}

impl Chip {
    /// Both chips, the S3 first.
    pub const ALL: [Chip; 2] = [Chip::S3, Chip::S31];

    /// The name `tools/fw.py`, the firmware's Cargo feature and the golden files use.
    pub const fn name(self) -> &'static str {
        match self {
            Chip::S3 => "s3",
            Chip::S31 => "s31",
        }
    }

    /// The toolchain that builds the chip's firmware (plan, decision 12). It also names
    /// the firmware's target directory, `code/firmware/target/<toolchain>`.
    pub const fn toolchain(self) -> &'static str {
        match self {
            Chip::S3 => "esp-1.98",
            Chip::S31 => "stable",
        }
    }

    /// The firmware's target triple.
    pub const fn target(self) -> &'static str {
        match self {
            Chip::S3 => "xtensa-esp32s3-none-elf",
            Chip::S31 => "riscv32imafc-unknown-none-elf",
        }
    }

    /// Where the second-stage bootloader starts in flash, as the ROM looks for it.
    pub const fn bootloader_offset(self) -> usize {
        match self {
            Chip::S3 => 0x0,
            Chip::S31 => 0x2000,
        }
    }

    /// The file name of the chip's mask ROM, as esp-rom-elfs ships it.
    pub const fn rom_file(self) -> &'static str {
        match self {
            Chip::S3 => "esp32s3_rev0_rom.elf",
            Chip::S31 => "esp32s31_rev0_rom.elf",
        }
    }
}

impl fmt::Display for Chip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The text was not `s3` or `s31`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownChip(pub String);

impl fmt::Display for UnknownChip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown chip {:?} (s3 or s31)", self.0)
    }
}

impl std::error::Error for UnknownChip {}

impl FromStr for Chip {
    type Err = UnknownChip;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Chip::ALL
            .into_iter()
            .find(|chip| chip.name().eq_ignore_ascii_case(s))
            .ok_or_else(|| UnknownChip(s.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for chip in Chip::ALL {
            assert_eq!(chip.name().parse(), Ok(chip));
            assert_eq!(chip.to_string(), chip.name());
        }
        assert_eq!("S31".parse(), Ok(Chip::S31));
        assert!("c3".parse::<Chip>().is_err());
    }
}
