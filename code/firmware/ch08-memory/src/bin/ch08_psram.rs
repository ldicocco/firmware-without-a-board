// harness: emulate exit-on="ch08_psram: done" max-seconds=5 args-s3="--psram-mb 8" args-s31="--board mosaico"
//! Chapter 8: PSRAM as a second heap region. The program adds the board's PSRAM
//! to esp-alloc after an internal heap, puts a 480 × 480 RGB565 frame there on
//! purpose, watches the global allocator choose a region by itself, asks for
//! buffers fit for DMA, and times the same work on internal RAM and on PSRAM.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch08-memory --bin ch08_psram -- --psram-mb 8 --max-seconds 5`
//! or `tools/fw.py s31 run -p ch08-memory --bin ch08_psram -- --board mosaico --max-seconds 5`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;
use ch08_memory::MemoryMap;
use core::hint::black_box;
use core::mem::size_of_val;
use embassy_executor::Spawner;
use esp_alloc::{
    DmaCompatibleExternalMemory, DmaCompatibleInternalMemory, ExternalMemory,
    InternalMemory,
};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::psram::{Psram, PsramConfig, PsramSize};
use esp_hal::ram;
use esp_hal::time::Instant;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: psram_size
/// The board's PSRAM. esp-hal can read the size from the PSRAM chip's mode
/// register MR2, which is right for the S3's modules (and for esp32sim's
/// `--psram-mb 4`, `8` or `16`). The ESP-Mosaico's 16 MiB are named here,
/// because esp32sim's S31 answers MR2 with a smaller size than the board has.
#[cfg(feature = "s3")]
const PSRAM_SIZE: PsramSize = PsramSize::AutoDetect;
#[cfg(feature = "s31")]
const PSRAM_SIZE: PsramSize = PsramSize::Size(16 * 1024 * 1024);
// ANCHOR_END: psram_size

/// A frame for a 480 × 480 panel in RGB565, two bytes a pixel: 450 KiB.
const SIDE: usize = 480;

/// The size asked for each DMA buffer: not a multiple of a cache line.
const DMA_BYTES: usize = 1000;

/// The buffers the timing compares: 32 KiB each.
const TIMED_WORDS: usize = 8 * 1024;

/// The color of one pixel of a test pattern: red grows to the right, blue
/// downward, green along the diagonal.
fn pattern(x: usize, y: usize) -> u16 {
    let level = |value: usize, max: u16| {
        u16::try_from(value * usize::from(max) / (SIDE - 1)).unwrap_or(max)
    };
    level(x, 31) << 11 | level((x + y) / 2, 63) << 5 | level(y, 31)
}

/// Writes every word of `buffer` and reads them back, and returns how long that
/// took in microseconds and what it read.
fn time_fill(buffer: &mut [u32]) -> (u64, u32) {
    let start = Instant::now();
    for (word, value) in buffer.iter_mut().zip(0_u32..) {
        *word = black_box(value);
    }
    let sum = buffer
        .iter()
        .fold(0_u32, |sum, &word| sum.wrapping_add(word));
    (start.elapsed().as_micros(), sum)
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch08_psram: on the {}", esp_hal::chip!());

    // ANCHOR: regions
    // The internal heap first: the global allocator tries regions in the order
    // they were added, so small allocations stay in fast internal RAM.
    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 64 * 1024);

    // Then the PSRAM: the driver sets up the PSRAM chip and maps it into the
    // address space, and its whole range becomes the second region.
    let config = PsramConfig {
        size: PSRAM_SIZE,
        ..PsramConfig::default()
    };
    let psram = Psram::new(peripherals.PSRAM, config);
    let (start, size) = psram.raw_parts();
    esp_alloc::psram_allocator!(&psram);
    let map = MemoryMap::new(start.addr()..start.addr() + size);
    println!("PSRAM: {size} bytes mapped at {start:p}");
    println!("{}", esp_alloc::HEAP.stats());
    // ANCHOR_END: regions

    // ANCHOR: frame
    // A frame in PSRAM, asked for by name: `ExternalMemory` allocates only in
    // regions with the `External` capability.
    let mut frame: allocator_api2::vec::Vec<u16, ExternalMemory> =
        allocator_api2::vec::Vec::with_capacity_in(SIDE * SIDE, ExternalMemory);
    frame.extend((0..SIDE * SIDE).map(|index| pattern(index % SIDE, index / SIDE)));
    let checksum = frame
        .iter()
        .fold(0_u32, |sum, &pixel| sum.wrapping_add(u32::from(pixel)));
    println!(
        "frame: {} bytes at {}, checksum {checksum:#010x}",
        size_of_val(frame.as_slice()),
        map.place(frame.as_slice())
    );
    // ANCHOR_END: frame

    // ANCHOR: global
    // The global allocator, as `Box` and `Vec` use it: a small allocation fits
    // the internal region; one larger than that whole region goes to PSRAM.
    let small = Box::new([0_u8; 64]);
    let large: Vec<u8> = black_box(Vec::with_capacity(96 * 1024));
    println!("small Box: {}", map.place(small.as_slice()));
    println!("large Vec: {}", map.place(large.as_slice()));
    // ANCHOR_END: global

    // ANCHOR: dma
    // Buffers a DMA engine may use: the allocator rounds their alignment and
    // size up to what the DMA needs in internal RAM, and to whole cache lines
    // in PSRAM. Each takes what it was asked for, plus that rounding.
    let used = esp_alloc::HEAP.used();
    let dma_internal: allocator_api2::vec::Vec<u8, _> =
        allocator_api2::vec::Vec::with_capacity_in(
            DMA_BYTES,
            DmaCompatibleInternalMemory,
        );
    let internal_taken = esp_alloc::HEAP.used() - used;
    let dma_external: allocator_api2::vec::Vec<u8, _> =
        allocator_api2::vec::Vec::with_capacity_in(
            DMA_BYTES,
            DmaCompatibleExternalMemory,
        );
    let external_taken = esp_alloc::HEAP.used() - used - internal_taken;
    let buffers = [
        ("internal", dma_internal.as_slice(), internal_taken),
        ("external", &dma_external, external_taken),
    ];
    for (name, buffer, taken) in buffers {
        let place = map.place(buffer);
        println!(
            "DMA buffer, {name}: {place}, {taken} bytes, address mod 64 = {}",
            place.address % 64
        );
    }
    // ANCHOR_END: dma

    // ANCHOR: timing
    // The same work on 32 KiB of internal RAM and 32 KiB of PSRAM.
    let mut fast: allocator_api2::vec::Vec<u32, _> =
        allocator_api2::vec::Vec::with_capacity_in(TIMED_WORDS, InternalMemory);
    fast.resize(TIMED_WORDS, 0);
    let mut slow: allocator_api2::vec::Vec<u32, _> =
        allocator_api2::vec::Vec::with_capacity_in(TIMED_WORDS, ExternalMemory);
    slow.resize(TIMED_WORDS, 0);
    for (name, buffer) in [("internal RAM", &mut fast[..]), ("PSRAM", &mut slow[..])] {
        let (micros, sum) = time_fill(buffer);
        println!("32 KiB written and read in {name}: {micros} us (sum {sum:#x})");
    }
    // ANCHOR_END: timing

    let stats = esp_alloc::HEAP.stats();
    println!(
        "heap: {} bytes in use, {} at most",
        stats.current_usage, stats.max_usage
    );
    println!("ch08_psram: done");
}
