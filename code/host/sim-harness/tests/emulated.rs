//! The first emulated tests: Chapter 1's program and Trial T1's Embassy program on both
//! chips, compared with the golden files `tools/run_examples.py` checks, so that the
//! harness and the command line are seen to agree.
//!
//! They build the firmware first (`tools/fw.py ... image`); the S3's build needs the
//! Xtensa GCC on PATH (`. ~/export-esp-1.100.sh`, or `. ~/export-esp.sh` if espup
//! wrote its default file; Appendix A).

use std::time::Duration;

use sim_harness::{Board, Chip, Firmware, Sim, SimError, golden};

// ANCHOR: run_to_done
/// Boots `bin` on `chip`, waits for `done`, and checks the run against the program's
/// golden file. Returns the simulator for further checks.
fn run_to_done(
    chip: Chip,
    crate_dir: &str,
    package: &str,
    bin: &str,
    done: &str,
) -> Result<Sim, SimError> {
    let firmware = Firmware::build(chip, package, bin)?;
    let mut sim = Sim::boot(&firmware, Board::None)?;
    sim.run_until_console(done, Duration::from_secs(5))?;
    golden::check(
        &golden::firmware_file(crate_dir, bin, chip),
        &sim.program_lines(),
    )?;
    Ok(sim)
}
// ANCHOR_END: run_to_done

#[test]
fn ch01_hello_counts_three_steps() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let sim = run_to_done(
            chip,
            "ch01-hello",
            "ch01-hello",
            "ch01_hello",
            "ch01_hello: done",
        )?;
        // Three half-second steps after boot: the run ends a little after 1.5 s.
        let at = sim.now();
        assert!(
            (Duration::from_millis(1500)..Duration::from_millis(1600)).contains(&at),
            "{chip}: done at {at:?}"
        );
        assert_eq!(sim.reboots(), 0, "{chip}: the chip reset");
    }
    Ok(())
}

#[test]
fn t1_embassy_ticks_on_both_chips() -> Result<(), SimError> {
    for chip in Chip::ALL {
        run_to_done(
            chip,
            "trials/t1-embassy",
            "t1-embassy",
            "t1_embassy",
            "t1: done",
        )?;
    }
    Ok(())
}

#[test]
fn waits_for_one_line_after_another() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S31, "ch01-hello", "ch01_hello")?;
    let mut sim = Sim::boot(&firmware, Board::None)?;
    let mut times = Vec::new();
    for step in 1..=3 {
        times.push(
            sim.run_until_console(&format!("step {step} at"), Duration::from_secs(2))?,
        );
    }
    // Each step comes about half a second after the one before.
    for pair in times.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(
            (Duration::from_millis(490)..Duration::from_millis(510)).contains(&gap),
            "{gap:?}"
        );
    }
    // The program prints nothing after "done": waiting for more runs out of time.
    sim.run_until_console("ch01_hello: done", Duration::from_secs(1))?;
    let late = sim.run_until_console("step 4", Duration::from_millis(300));
    assert!(matches!(late, Err(SimError::NotPrinted { .. })), "{late:?}");
    Ok(())
}

#[test]
fn a_run_repeats_exactly() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch01-hello", "ch01_hello")?;
    let run = || -> Result<(Duration, String), SimError> {
        let mut sim = Sim::boot(&firmware, Board::None)?;
        let at = sim.run_until_console("ch01_hello: done", Duration::from_secs(5))?;
        Ok((at, sim.console().into_owned()))
    };
    assert_eq!(run()?, run()?);
    Ok(())
}

#[test]
fn boots_on_boards_and_reads_the_display() -> Result<(), SimError> {
    // The S3 on the custom board with a TMP102 at 0x48 (Chapter 9's sensor).
    let s3 = Firmware::build(Chip::S3, "ch01-hello", "ch01_hello")?;
    let mut sim = Sim::boot(&s3, Board::custom(["0:0x48:tmp102"]))?;
    sim.run_until_console("ch01_hello: done", Duration::from_secs(5))?;
    assert!(matches!(sim.frame(), Err(SimError::NoDisplay)));

    // The S31 on the Mosaico, with 16 MiB of flash: its panel is there, though the
    // program draws nothing on it.
    let s31 = Firmware::build(Chip::S31, "ch01-hello", "ch01_hello")?;
    let mut sim = Sim::boot(&s31, Board::Mosaico)?;
    sim.run_until_console("ch01_hello: done", Duration::from_secs(5))?;
    let frame = sim.frame()?;
    assert!(
        frame.width > 0 && frame.height > 0,
        "{}x{}",
        frame.width,
        frame.height
    );
    assert_eq!(frame.pixels.len(), frame.width * frame.height);
    assert_eq!(frame.rows().count(), frame.height);
    Ok(())
}
