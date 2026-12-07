//! Chapter 6's pipeline on both chips: the alarm the heater profile raises and
//! clears, the golden file `tools/run_examples.py` checks, and the same lines on the
//! two chips.

use std::time::Duration;

use sim_harness::{Board, Chip, Firmware, Sim, SimError, golden};

// ANCHOR: pipeline
#[test]
fn the_pipeline_raises_and_clears_one_alarm() -> Result<(), SimError> {
    let mut runs = Vec::new();
    for chip in Chip::ALL {
        let firmware =
            Firmware::build(chip, "ch06-sensor-pipeline", "ch06_sensor_pipeline")?;
        let mut sim = Sim::boot(&firmware, Board::None)?;

        sim.run_until_console(
            "reporter: alarm raised at 28.11 °C (sampled at 3400 ms)",
            Duration::from_secs(5),
        )?;
        sim.run_until_console(
            "reporter: alarm cleared at 26.91 °C (sampled at 6200 ms)",
            Duration::from_secs(4),
        )?;
        sim.run_until_console("ch06_sensor_pipeline: done", Duration::from_secs(4))?;

        let lines = sim.program_lines();
        golden::check(
            &golden::firmware_file(
                "ch06-sensor-pipeline",
                "ch06_sensor_pipeline",
                chip,
            ),
            &lines,
        )?;
        runs.push(lines);
    }
    // Every line but the first, which names the chip, is the same on both.
    assert_eq!(runs[0][1..], runs[1][1..]);
    Ok(())
}
// ANCHOR_END: pipeline
