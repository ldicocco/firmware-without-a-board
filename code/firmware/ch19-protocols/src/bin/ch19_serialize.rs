// harness: emulate exit-on="serialize: done" max-seconds=10
//! One report of the lab, encoded three ways on the chip: postcard into a
//! buffer, serde-json-core into a fixed-capacity string, serde_json into a
//! `String` on the heap. It prints each encoding, its size, what it cost the
//! heap and how long a thousand of them take, and decodes each one back.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use core::fmt::Write as _;

use embassy_executor::Spawner;
use embassy_time::Instant;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

use ch17_lab_model::{Lab, Minute};
use ch18_wifi_logic::UnixTime;
use ch19_protocols_logic::Report;

esp_bootloader_esp_idf::esp_app_desc!();

/// How many times each encoder runs for the timing.
const ROUNDS: u32 = 1000;

/// Runs `encode` `ROUNDS` times and returns how long that took, in
/// microseconds: one encoding is too quick to time on its own.
fn time_rounds(mut encode: impl FnMut()) -> u64 {
    let start = Instant::now();
    (0..ROUNDS).for_each(|_| encode());
    start.elapsed().as_micros()
}

/// The bytes as hex, separated by spaces.
fn hex(bytes: &[u8]) -> heapless::String<64> {
    let mut text = heapless::String::new();
    for (index, byte) in bytes.iter().enumerate() {
        let gap = if index == 0 { "" } else { " " };
        write!(text, "{gap}{byte:02x}").expect("21 bytes fit");
    }
    text
}

// ANCHOR: main
#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // serde_json writes into a `String`, which lives on the heap: 16 KiB is
    // plenty for one report. postcard and serde-json-core need none.
    esp_alloc::heap_allocator!(size: 16 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // The first reading of Chapter 18's run, at 2026-12-01T00:00:05Z.
    let readings = Lab::new(18).sample(Minute(55));
    let report = Report::new(UnixTime::from_secs(1_796_083_205), &readings);
    println!("serialize: {report:?}");
    // ANCHOR_END: main

    // ANCHOR: postcard
    let mut buffer = [0; 64];
    let binary =
        postcard::to_slice(&report, &mut buffer).expect("a report fits 64 bytes");
    let size = binary.len();
    println!("serialize: postcard        {size:3} bytes  {}", hex(binary));
    let back: Report = postcard::from_bytes(binary).expect("it reads back");
    assert_eq!(back, report);
    // ANCHOR_END: postcard

    // ANCHOR: json_core
    let json: heapless::String<128> =
        serde_json_core::to_string(&report).expect("a report fits 128 bytes");
    println!("serialize: serde-json-core {:3} bytes  {json}", json.len());
    let (back, _) = serde_json_core::from_str::<Report>(&json).expect("it reads back");
    assert_eq!(back, report);
    // ANCHOR_END: json_core

    // ANCHOR: json_alloc
    let before = esp_alloc::HEAP.used();
    let text: String = serde_json::to_string(&report).expect("serde_json encodes");
    let held = esp_alloc::HEAP.used() - before;
    println!(
        "serialize: serde_json      {:3} bytes, {held} on the heap",
        text.len()
    );
    assert_eq!(text, json.as_str());
    let back: Report = serde_json::from_str(&text).expect("it reads back");
    assert_eq!(back, report);
    drop(text);
    // ANCHOR_END: json_alloc

    // ANCHOR: timing
    let postcard_us = time_rounds(|| {
        let _ = postcard::to_slice(&report, &mut buffer);
    });
    let json_core_us = time_rounds(|| {
        let _ = serde_json_core::to_string::<_, 128>(&report);
    });
    let json_alloc_us = time_rounds(|| {
        let _ = serde_json::to_string(&report);
    });
    println!(
        "serialize: {ROUNDS} encodings take {postcard_us} / {json_core_us} / \
         {json_alloc_us} µs"
    );
    println!(
        "serialize: heap peak {} bytes",
        esp_alloc::HEAP.stats().max_usage
    );
    println!("serialize: done");
    // ANCHOR_END: timing
}
