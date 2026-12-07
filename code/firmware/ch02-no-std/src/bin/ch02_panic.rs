// harness: emulate max-seconds=1
//! Chapter 2: a panic three calls deep, and what esp-backtrace's panic handler
//! prints for it.
//!
//! From the repository's root: `tools/fw.py s3 run -p ch02-no-std --bin ch02_panic`
//! (or `s31` for the ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// The last readings of a temperature probe, in tenths of a degree Celsius.
const READINGS: [i32; 6] = [215, 217, 216, 219, 221, 220];

// ANCHOR: chain
/// The mean of a window of readings. An empty window divides by zero.
///
/// `#[inline(never)]` keeps each function a call of its own, so that each has a frame
/// on the stack and a line in the backtrace.
#[inline(never)]
fn mean(window: &[i32]) -> i32 {
    let sum: i32 = window.iter().sum();
    sum / i32::try_from(window.len()).expect("a short window")
}

/// The mean of the newest `count` readings.
#[inline(never)]
fn newest_mean(readings: &[i32], count: usize) -> i32 {
    let start = readings.len().saturating_sub(count);
    mean(&readings[start..])
}

/// Prints the smoothed temperature for a window of `count` readings.
#[inline(never)]
fn report(readings: &[i32], count: usize) {
    let tenths = newest_mean(readings, count);
    println!(
        "mean of the newest {count}: {}.{} C",
        tenths / 10,
        tenths % 10
    );
}
// ANCHOR_END: chain

// ANCHOR: main
#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    println!("ch02_panic on the {}", esp_hal::chip!());

    for count in [4, 2, 0] {
        report(&READINGS, count);
    }

    unreachable!("the window of 0 readings panics");
}
// ANCHOR_END: main
