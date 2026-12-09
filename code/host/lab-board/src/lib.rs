//! The Lab Monitor's board model for esp32sim (*Firmware Without a Board*,
//! Chapter 24).
//!
//! The Lab Monitor is a sensor board plugged into one of two boards: Waveshare's
//! ESP32-S3-Touch-LCD-4B, or Espressif's ESP-Mosaico with an ESP32-S31. esp32sim
//! models both boards, but neither has the sensors. [`LabBoard`] is the board
//! the product will have: esp32sim's own model of the carrier, which keeps its
//! panel, touch, codecs and everything else, with the sensor board's five
//! parts added to its I²C bus, at the addresses the shared wiring
//! (`ch24_board_models_logic::wiring`) gives them.
//!
//! The crate also has a smaller board of the chapter's, [`ThermocoupleBoard`]:
//! a bare module with a MAX31855 on SPI2, which a test reaches through
//! [`Thermocouple`].
//!
//! What the sensors measure comes from an [`Environment`]: conditions that
//! change with emulated time, so a run repeats exactly. A test can also hold
//! the sensor models through [`Sensors`] and look at them or change them.
//!
//! ```no_run
//! use std::time::Duration;
//! use lab_board::{Conditions, Environment, LabBoard};
//! use sim_harness::{Chip, Firmware, Sim};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let warming = Environment::steady(Conditions::default())
//!     .then(Duration::from_secs(6), |lab| Conditions { air: 30.0, ..lab });
//! let firmware = Firmware::build(Chip::S3, "ch24-board-models", "ch24_lab_sensors")?;
//! let board = LabBoard::new(Chip::S3)?.with_environment(warming);
//! let mut sim = Sim::builder(&firmware)
//!     .board(board.base())
//!     .board_model(board)
//!     .boot()?;
//! sim.run_until_console("ch24_lab_sensors: done", Duration::from_secs(20))?;
//! # Ok(())
//! # }
//! ```

mod board;
mod environment;
mod sensors;
mod thermocouple;

pub use board::{LabBoard, LabBoardError};
pub use environment::{Conditions, Environment};
pub use sensors::Sensors;
pub use thermocouple::{Thermocouple, ThermocoupleBoard};
