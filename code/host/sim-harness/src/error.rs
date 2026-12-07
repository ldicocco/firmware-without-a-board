//! What can go wrong between a test and an emulated chip.

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use crate::Chip;

/// How many of the console's last lines an error shows.
const TAIL_LINES: usize = 12;

/// An error of the harness. Those that happen during a run carry the end of the
/// console, which is where the reason usually is.
///
/// Its `Debug` shows the same text as its `Display`: a `#[test]` that returns
/// `Result<(), SimError>` prints a failure with `Debug`, and the message is the part
/// worth reading.
pub enum SimError {
    /// A file could not be read or written.
    Io { path: PathBuf, source: io::Error },
    /// Neither `.tools/roms` nor `ESP32SIM_ROM_DIR` holds the mask ROMs.
    NoRoms { looked_in: PathBuf },
    /// `tools/fw.py` failed to build or image the firmware.
    Build { command: String, output: String },
    /// esp32sim refused the ROM, the image or the board.
    Setup(String),
    /// The chip stopped in a way a run does not come back from: an exception it could
    /// not handle, an unimplemented instruction, a panic that halted it.
    Stopped {
        chip: Chip,
        at: Duration,
        reason: String,
        console: String,
    },
    /// The console did not print the text before the time ran out.
    NotPrinted {
        chip: Chip,
        text: String,
        at: Duration,
        console: String,
    },
    /// The board has no display.
    NoDisplay,
    /// The board has no addressable LEDs.
    NoLeds,
    /// The console does not hold the golden file's lines in order.
    Golden {
        file: PathBuf,
        missing: String,
        console: String,
    },
}

impl SimError {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Self {
        let path = path.into();
        move |source| SimError::Io { path, source }
    }
}

/// The last lines of `console`, for an error message.
pub(crate) fn tail(console: &str) -> String {
    let lines: Vec<&str> = console.lines().collect();
    lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
}

impl fmt::Display for SimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SimError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            SimError::NoRoms { looked_in } => write!(
                f,
                "no mask ROMs in {} or ESP32SIM_ROM_DIR (Appendix A installs them)",
                looked_in.display()
            ),
            SimError::Build { command, output } => {
                write!(f, "`{command}` failed:\n{output}")
            }
            SimError::Setup(message) => write!(f, "esp32sim: {message}"),
            SimError::Stopped {
                chip,
                at,
                reason,
                console,
            } => write!(
                f,
                "the {chip} stopped at {:.3} s: {reason}\n\
                 console, last lines:\n{console}",
                at.as_secs_f64()
            ),
            SimError::NotPrinted {
                chip,
                text,
                at,
                console,
            } => write!(
                f,
                "the {chip} did not print {text:?} by {:.3} s\n\
                 console, last lines:\n{console}",
                at.as_secs_f64()
            ),
            SimError::NoDisplay => f.write_str("this board has no display"),
            SimError::NoLeds => f.write_str("this board has no addressable LEDs"),
            SimError::Golden {
                file,
                missing,
                console,
            } => write!(
                f,
                "{}: the line {missing:?} is missing or out of order \
                 (SIM_BLESS=1 rewrites the file)\nconsole, last lines:\n{console}",
                file.display()
            ),
        }
    }
}

impl fmt::Debug for SimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for SimError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SimError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
