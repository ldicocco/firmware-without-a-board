// harness: emulate exit-on="ch01_hello: done" max-seconds=5
//! Chapter 1's first firmware: it says which chip it runs on, counts three
//! half-second steps on the chip's clock, and stops.
//!
//! From the repository's root: `tools/fw.py s3 run -p ch01-hello --bin ch01_hello`
//! (or `s31` for the ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::time::Instant;
use esp_println::println;

// The application descriptor that ESP-IDF's second-stage bootloader looks
// for in every image.
esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: main
#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    println!("Hello from the {}!", esp_hal::chip!());

    let delay = Delay::new();
    let start = Instant::now();
    for step in 1..=3 {
        delay.delay_millis(500);
        println!("step {step} at {} ms", start.elapsed().as_millis());
    }
    println!("ch01_hello: done");

    loop {
        delay.delay_millis(1000);
    }
}
// ANCHOR_END: main
