//! The board around the chip: none, one of esp32sim's, or `custom` with devices on its
//! buses.

/// What is wired to the chip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Board {
    /// A bare chip with its flash: the console and nothing else (`--board none`).
    #[default]
    None,
    /// One of esp32sim's boards by its CLI name: `atech14`, `waveshare-lcd4b`,
    /// `waveshare-amoled18-v2`, `waveshare-cam`, `stopwatch` on the S3; `mosaico` on
    /// the S31 (Appendix E).
    Named(String),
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
    /// esp32sim's board called `name`.
    pub fn named(name: impl Into<String>) -> Self {
        Board::Named(name.into())
    }

    /// The `custom` board with `devices` in `--device` syntax.
    pub fn custom<I, D>(devices: I) -> Self
    where
        I: IntoIterator<Item = D>,
        D: Into<String>,
    {
        Board::Custom(devices.into_iter().map(Into::into).collect())
    }

    /// The name esp32sim knows the board by.
    pub fn name(&self) -> &str {
        match self {
            Board::None => "none",
            Board::Named(name) => name,
            Board::Custom(_) => "custom",
        }
    }

    /// The memory the board needs: 4 MiB of flash, the size of the image that `espflash
    /// save-image --merge` writes, unless the board has more (esp32sim's
    /// `docs/boards.md`: the Waveshare boards and the StopWatch need 16 MiB of flash
    /// and 8 MiB of PSRAM, and the Mosaico has 16 MiB of flash).
    pub fn memory(&self) -> Memory {
        match self.name() {
            "waveshare-lcd4b"
            | "lcd4b"
            | "waveshare-amoled18-v2"
            | "amoled18-v2"
            | "waveshare-cam"
            | "waveshare"
            | "stopwatch"
            | "m5stack-stopwatch" => Memory {
                flash_mb: 16,
                psram_mb: Some(8),
            },
            "mosaico" | "esp-mosaico" => Memory {
                flash_mb: 16,
                psram_mb: None,
            },
            _ => Memory {
                flash_mb: 4,
                psram_mb: None,
            },
        }
    }

    /// Whether this is the Mosaico, whose flash part the S31 is told about.
    pub(crate) fn is_mosaico(&self) -> bool {
        matches!(self.name(), "mosaico" | "esp-mosaico")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_follows_the_board() {
        assert_eq!(Board::None.memory().flash_mb, 4);
        assert_eq!(Board::named("mosaico").memory().flash_mb, 16);
        assert_eq!(Board::named("waveshare-lcd4b").memory().psram_mb, Some(8));
        assert_eq!(Board::custom(["0:0x48:tmp102"]).name(), "custom");
    }
}
