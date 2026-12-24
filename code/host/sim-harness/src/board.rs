//! The board around the chip: none, one of esp32sim's, or `custom` with devices on its
//! buses.

use std::fmt;
use std::str::FromStr;

use crate::Chip;

/// What is wired to the chip: esp32sim's boards in the release the book pins
/// (Appendix E).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Board {
    /// A bare chip with its flash: the console and nothing else (`--board none`).
    #[default]
    None,
    /// The S3's ATECH14 kit: buttons, an encoder, WS2812 LEDs, a buzzer.
    Atech14,
    /// The S3's Waveshare 4-inch board: a 480×480 RGB panel with touch.
    WaveshareLcd4b,
    /// The S3's Waveshare 1.8-inch AMOLED board, version 2, with an IMU.
    WaveshareAmoled18V2,
    /// The S3's Waveshare 1.75-inch round AMOLED board, whose touch controller
    /// reports two fingers (Chapter 15).
    WaveshareAmoled175,
    /// The S3's Waveshare camera board.
    WaveshareCam,
    /// The S3's M5Stack StopWatch.
    StopWatch,
    /// The S31's ESP-Mosaico: a QSPI panel with touch, IMU, magnetometer and battery
    /// gauge.
    Mosaico,
    /// esp32sim's `custom` board with these devices, each in `--device` syntax, such as
    /// `0:0x48:tmp102` (I²C bus 0, address 0x48). The CLI offers it on the S3; on the
    /// S31 it is built through the library only (plan, trial T2).
    Custom(Vec<String>),
}

/// Flash and PSRAM sizes, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    pub flash_mb: usize,
    /// `None` keeps the chip's default (2 MiB on the S3; the S31 takes PSRAM from its
    /// board inputs).
    pub psram_mb: Option<usize>,
}

impl Board {
    /// The boards that have a name of their own, for parsing.
    const NAMED: [Board; 8] = [
        Board::None,
        Board::Atech14,
        Board::WaveshareLcd4b,
        Board::WaveshareAmoled18V2,
        Board::WaveshareAmoled175,
        Board::WaveshareCam,
        Board::StopWatch,
        Board::Mosaico,
    ];

    /// The `custom` board with `devices` in `--device` syntax.
    pub fn custom<I, D>(devices: I) -> Self
    where
        I: IntoIterator<Item = D>,
        D: Into<String>,
    {
        Board::Custom(devices.into_iter().map(Into::into).collect())
    }

    /// The name esp32sim knows the board by.
    pub const fn name(&self) -> &'static str {
        match self {
            Board::None => "none",
            Board::Atech14 => "atech14",
            Board::WaveshareLcd4b => "waveshare-lcd4b",
            Board::WaveshareAmoled18V2 => "waveshare-amoled18-v2",
            Board::WaveshareAmoled175 => "waveshare-amoled175",
            Board::WaveshareCam => "waveshare-cam",
            Board::StopWatch => "stopwatch",
            Board::Mosaico => "mosaico",
            Board::Custom(_) => "custom",
        }
    }

    /// Whether esp32sim has this board for `chip`.
    pub const fn fits(&self, chip: Chip) -> bool {
        match self {
            Board::None | Board::Custom(_) => true,
            Board::Mosaico => matches!(chip, Chip::S31),
            Board::Atech14
            | Board::WaveshareLcd4b
            | Board::WaveshareAmoled18V2
            | Board::WaveshareAmoled175
            | Board::WaveshareCam
            | Board::StopWatch => matches!(chip, Chip::S3),
        }
    }

    /// The memory the board needs: 4 MiB of flash, the size of the image that `espflash
    /// save-image --merge` writes, unless the board has more (esp32sim's
    /// `docs/boards.md`: the Waveshare boards and the StopWatch need 16 MiB of flash
    /// and 8 MiB of PSRAM, and the Mosaico has 16 MiB of flash).
    pub const fn memory(&self) -> Memory {
        match self {
            Board::WaveshareLcd4b
            | Board::WaveshareAmoled18V2
            | Board::WaveshareAmoled175
            | Board::WaveshareCam
            | Board::StopWatch => Memory {
                flash_mb: 16,
                psram_mb: Some(8),
            },
            Board::Mosaico => Memory {
                flash_mb: 16,
                psram_mb: None,
            },
            Board::None | Board::Atech14 | Board::Custom(_) => Memory {
                flash_mb: 4,
                psram_mb: None,
            },
        }
    }
}

impl fmt::Display for Board {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The text names no board of esp32sim's (or names `custom`, which needs its devices:
/// [`Board::custom`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownBoard(pub String);

impl fmt::Display for UnknownBoard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown board {:?} (Appendix E lists them)", self.0)
    }
}

impl std::error::Error for UnknownBoard {}

impl FromStr for Board {
    type Err = UnknownBoard;

    /// Parses a board's name as esp32sim's `--board` takes it, aliases included.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let name = match s {
            "bare" => "none",
            "atech" => "atech14",
            "lcd4b" => "waveshare-lcd4b",
            "amoled18-v2" => "waveshare-amoled18-v2",
            "amoled175" => "waveshare-amoled175",
            "waveshare" => "waveshare-cam",
            "m5stack-stopwatch" => "stopwatch",
            "esp-mosaico" => "mosaico",
            other => other,
        };
        Board::NAMED
            .into_iter()
            .find(|board| board.name() == name)
            .ok_or_else(|| UnknownBoard(s.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for board in Board::NAMED {
            assert_eq!(board.name().parse(), Ok(board.clone()));
        }
        assert_eq!("esp-mosaico".parse(), Ok(Board::Mosaico));
        assert!("custom".parse::<Board>().is_err());
    }

    #[test]
    fn memory_and_chip_follow_the_board() {
        assert_eq!(Board::None.memory().flash_mb, 4);
        assert_eq!(Board::Mosaico.memory().flash_mb, 16);
        assert_eq!(Board::WaveshareLcd4b.memory().psram_mb, Some(8));
        assert!(Board::Mosaico.fits(Chip::S31) && !Board::Mosaico.fits(Chip::S3));
        assert!(Board::custom(["0:0x48:tmp102"]).fits(Chip::S3));
    }
}
