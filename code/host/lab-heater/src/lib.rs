//! A heater block, its temperature probe and its thermal cutout, and a bench
//! computer on a serial line, as a board in another process (*Firmware Without
//! a Board*, Chapter 24).
//!
//! esp32sim's `--board socket:PATH` hands the chip's UARTs and GPIOs to a
//! program that listens on a socket, over a small protocol of JSON lines in
//! which every time is emulated time. This crate is such a program: the probe,
//! a TMP05, sends the block's temperature as the ratio of a pulse's high and
//! low times on GPIO 18; the chip switches the heater on GPIO 5; the cutout
//! holds GPIO 6 low until the block overheats; and the bench computer sends
//! commands to UART1's RX on GPIO 21 and keeps the chip's answers. The block
//! itself is a thermal model that runs in emulated time, so a run repeats
//! exactly.
//!
//! The binary serves one run on a Unix socket; a test serves one from a thread
//! with [`serve`]:
//!
//! ```no_run
//! use std::io::BufReader;
//! use std::os::unix::net::UnixListener;
//! use lab_heater::{Fault, Rig, serve};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let listener = UnixListener::bind("/tmp/heater.sock")?;
//! let (stream, _) = listener.accept()?;
//! let mut rig = Rig::new(Fault::None);
//! serve(BufReader::new(stream.try_clone()?), stream, &mut rig)?;
//! println!("{} readings", rig.summary().readings);
//! # Ok(())
//! # }
//! ```

mod block;
mod peer;

pub use block::{
    AMBIENT, Block, CUTOUT, Fault, HEAT_CAPACITY, HEATER_WATTS, LOSS, PROBE_LAG,
    SILENCE, STEP,
};
pub use peer::{
    BENCH, FIRST_PERIOD, LOW_TIME, PeerError, Rig, Summary, TERMINAL_PORT, VERSION,
    high_time, serve,
};
