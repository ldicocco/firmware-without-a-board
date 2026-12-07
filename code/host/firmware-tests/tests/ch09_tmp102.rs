//! Chapter 9's `ch09_tmp102` against a thermometer the test controls: the same
//! program as on the command line, where the model always measures 25 °C, now
//! reading a cold part.

use std::time::Duration;

use firmware_tests::{TMP102_ADDRESS, TMP102_BUS, tmp102};
use sim_harness::{Chip, Firmware, Sim, SimError};

// ANCHOR: cold
#[test]
fn reads_a_cold_thermometer() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch09-i2c-drivers", "ch09_tmp102")?;
    let tmp102 = tmp102();
    // Below zero, and a whole number of sixteenths, so the reading is exact.
    tmp102.borrow_mut().set_temperature(-12.3125);
    let mut sim = Sim::builder(&firmware)
        .i2c_device(TMP102_BUS, TMP102_ADDRESS, &tmp102)
        .boot()?;
    sim.run_until_console("ch09_tmp102: done", Duration::from_secs(5))?;

    let lines = sim.program_lines();
    let has = |wanted: &str| lines.iter().any(|line| line == wanted);
    let readings = lines
        .iter()
        .filter(|line| *line == "temperature: -12.3125 °C")
        .count();
    assert_eq!(readings, 4, "{lines:#?}");
    // Below both windows of limits, so the alert stays off; the one-shot agrees.
    assert!(
        has("limits 20.0000 °C and 24.0000 °C: alert false"),
        "{lines:#?}"
    );
    assert!(
        has("limits 26.0000 °C and 30.0000 °C: alert false"),
        "{lines:#?}"
    );
    assert!(has("one-shot: -12.3125 °C"), "{lines:#?}");
    Ok(())
}
// ANCHOR_END: cold
