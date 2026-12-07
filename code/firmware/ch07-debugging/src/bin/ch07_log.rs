// harness: emulate exit-on="ch07_log: done" max-seconds=5
//! Chapter 7: logging through the `log` crate, with esp-println as the logger.
//! `ch07_defmt` writes the same messages with defmt, for comparison.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::fmt;

use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::time::Instant;
use esp_println::println;
use log::{debug, info, warn};

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: timestamp
/// esp-println's `timestamp` feature asks the program for the time, in
/// milliseconds since the chip's timer started, for every log line.
#[unsafe(no_mangle)]
pub extern "Rust" fn _esp_println_timestamp() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}
// ANCHOR_END: timestamp

/// One sample of the bench's temperature probe.
struct Reading {
    probe: u8,
    millikelvin: u32,
}

impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "probe {}: {} mK", self.probe, self.millikelvin)
    }
}

#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // ANCHOR: init
    esp_println::logger::init_logger_from_env();
    // ANCHOR_END: init
    println!("ch07_log: plain text still works");

    // ANCHOR: log
    let delay = Delay::new();
    info!("log on the {}", esp_hal::chip!());
    for (probe, millikelvin) in (1..=3).zip([293_150, 294_650, 301_900]) {
        delay.delay_millis(100);
        let reading = Reading { probe, millikelvin };
        info!("sample {reading}");
        if millikelvin > 300_000 {
            warn!("probe {probe} above 300 K: {millikelvin} mK");
        }
        debug!("not printed unless ESP_LOG allows debug");
    }
    // ANCHOR_END: log
    println!("ch07_log: done");

    loop {
        delay.delay_millis(1000);
    }
}
