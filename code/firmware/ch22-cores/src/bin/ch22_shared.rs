// harness: emulate exit-on="shared: done" max-seconds=30
//! Two cores add to one counter, three ways: a load and a store, an atomic
//! read-modify-write, and a critical section. Only two of them count right.

#![no_std]
#![no_main]

use core::cell::Cell;
use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::Instant;
use esp_backtrace as _;
use esp_hal::system::Stack;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

/// How many times each core adds one.
const ADDS: u32 = 100_000;

// ANCHOR: counters
static RACY: AtomicU32 = AtomicU32::new(0);
static ATOMIC: AtomicU32 = AtomicU32::new(0);
static LOCKED: Mutex<CriticalSectionRawMutex, Cell<u32>> = Mutex::new(Cell::new(0));

/// The ways of adding one that the program compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    LoadStore,
    FetchAdd,
    CriticalSection,
}

impl Way {
    const ALL: [Self; 3] = [Self::LoadStore, Self::FetchAdd, Self::CriticalSection];

    fn add(self) {
        match self {
            // Read, then write: the other core may write in between.
            Self::LoadStore => {
                let value = RACY.load(Ordering::Relaxed);
                RACY.store(value + 1, Ordering::Relaxed);
            }
            // One indivisible read-modify-write.
            Self::FetchAdd => {
                ATOMIC.fetch_add(1, Ordering::Relaxed);
            }
            // Any code, with the other core and interrupts kept out.
            Self::CriticalSection => LOCKED.lock(|count| count.set(count.get() + 1)),
        }
    }

    fn count(self) -> u32 {
        match self {
            Self::LoadStore => RACY.load(Ordering::Relaxed),
            Self::FetchAdd => ATOMIC.load(Ordering::Relaxed),
            Self::CriticalSection => LOCKED.lock(Cell::get),
        }
    }
}
// ANCHOR_END: counters

// ANCHOR: rounds
/// The round core 1 may start (1, 2, 3), and the last one it finished.
static START: AtomicU8 = AtomicU8::new(0);
static FINISHED: AtomicU8 = AtomicU8::new(0);

/// Core 1: each round, wait for the start, add, and say so.
fn core1() {
    for (round, way) in (1..).zip(Way::ALL) {
        while START.load(Ordering::Acquire) != round {
            core::hint::spin_loop();
        }
        for _ in 0..ADDS {
            way.add();
        }
        FINISHED.store(round, Ordering::Release);
    }
}
// ANCHOR_END: rounds

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    static STACK: StaticCell<Stack<4096>> = StaticCell::new();
    let stack = STACK.init(Stack::new());
    esp_rtos::start_second_core(
        peripherals.CPU_CTRL,
        peripherals.FROM_CPU_INTR1,
        stack,
        core1,
    );

    // ANCHOR: main
    for (round, way) in (1..).zip(Way::ALL) {
        let start = Instant::now();
        START.store(round, Ordering::Release);
        for _ in 0..ADDS {
            way.add();
        }
        while FINISHED.load(Ordering::Acquire) != round {
            core::hint::spin_loop();
        }
        println!(
            "shared: {way:?}: {} of {}, in {} ms",
            way.count(),
            2 * ADDS,
            start.elapsed().as_millis()
        );
    }
    // ANCHOR_END: main
    println!("shared: done");
    loop {
        core::hint::spin_loop();
    }
}
