//! Chapter 22's programs on both emulated chips: the frames a handshake makes
//! late, and their absence on an interrupt executor or on the second core; and a
//! counter that two cores share, which only a lock or an atomic keeps right.

use std::time::Duration;

use sim_harness::{Board, Chip, Firmware, Sim, SimError};

/// The console of `bin` once it printed `last`.
fn run(chip: Chip, bin: &str, last: &str) -> Result<Vec<String>, SimError> {
    let firmware = Firmware::build(chip, "ch22-cores", bin)?;
    let mut sim = Sim::boot(&firmware, Board::None)?;
    sim.run_until_console(last, Duration::from_secs(10))?;
    Ok(sim.program_lines())
}

/// The line that starts with `prefix`, without it.
fn after<'a>(console: &'a [String], prefix: &str) -> Option<&'a str> {
    console.iter().find_map(|line| line.strip_prefix(prefix))
}

// ANCHOR: late_frames
#[test]
fn an_interrupt_executor_keeps_frames_on_time_during_a_handshake()
-> Result<(), SimError> {
    for chip in Chip::ALL {
        let console = run(chip, "ch22_late_frames", "late_frames: done")?;
        let thread = after(&console, "late_frames: thread mode: 60 frames, ");
        assert!(
            thread.is_some_and(|rest| !rest.starts_with("0 late")),
            "{chip}: the handshakes make thread-mode frames late: {console:?}"
        );
        let interrupt = after(&console, "late_frames: interrupt executor: 60 frames, ");
        assert!(
            interrupt.is_some_and(|rest| rest.starts_with("0 late")),
            "{chip}: no frame on the interrupt executor is late: {console:?}"
        );
    }
    Ok(())
}
// ANCHOR_END: late_frames

#[test]
fn the_display_loop_on_the_second_core_is_never_late() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let console = run(chip, "ch22_split_cores", "split: done")?;
        assert_eq!(
            after(&console, "split: the display loop runs on "),
            Some("AppCpu"),
            "{chip}: {console:?}"
        );
        let reports: Vec<_> = console
            .iter()
            .filter(|line| line.contains(": display "))
            .collect();
        assert_eq!(reports.len(), 3, "{chip}: three reports: {console:?}");
        assert!(
            reports
                .iter()
                .all(|line| line.contains(" frames, 0 late, ")),
            "{chip}: no frame is late: {reports:?}"
        );
        assert!(
            !console.iter().any(|line| line.contains(" woke ")),
            "{chip}: no frame woke late: {console:?}"
        );
    }
    Ok(())
}

#[test]
fn only_an_atomic_or_a_lock_counts_both_cores_right() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let console = run(chip, "ch22_shared", "shared: done")?;
        let count = |way: &str| {
            after(&console, &format!("shared: {way}: "))
                .and_then(|rest| rest.split(' ').next())
                .and_then(|count| count.parse::<u32>().ok())
        };
        assert!(
            count("LoadStore").is_some_and(|n| n < 200_000),
            "{chip}: a load and a store lose increments: {console:?}"
        );
        assert_eq!(count("FetchAdd"), Some(200_000), "{chip}");
        assert_eq!(count("CriticalSection"), Some(200_000), "{chip}");
    }
    Ok(())
}
