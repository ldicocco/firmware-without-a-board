//! The start of a boot: what ended the last run, the boot history brought up
//! to date, and whether the firmware starts normally or in safe mode.

use core::fmt;

use ch21_storage_logic::ResetKind;

use crate::{Cause, CrashRecord, Memory, Task, Unreadable};

/// Crashes in a row after which the firmware starts in safe mode.
pub const SAFE_AFTER: u32 = 3;

/// How long a run must last before its boot counts as stable and the crash
/// count starts again from zero.
pub const STABLE_MS: u64 = 60_000;

// ANCHOR: last_end
/// What ended the last run, from the reset reason and what survived it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastEnd {
    /// The power came on: nothing before it is known.
    PowerOn,
    /// The firmware restarted itself on purpose, after an update say.
    Restart,
    /// The firmware wrote down a crash before the reset.
    Crash(CrashRecord),
    /// The watchdog reset the chip, and nothing was written down: the code
    /// that would have written it could not run. The last task that started a
    /// step is the best clue.
    Watchdog { last_task: Option<Task> },
    /// The supply dipped: a power problem, not a firmware one.
    BrownOut,
    /// Some other reset, or one whose record was damaged.
    Unknown,
}

/// Whether the firmware starts with everything, or with the least it needs to
/// receive an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Safe,
}

/// The start of a boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boot {
    pub last_end: LastEnd,
    /// The history to keep for the next reset, its record cleared.
    pub memory: Memory,
    pub mode: Mode,
}
// ANCHOR_END: last_end

// ANCHOR: begin
impl Boot {
    /// Reads the last run's end from the reset reason, the kept block and the
    /// last task that started a step, and counts this boot.
    #[must_use]
    pub fn begin(
        reset: ResetKind,
        kept: Result<Memory, Unreadable>,
        last_task: Option<Task>,
    ) -> Self {
        let kept = match (reset, kept) {
            // After a power-on the memory holds whatever it powered up with.
            (ResetKind::PowerOn, _) => Err(Unreadable::Blank),
            (_, kept) => kept,
        };
        let last_end = match (reset, kept.map(|memory| memory.record)) {
            (ResetKind::PowerOn, _) => LastEnd::PowerOn,
            (_, Ok(Some(record))) => LastEnd::Crash(record),
            (ResetKind::Watchdog, _) => LastEnd::Watchdog { last_task },
            (ResetKind::BrownOut, _) => LastEnd::BrownOut,
            (ResetKind::Software, Ok(None)) => LastEnd::Restart,
            _ => LastEnd::Unknown,
        };
        let before = kept.unwrap_or_default();
        let crashes_in_a_row = match last_end {
            LastEnd::Crash(_) | LastEnd::Watchdog { .. } => before.crashes_in_a_row + 1,
            _ => before.crashes_in_a_row,
        };
        let memory = Memory {
            boots: before.boots + 1,
            crashes_in_a_row,
            record: None,
        };
        let mode = if crashes_in_a_row >= SAFE_AFTER {
            Mode::Safe
        } else {
            Mode::Normal
        };
        Self {
            last_end,
            memory,
            mode,
        }
    }
}

impl Memory {
    /// This boot has run long enough to count as stable: crashes before it
    /// no longer count toward safe mode.
    pub fn stable(&mut self) {
        self.crashes_in_a_row = 0;
    }
}
// ANCHOR_END: begin

impl fmt::Display for LastEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PowerOn => f.write_str("the power came on"),
            Self::Restart => f.write_str("the firmware restarted itself"),
            Self::Crash(record) => {
                match (record.cause, record.task) {
                    (Cause::Panic, Some(task)) => {
                        write!(f, "the {task} task panicked")?;
                    }
                    (Cause::Panic, None) => f.write_str("a panic")?,
                    (Cause::Stall, Some(task)) => {
                        write!(f, "the {task} task stopped reporting")?;
                    }
                    (Cause::Stall, None) => f.write_str("a task stopped reporting")?,
                }
                write!(f, " {} ms into boot {}", record.uptime_ms, record.boot)
            }
            Self::Watchdog {
                last_task: Some(task),
            } => write!(
                f,
                "the watchdog reset the chip; \
                 the {task} task was the last to start a step"
            ),
            Self::Watchdog { last_task: None } => {
                f.write_str("the watchdog reset the chip")
            }
            Self::BrownOut => f.write_str("the supply dipped (brown-out)"),
            Self::Unknown => f.write_str("an unknown reset"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stall(boot: u32) -> CrashRecord {
        CrashRecord {
            cause: Cause::Stall,
            task: Some(Task::Sensors),
            boot,
            uptime_ms: 1250,
        }
    }

    #[test]
    fn a_power_on_starts_the_history_whatever_memory_holds() {
        let garbage = Memory {
            boots: 7,
            crashes_in_a_row: 9,
            record: Some(stall(7)),
        };
        let boot = Boot::begin(ResetKind::PowerOn, Ok(garbage), Some(Task::Display));
        assert_eq!(boot.last_end, LastEnd::PowerOn);
        assert_eq!(
            boot.memory,
            Memory {
                boots: 1,
                ..Memory::default()
            }
        );
        assert_eq!(boot.mode, Mode::Normal);
    }

    #[test]
    fn a_record_names_the_crash_and_is_cleared() {
        let kept = Memory {
            boots: 1,
            crashes_in_a_row: 0,
            record: Some(stall(1)),
        };
        let boot = Boot::begin(ResetKind::Watchdog, Ok(kept), Some(Task::Display));
        assert_eq!(boot.last_end, LastEnd::Crash(stall(1)));
        assert_eq!(boot.memory.record, None);
        assert_eq!(boot.memory.boots, 2);
        assert_eq!(boot.memory.crashes_in_a_row, 1);
    }

    #[test]
    fn a_watchdog_reset_without_a_record_keeps_the_clue() {
        let kept = Memory {
            boots: 2,
            crashes_in_a_row: 1,
            record: None,
        };
        let boot = Boot::begin(ResetKind::Watchdog, Ok(kept), Some(Task::Sensors));
        assert_eq!(
            boot.last_end,
            LastEnd::Watchdog {
                last_task: Some(Task::Sensors)
            }
        );
        assert_eq!(boot.memory.crashes_in_a_row, 2);
    }

    #[test]
    fn three_crashes_in_a_row_start_safe_mode() {
        let mut memory = Memory::default();
        let mut modes = std::vec::Vec::new();
        for reset in [ResetKind::PowerOn, ResetKind::Watchdog, ResetKind::Watchdog] {
            let boot = Boot::begin(reset, Ok(memory), None);
            memory = boot.memory;
            modes.push(boot.mode);
        }
        memory.record = Some(stall(3));
        let boot = Boot::begin(ResetKind::Software, Ok(memory), None);
        modes.push(boot.mode);
        assert_eq!(
            modes,
            [Mode::Normal, Mode::Normal, Mode::Normal, Mode::Safe]
        );
    }

    #[test]
    fn a_stable_run_forgives_earlier_crashes() {
        let mut memory = Memory {
            boots: 3,
            crashes_in_a_row: 2,
            record: None,
        };
        memory.stable();
        let boot = Boot::begin(ResetKind::Watchdog, Ok(memory), None);
        assert_eq!(boot.memory.crashes_in_a_row, 1);
        assert_eq!(boot.mode, Mode::Normal);
    }

    #[test]
    fn a_restart_and_a_brown_out_are_not_crashes() {
        let kept = Memory {
            boots: 5,
            crashes_in_a_row: 2,
            record: None,
        };
        let restart = Boot::begin(ResetKind::Software, Ok(kept), None);
        assert_eq!(restart.last_end, LastEnd::Restart);
        assert_eq!(restart.memory.crashes_in_a_row, 2);
        let dip = Boot::begin(ResetKind::BrownOut, Ok(kept), None);
        assert_eq!(dip.last_end, LastEnd::BrownOut);
        assert_eq!(dip.memory.crashes_in_a_row, 2);
    }

    #[test]
    fn a_damaged_block_is_an_unknown_end() {
        let boot = Boot::begin(ResetKind::Software, Err(Unreadable::Damaged), None);
        assert_eq!(boot.last_end, LastEnd::Unknown);
        assert_eq!(boot.memory.boots, 1);
    }
}
