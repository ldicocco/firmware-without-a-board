// harness: emulate exit-on="ch07_defmt: done" max-seconds=5 args="--console none"
//! Chapter 7: the same kind of log as `ch07_log`, written with defmt. The chip
//! sends indices and raw values; the host turns them back into text with the
//! ELF's format strings (`defmt-print`, or `espflash monitor` on a board).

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

esp_bootloader_esp_idf::esp_app_desc!();

/// esp-println's `timestamp` feature asks the program for the time, in
/// milliseconds since the chip's timer started, for every log line.
#[unsafe(no_mangle)]
pub extern "Rust" fn _esp_println_timestamp() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}

// ANCHOR: reading
/// One sample of the bench's temperature probe.
#[derive(defmt::Format)]
struct Reading {
    probe: u8,
    millikelvin: u32,
}
// ANCHOR_END: reading

#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    println!("ch07_defmt: plain text still works");

    // ANCHOR: log
    let delay = Delay::new();
    defmt::info!("defmt on the {=str}", esp_hal::chip!());
    for (probe, millikelvin) in (1..=3).zip([293_150, 294_650, 301_900]) {
        delay.delay_millis(100);
        let reading = Reading { probe, millikelvin };
        defmt::info!("sample {}", reading);
        if millikelvin > 300_000 {
            defmt::warn!("probe {=u8} above 300 K: {=u32} mK", probe, millikelvin);
        }
        defmt::debug!("not in the image unless DEFMT_LOG allows debug");
    }
    // ANCHOR_END: log
    println!("ch07_defmt: done");

    loop {
        delay.delay_millis(1000);
    }
}
