//! Who may feed the watchdog. Each important task reports a heartbeat after
//! each piece of useful work; the supervisor feeds the watchdog only while
//! every task it watches has reported within its own limit.

use core::fmt;

// ANCHOR: task
/// The Lab Monitor's tasks that the supervisor watches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Task {
    Sensors = 1,
    Display = 2,
    Network = 3,
}

impl Task {
    pub const ALL: [Self; 3] = [Self::Sensors, Self::Display, Self::Network];

    /// The longest the task may go without a heartbeat: a few of its own
    /// periods, so that one slow round is not a stall.
    #[must_use]
    pub const fn limit_ms(self) -> u64 {
        match self {
            Self::Sensors => 1000,
            Self::Display => 500,
            Self::Network => 3000,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sensors => "sensors",
            Self::Display => "display",
            Self::Network => "network",
        }
    }

    /// The task's place in a table of all tasks: 0, 1 or 2.
    #[must_use]
    pub fn index(self) -> usize {
        usize::from(u8::from(self) - 1)
    }
}
// ANCHOR_END: task

impl From<Task> for u8 {
    fn from(task: Task) -> Self {
        task as u8
    }
}

/// A number that names no task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownTask(pub u8);

impl fmt::Display for UnknownTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "no task has the number {}", self.0)
    }
}

impl core::error::Error for UnknownTask {}

impl TryFrom<u8> for Task {
    type Error = UnknownTask;

    fn try_from(number: u8) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|task| u8::from(*task) == number)
            .ok_or(UnknownTask(number))
    }
}

impl fmt::Display for Task {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

// ANCHOR: supervisor
/// When each watched task last reported. A task that is not watched (the
/// sensors in safe mode) has no entry and is never late.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Supervisor {
    last_ms: [Option<u64>; Task::ALL.len()],
}

impl Supervisor {
    /// Watches `tasks` from `now_ms`, which counts as their first heartbeat:
    /// each has its full limit to report for the first time.
    #[must_use]
    pub fn watching(tasks: &[Task], now_ms: u64) -> Self {
        let mut last_ms = [None; Task::ALL.len()];
        for task in tasks {
            last_ms[task.index()] = Some(now_ms);
        }
        Self { last_ms }
    }

    /// `task` reported at `now_ms`. A task that is not watched is ignored.
    pub fn beat(&mut self, task: Task, now_ms: u64) {
        if let Some(last) = &mut self.last_ms[task.index()] {
            *last = (*last).max(now_ms);
        }
    }

    /// Whether every watched task reported within its limit: if so, the
    /// watchdog may be fed; if not, the first task found silent.
    pub fn check(&self, now_ms: u64) -> Result<(), Stall> {
        Task::ALL
            .into_iter()
            .zip(self.last_ms)
            .filter_map(|(task, last)| {
                last.map(|last| Stall {
                    task,
                    silent_ms: now_ms.saturating_sub(last),
                })
            })
            .find(|stall| stall.silent_ms > stall.task.limit_ms())
            .map_or(Ok(()), Err)
    }
}

/// A watched task that has been silent for longer than its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stall {
    pub task: Task,
    pub silent_ms: u64,
}

impl fmt::Display for Stall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the {} task has been silent for {} ms (its limit is {} ms)",
            self.task,
            self.silent_ms,
            self.task.limit_ms()
        )
    }
}

impl core::error::Error for Stall {}
// ANCHOR_END: supervisor

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_that_report_in_time_let_the_watchdog_be_fed() {
        let mut supervisor = Supervisor::watching(&Task::ALL, 0);
        for now in (100..=5000).step_by(100) {
            Task::ALL
                .into_iter()
                .for_each(|task| supervisor.beat(task, now));
            assert_eq!(supervisor.check(now + 50), Ok(()));
        }
    }

    #[test]
    fn a_silent_task_is_named_once_it_passes_its_limit() {
        let mut supervisor = Supervisor::watching(&Task::ALL, 0);
        for now in (100..=3000).step_by(100) {
            supervisor.beat(Task::Display, now);
            supervisor.beat(Task::Network, now);
        }
        // The sensors reported last at 0 ms, their start.
        assert_eq!(supervisor.check(1000), Ok(()));
        assert_eq!(
            supervisor.check(1001),
            Err(Stall {
                task: Task::Sensors,
                silent_ms: 1001
            })
        );
    }

    #[test]
    fn a_task_that_is_not_watched_is_never_late() {
        let mut supervisor = Supervisor::watching(&[Task::Display, Task::Network], 0);
        supervisor.beat(Task::Sensors, 10);
        supervisor.beat(Task::Display, 9_900);
        supervisor.beat(Task::Network, 9_900);
        assert_eq!(supervisor.check(10_000), Ok(()));
    }

    #[test]
    fn an_old_heartbeat_does_not_move_time_back() {
        let mut supervisor = Supervisor::watching(&[Task::Display], 0);
        supervisor.beat(Task::Display, 400);
        supervisor.beat(Task::Display, 300);
        assert_eq!(supervisor.check(900), Ok(()));
    }

    #[test]
    fn task_numbers_go_both_ways() {
        for task in Task::ALL {
            assert_eq!(Task::try_from(u8::from(task)), Ok(task));
        }
        assert_eq!(Task::try_from(0), Err(UnknownTask(0)));
        assert_eq!(Task::try_from(4), Err(UnknownTask(4)));
    }
}
