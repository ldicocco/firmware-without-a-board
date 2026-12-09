// harness: emulate chips=s3 exit-on="ch15_two_fingers: done" max-seconds=10 args="--board waveshare-amoled175 --flash-mb 16 --psram-mb 8 --script code/firmware/ch15-touch/scripts/two-fingers.txt"
//! Chapter 15: two fingers from a script, on Waveshare's ESP32-S3-Touch-AMOLED-1.75,
//! whose CST9217 reports two contacts, each with its number. The script spreads two
//! fingers apart and lifts the second before the first. The program wakes on the
//! controller's interrupt line, prints the fingers whenever one lands or lifts, and
//! prints each finger's stroke when it lifts (ESP32-S3 only: the S31's board has a
//! CST9220 that esp32sim gives one finger).
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch15-touch --bin ch15_two_fingers -- --board
//! waveshare-amoled175 --flash-mb 16 --psram-mb 8 --script
//! code/firmware/ch15-touch/scripts/two-fingers.txt`

#![no_std]
#![no_main]

use ch15_touch::amoled175;
use ch15_touch::sampler::Report;
use ch15_touch_logic::Tracer;
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, with_deadline};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the program follows the glass.
const RUN_TIME: Duration = Duration::from_secs(3);

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch15_two_fingers: on the {}", esp_hal::chip!());

    let mut board =
        match amoled175::start(ch15_touch::amoled175_touch!(peripherals)).await {
            Ok(board) => board,
            Err(error) => panic!("no touch: {error}"),
        };
    println!("touch: {}", board.about);
    println!("ready: {} s", RUN_TIME.as_secs());

    // ANCHOR: loop
    let mut tracer = Tracer::new();
    let mut last = Report::default();
    let mut reports = 0_u32;
    let deadline = Instant::now() + RUN_TIME;
    // Between touches the sampler sleeps on the interrupt line, so the deadline
    // ends the wait, not a check between reports.
    while with_deadline(deadline, board.touch.wait()).await.is_ok() {
        let report = match board.touch.read().await {
            Ok(report) => report,
            Err(error) => {
                println!("touch: {error}");
                continue;
            }
        };
        reports += 1;
        // A finger landed or lifted: the IDs changed, not only the places.
        if !report.ids().eq(last.ids()) {
            println!("fingers: {report}");
        }
        for stroke in tracer.update(&report.points).ended {
            println!("{stroke}");
        }
        last = report;
    }
    // ANCHOR_END: loop
    println!(
        "two fingers: {reports} reports, {} strokes",
        tracer.strokes()
    );
    println!("ch15_two_fingers: done");
}
