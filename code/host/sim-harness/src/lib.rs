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

mod air;
mod board;
mod chip;
mod device;
mod error;
mod firmware;
pub mod golden;
mod lan;
pub mod paths;
mod sim;
mod storage;
mod tls;
pub mod touch;

pub use air::{Air, Collector, Network};
pub use board::{Board, Memory, UnknownBoard};
pub use chip::{Chip, UnknownChip};
pub use device::SharedDevice;
pub use error::SimError;
/// The trait every I²C device model implements (esp32sim's `esp-periph`), for models
/// a test writes itself.
pub use esp_periph::i2c::I2cDevice;
/// esp32sim's device models (`PointerThermometer` for the TMP102, `Aht20`, `Bmp280`
/// and others), to give a test its own with [`SharedDevice`].
pub use esp_soc::devices;
pub use firmware::Firmware;
pub use lab_broker::{Broker, Message};
pub use lan::{HttpFiles, HttpRequest, HttpResponse, Lan, Peer};
pub use sim::{Audio, Frame, Sim, SimBuilder};
pub use storage::{FlashImage, SdCard};
pub use tls::TlsServer;
pub use touch::{Contact, TouchScript};
