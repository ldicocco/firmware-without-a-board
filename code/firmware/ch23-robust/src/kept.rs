//! The memory a reset keeps: RTC fast memory, which esp-hal's start-up code
//! clears only after a power-on. It holds the boot history and the crash
//! record (Chapter 23's `Memory`, as words with a magic number and a CRC),
//! and the last task that started a step.

use ch23_robust_logic::memory::WORDS;
use ch23_robust_logic::{Cause, CrashRecord, Memory, Task, Unreadable};
use esp_println::println;
use portable_atomic::{AtomicU8, AtomicU32, Ordering};

// ANCHOR: statics
/// The block: magic number, boots, crashes in a row, the record, CRC. Atomics,
/// because a panic hook writes it, and `persistent` because the start-up code
/// must leave it as it was.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static BLOCK: [AtomicU32; WORDS] = [const { AtomicU32::new(0) }; WORDS];

/// The number of the last task that started a step: a breadcrumb that costs
/// one store, for the resets after which nothing could write a record.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static LAST_STEP: AtomicU8 = AtomicU8::new(0);
// ANCHOR_END: statics

// ANCHOR: access
/// The block as the last run left it: blank after a power-on, damaged if a
/// reset cut a write short.
pub fn read() -> Result<Memory, Unreadable> {
    let words = core::array::from_fn(|index| BLOCK[index].load(Ordering::Relaxed));
    Memory::from_words(&words)
}

/// Writes the block, CRC included.
pub fn write(memory: &Memory) {
    for (cell, word) in BLOCK.iter().zip(memory.to_words()) {
        cell.store(word, Ordering::Relaxed);
    }
}

/// Notes that `task` starts a step of its work.
pub fn step(task: Task) {
    LAST_STEP.store(u8::from(task), Ordering::Relaxed);
}

/// The last task that started a step, if one did since the power came on.
pub fn last_step() -> Option<Task> {
    Task::try_from(LAST_STEP.load(Ordering::Relaxed)).ok()
}

/// Forgets the last boot's breadcrumb, once the boot has read it: a crash
/// before any task starts a step then blames no task (Chapter 25).
pub fn clear_step() {
    LAST_STEP.store(0, Ordering::Relaxed);
}

/// Writes down a crash in this boot, keeping the history.
pub fn note_crash(cause: Cause, task: Option<Task>) {
    let mut memory = read().unwrap_or_default();
    memory.record = Some(CrashRecord {
        cause,
        task,
        boot: memory.boots,
        uptime_ms: uptime_ms(),
    });
    write(&memory);
}
// ANCHOR_END: access

/// Milliseconds since this boot began.
pub fn uptime_ms() -> u32 {
    let since = esp_hal::time::Instant::now().duration_since_epoch();
    u32::try_from(since.as_millis()).unwrap_or(u32::MAX)
}

// ANCHOR: hooks
/// esp-backtrace calls this first when anything panics: the record is written
/// before the backtrace is printed, in case printing fails too.
#[unsafe(no_mangle)]
pub fn custom_pre_backtrace() {
    note_crash(Cause::Panic, last_step());
}

/// esp-backtrace calls this after the backtrace, instead of looping forever:
/// a device on its own restarts.
#[unsafe(no_mangle)]
pub fn custom_halt() -> ! {
    println!("panic: written down; restarting");
    esp_hal::system::software_reset()
}
// ANCHOR_END: hooks
