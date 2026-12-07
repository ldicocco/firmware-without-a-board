// harness: emulate exit-on="ch08_static_vs_heap: done" max-seconds=5
//! Chapter 8: the Lab Monitor's history of readings, kept three ways. A
//! `heapless::HistoryBuf` in a static keeps the newest 64 readings, its capacity
//! in its type; a `Vec` on the heap keeps every reading and grows; a `VecDeque`
//! sized at start-up from a configuration keeps a window and never grows. The
//! program feeds all three the same minute of readings and reports where each
//! lives and what it costs. A task with a large local buffer shows where a task's
//! future lives, and a `heapless::Vec` shows a full collection refusing a value.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch08-memory --bin ch08_static_vs_heap -- --max-seconds 5`
//! (or `s31` for the ESP32-S31).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use ch06_sensor_pipeline_logic::{
    HEATER_PROFILE, Reading, SimulatedSensor, Temperature,
};
use ch08_memory::{MemoryMap, Place};
use ch08_memory_logic::{HistoryConfig, Summary};
use core::mem::size_of_val;
use embassy_executor::Spawner;
use embassy_time::{Duration, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::ram;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use heapless::HistoryBuf;
use static_cell::ConstStaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

/// One reading every 100 ms for a minute.
const PERIOD_MS: u32 = 100;
const READINGS: u32 = 600;

/// The simulated sensor of Chapter 6: its noise and its generator's seed.
const SENSOR_NOISE: i32 = 30;
const SENSOR_SEED: u32 = 8;

/// Readings above this count as spikes.
const SPIKE: Temperature = Temperature::from_centi(2900);

// ANCHOR: static_history
/// The newest 64 readings, in a static. The capacity is part of the type, and
/// the whole buffer is in `.bss` before `main` runs.
const STATIC_CAPACITY: usize = 64;
static HISTORY: ConstStaticCell<HistoryBuf<Reading, STATIC_CAPACITY>> =
    ConstStaticCell::new(HistoryBuf::new());
// ANCHOR_END: static_history

// ANCHOR: chart
/// The window the Lab Monitor's chart shows, as it would come from its settings:
/// 6.4 s of readings, in at most 1 KiB.
const CHART: HistoryConfig = HistoryConfig {
    window_ms: 6_400,
    period_ms: PERIOD_MS,
    budget_bytes: 1024,
};
// ANCHOR_END: chart

/// The calibration offsets of eight probes: immutable, so they stay in flash.
static OFFSETS: [i16; 8] = [-12, 4, 0, 7, -3, 15, -8, 2];

// ANCHOR: burst
/// How many readings one burst takes, 1 ms apart.
const BURST: usize = 256;

/// Samples a burst of readings into a local array, then summarizes it. The array
/// is alive across every `.await`, so it is part of the task's future, and the
/// future lives in the task's static pool, not on a stack.
#[embassy_executor::task]
async fn burst(map: &'static MemoryMap, mut sensor: SimulatedSensor) {
    let empty = Reading {
        at_ms: 0,
        value: Temperature::default(),
    };
    let mut burst = [empty; BURST];
    println!(
        "burst: {} bytes of readings at {}",
        size_of_val(&burst),
        map.place(&burst)
    );
    for (at_ms, slot) in (1..).zip(&mut burst) {
        Timer::after(Duration::from_millis(1)).await;
        *slot = Reading {
            at_ms,
            value: sensor.read(at_ms),
        };
    }
    if let Some(summary) = Summary::of(&burst) {
        println!("burst: {summary}");
    }
}
// ANCHOR_END: burst

// ANCHOR: on_the_stack
/// Where a local of an ordinary function lives: on the stack of whoever calls it.
#[inline(never)]
fn place_of_a_local(map: &MemoryMap) -> Place {
    let local = core::hint::black_box(0_u32);
    map.place(&local)
}
// ANCHOR_END: on_the_stack

/// One line of the report: what a history is, where its readings live, what they
/// take, and what they hold.
fn report(name: &str, place: Place, bytes: usize, summary: Option<Summary>) {
    println!("{name}: {bytes} bytes at {place}");
    if let Some(summary) = summary {
        println!("  {summary}");
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // ANCHOR: heap
    // A 64 KiB heap in the RAM the bootloader used, which is free once the
    // application runs: it costs the main stack nothing.
    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 64 * 1024);
    // ANCHOR_END: heap

    static MAP: ConstStaticCell<MemoryMap> = ConstStaticCell::new(MemoryMap::new(0..0));
    let map: &'static MemoryMap = MAP.take();
    println!("ch08_static_vs_heap: on the {}", esp_hal::chip!());
    // ANCHOR: places
    let local = 0_u32;
    println!("a local in async main: {}", map.place(&local));
    println!("a local in a plain function: {}", place_of_a_local(map));
    println!("calibration offsets: {}", map.place(&OFFSETS));
    // ANCHOR_END: places

    // ANCHOR: three_ways
    let fixed = HISTORY.take();
    let mut growing: Vec<Reading> = Vec::new();
    let capacity = match CHART.capacity::<Reading>() {
        Ok(capacity) => capacity,
        Err(error) => panic!("the chart's history: {error}"),
    };
    let mut window: VecDeque<Reading> = VecDeque::with_capacity(capacity);
    // ANCHOR_END: three_ways

    // ANCHOR: feed
    let mut sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
    for at_ms in (1..=READINGS).map(|n| n * PERIOD_MS) {
        let reading = Reading {
            at_ms,
            value: sensor.read(at_ms),
        };
        // A full HistoryBuf overwrites its oldest reading.
        fixed.write(reading);
        // A full Vec allocates a larger buffer, moves its readings there and
        // frees the old one.
        let before = growing.capacity();
        growing.push(reading);
        if growing.capacity() != before {
            println!(
                "growing: room for {} readings after {at_ms} ms, heap {} bytes",
                growing.capacity(),
                esp_alloc::HEAP.used()
            );
        }
        // The window drops its oldest reading itself, so it never needs more room.
        if window.len() == capacity {
            window.pop_front();
        }
        window.push_back(reading);
    }
    // ANCHOR_END: feed

    // ANCHOR: report
    report(
        "static HistoryBuf",
        map.place(fixed),
        size_of_val(fixed),
        Summary::of(fixed.oldest_ordered()),
    );
    report(
        "growing Vec",
        map.place(growing.as_slice()),
        growing.capacity() * size_of_val(&growing[0]),
        Summary::of(&growing),
    );
    report(
        "window VecDeque",
        map.place(window.as_slices().0),
        window.capacity() * size_of_val(&window[0]),
        Summary::of(&window),
    );
    let stats = esp_alloc::HEAP.stats();
    println!(
        "heap: {} of {} bytes in use, {} at most",
        stats.current_usage, stats.size, stats.max_usage
    );
    // ANCHOR_END: report

    // ANCHOR: spikes
    // At most four spikes are kept: `push` hands a reading back when the vector
    // is full, and the program counts the ones it could not keep.
    let mut spikes: heapless::Vec<Reading, 4> = heapless::Vec::new();
    let mut refused = 0;
    for &reading in growing.iter().filter(|reading| reading.value > SPIKE) {
        if let Err(_reading) = spikes.push(reading) {
            refused += 1;
        }
    }
    println!(
        "spikes: kept {}, first at {} ms, {refused} more refused",
        spikes.len(),
        spikes.first().map_or(0, |reading| reading.at_ms)
    );
    // ANCHOR_END: spikes

    // Give back what the Vec holds: the heap shrinks, and the static stays.
    drop(growing);
    println!(
        "after dropping the Vec: heap {} bytes",
        esp_alloc::HEAP.used()
    );

    spawner.spawn(burst(map, sensor).expect("burst is spawned once"));
    Timer::after(Duration::from_millis(300)).await;
    println!("ch08_static_vs_heap: done");
}
