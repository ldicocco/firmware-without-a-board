//! The book's harness for emulated tests: esp32sim as a library, driven from `#[test]`s
//! (*Firmware Without a Board*, Chapter 10).
//!
//! A test builds a firmware program for a chip, boots the image the chip would boot
//! from flash, runs it for emulated time, waits for console lines, looks at the
//! display, and compares the console with a golden file:
//!
//! ```no_run
//! use std::time::Duration;
//! use sim_harness::{Board, Chip, Firmware, Sim, golden};
//!
//! # fn main() -> Result<(), sim_harness::SimError> {
//! for chip in Chip::ALL {
//!     let firmware = Firmware::build(chip, "ch01-hello", "ch01_hello")?;
//!     let mut sim = Sim::boot(&firmware, Board::None)?;
//!     sim.run_until_console("ch01_hello: done", Duration::from_secs(5))?;
//!     let golden = golden::firmware_file("ch01-hello", "ch01_hello", chip);
//!     golden::check(&golden, &sim.program_lines())?;
//! }
//! # Ok(())
//! # }
//! ```
//!
//! Nothing here reads the host's clock or its random numbers, so a run repeats exactly.

mod board;
mod chip;
mod error;
mod firmware;
pub mod golden;
pub mod paths;
mod sim;

pub use board::{Board, Memory, UnknownBoard};
pub use chip::{Chip, UnknownChip};
pub use error::SimError;
pub use firmware::Firmware;
pub use sim::{Frame, Sim, SimBuilder};
