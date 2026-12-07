// harness: emulate max-seconds=1
//! Chapter 8: a small heap that runs out twice. First it fragments: half of it is
//! free, in holes too small for the buffer the program asks for, and
//! `try_reserve_exact` reports the failure as a value. Then an ordinary,
//! infallible allocation asks for more than the heap has, and the program panics.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch08-memory --bin ch08_fragmentation -- --max-seconds 1`
//! (or `s31` for the ESP32-S31).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::hint::black_box;
use embassy_executor::Spawner;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// The blocks the program fills the heap with, and the buffer it then wants.
const BLOCK: usize = 512;
const WANTED: usize = 1024;

/// Room for more blocks than the heap can hold. The list of blocks is itself
/// not on the heap, so it does not take part in the experiment.
const MAX_BLOCKS: usize = 32;

// ANCHOR: try_block
/// A buffer of `len` bytes on the heap, or the reason there is none.
fn try_buffer(len: usize) -> Result<Box<[u8]>, alloc::collections::TryReserveError> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len)?;
    buffer.resize(len, 0xa5);
    Ok(buffer.into_boxed_slice())
}
// ANCHOR_END: try_block

fn print_heap(when: &str) {
    let stats = esp_alloc::HEAP.stats();
    println!(
        "{when}: {} bytes used, {} free",
        stats.current_usage,
        stats.size - stats.current_usage
    );
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // A deliberately small heap: 8 KiB in the main RAM.
    esp_alloc::heap_allocator!(size: 8 * 1024);
    println!("ch08_fragmentation: on the {}", esp_hal::chip!());

    // ANCHOR: fill
    let mut blocks: heapless::Vec<Option<Box<[u8]>>, MAX_BLOCKS> = heapless::Vec::new();
    while let Ok(block) = try_buffer(BLOCK) {
        if blocks.push(Some(block)).is_err() {
            break;
        }
    }
    println!("filled: {} blocks of {BLOCK} bytes", blocks.len());
    print_heap("filled");
    // ANCHOR_END: fill

    // ANCHOR: holes
    // Free every other block: half the heap is free again, in holes of BLOCK bytes.
    blocks.iter_mut().step_by(2).for_each(|block| *block = None);
    print_heap("every other block freed");
    match try_buffer(WANTED) {
        Ok(_) => println!("{WANTED} bytes: allocated"),
        Err(error) => println!("{WANTED} bytes: {error}"),
    }
    // ANCHOR_END: holes

    // ANCHOR: coalesce
    // Free the rest: neighboring holes merge, and the same request succeeds.
    blocks.clear();
    print_heap("all blocks freed");
    if let Ok(buffer) = try_buffer(WANTED) {
        println!(
            "{WANTED} bytes: allocated, {} bytes used",
            esp_alloc::HEAP.used()
        );
        drop(buffer);
    }
    // ANCHOR_END: coalesce

    // ANCHOR: abort
    // An infallible allocation that cannot succeed: Rust's allocation error
    // handler panics, and on a chip a panic ends the program. `black_box` keeps
    // the optimizer from removing an allocation that nothing reads.
    let too_big = 16 * 1024;
    println!("asking for {too_big} bytes without try_reserve");
    let buffer: Vec<u8> = black_box(Vec::with_capacity(too_big));
    println!("not reached: {} bytes", buffer.capacity());
    // ANCHOR_END: abort
}
