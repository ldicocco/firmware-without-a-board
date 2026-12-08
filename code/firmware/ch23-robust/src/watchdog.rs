//! Heartbeats and the supervisor. Each watched task reports after each piece
//! of work; the supervisor, a task of its own, feeds the RTC watchdog only
//! while every watched task has reported within its limit. A task that stops
//! reporting gets the chip reset; so does a task that stops the executor, since
//! the supervisor cannot run either.

use core::sync::atomic::{AtomicU32, Ordering};

use ch23_robust_logic::{Cause, Supervisor, Task};
use embassy_time::{Duration, Ticker};
use esp_hal::rtc_cntl::{Rwdt, RwdtStage};
use esp_println::println;

use crate::kept;

// ANCHOR: settings
/// The watchdog's timeout: longer than the supervisor's check period and any
/// pause the firmware makes on purpose, such as erasing a flash sector.
pub const TIMEOUT_MS: u64 = 2000;

/// How often the supervisor looks at the heartbeats.
const CHECK_MS: u64 = 250;
// ANCHOR_END: settings

// ANCHOR: beat
/// Each task's last heartbeat, in milliseconds since boot.
static BEATS: [AtomicU32; Task::ALL.len()] =
    [const { AtomicU32::new(0) }; Task::ALL.len()];

/// `task` starts a step of its work, after an `.await`: a breadcrumb in RTC
/// memory, which names the task that runs until its next `.await`.
pub fn step(task: Task) {
    kept::step(task);
}

/// `task` finished a step: a heartbeat.
pub fn beat(task: Task) {
    BEATS[task.index()].store(kept::uptime_ms(), Ordering::Relaxed);
}
// ANCHOR_END: beat

// ANCHOR: supervise
/// Feeds the watchdog while every task in `watched` reports. When one is
/// silent for too long, writes the stall down and stops feeding: the watchdog
/// resets the chip one timeout after the last feed.
#[embassy_executor::task]
pub async fn supervise(mut rwdt: Rwdt, watched: &'static [Task]) {
    rwdt.set_timeout(
        RwdtStage::Stage0,
        esp_hal::time::Duration::from_millis(TIMEOUT_MS),
    );
    rwdt.enable();
    let mut supervisor = Supervisor::watching(watched, u64::from(kept::uptime_ms()));
    let mut ticker = Ticker::every(Duration::from_millis(CHECK_MS));
    loop {
        ticker.next().await;
        for &task in watched {
            supervisor
                .beat(task, u64::from(BEATS[task.index()].load(Ordering::Relaxed)));
        }
        match supervisor.check(u64::from(kept::uptime_ms())) {
            Ok(()) => rwdt.feed(),
            Err(stall) => {
                kept::note_crash(Cause::Stall, Some(stall.task));
                println!("supervisor: {stall}; the watchdog is no longer fed");
                core::future::pending::<()>().await;
            }
        }
    }
}
// ANCHOR_END: supervise
