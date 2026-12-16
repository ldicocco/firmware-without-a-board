//! The emulated tests of the book's firmware (*Firmware Without a Board*, Chapter 10).
//! Each file in `tests/` boots one chapter's programs in esp32sim through
//! `sim-harness`, drives them, and checks what they print. This library holds what
//! the files share.
//!
//! `cargo test -p firmware-tests` builds every program it needs first, through
//! `tools/fw.py`; the S3's builds need the Xtensa GCC on PATH
//! (`. ~/export-esp-1.100.sh`, or `. ~/export-esp.sh` if espup wrote its default
//! file; Appendix A).

use std::path::{Path, PathBuf};
use std::time::Duration;

use sim_harness::devices::PointerThermometer;
use sim_harness::{Chip, SharedDevice, Sim};

/// Generous room for a line that is due: a test that waits too long only fails late,
/// and the emulated time costs little when nothing happens.
pub const SOON: Duration = Duration::from_secs(2);

/// The golden file of a scenario of these tests, in `firmware-tests/golden/`, one
/// per chip. (A program's own run, without a test driving it, has its golden file
/// beside the program, where `tools/run_examples.py` checks it.)
pub fn golden_file(scenario: &str, chip: Chip) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("golden")
        .join(format!("{scenario}-{chip}.txt"))
}

/// A TMP102 for the test to hold, measuring 25 °C as the part does on a bench.
pub fn tmp102() -> SharedDevice<PointerThermometer> {
    SharedDevice::new(PointerThermometer::tmp102())
}

/// The I²C bus and address of the book's TMP102: I2C0, ADD0 to ground.
pub const TMP102_BUS: u8 = 0;
pub const TMP102_ADDRESS: u8 = 0x48;

/// The frequency of a clean tone in `samples`, taken at `rate_hz`: whole periods
/// between its first and last rising zero crossing, over the time between them
/// (Chapter 13). 0 without a rising crossing.
pub fn frequency(samples: &[i16], rate_hz: u32) -> u32 {
    let rising: Vec<usize> = samples
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0 && pair[1] >= 0)
        .map(|(i, _)| i)
        .collect();
    let (Some(first), Some(last)) = (rising.first(), rising.last()) else {
        return 0;
    };
    let periods = u64::try_from(rising.len() - 1).expect("a short tone");
    let span = u64::try_from(last - first).expect("a short tone").max(1);
    u32::try_from((periods * u64::from(rate_hz) + span / 2) / span).expect("audible")
}

/// Asserts that the program's console has lines starting with each of `lines`, in
/// this order (other lines may come between them).
pub fn assert_in_order(sim: &Sim, lines: &[&str]) {
    let console = sim.program_lines();
    let mut rest = console.iter();
    for line in lines {
        assert!(
            rest.any(|printed| printed.starts_with(line)),
            "{}: {line:?} missing, or out of order, in\n{console:#?}",
            sim.chip()
        );
    }
}
