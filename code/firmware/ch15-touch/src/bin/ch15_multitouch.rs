// harness: emulate chips=s3 exit-on="ch15_multitouch: done" max-seconds=10 args="--board custom --device 0:0x38:ft5x06"
//! Chapter 15: an FT5x06 on esp32sim's `custom` board, the one controller of the
//! four that reports more than one finger. The program polls it for three seconds,
//! prints the fingers whenever they change, and prints each finger's stroke when it
//! lifts. The CLI gives this controller no input at the pinned revision of
//! esp32sim, so a run of its own sees no finger; the emulated test in
//! `firmware-tests` places two (ESP32-S3 only).
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch15-touch --bin ch15_multitouch -- --board custom
//! --device 0:0x38:ft5x06`

#![no_std]
#![no_main]

use ch15_touch::sampler::{Report, Sampler, Wake};
use ch15_touch_logic::{Ft5x06, TouchController, Tracer, Transform, ft5x06};
use core::fmt;
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant};
use embedded_graphics::prelude::Size;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the program watches the glass.
const RUN_TIME: Duration = Duration::from_secs(3);
/// The panel the controller sits on: 320 × 480, as on many 3.5-inch modules.
const PANEL: (u16, u16) = (320, 480);

/// The fingers of a report, for the console.
struct Fingers<'a>(&'a Report);

impl fmt::Display for Fingers<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.points.is_empty() {
            return f.write_str("none");
        }
        for (index, (id, point)) in self.0.points.iter().enumerate() {
            let separator = if index == 0 { "" } else { ", " };
            write!(f, "{separator}#{id} ({}, {})", point.x, point.y)?;
        }
        Ok(())
    }
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch15_multitouch: on the {}", esp_hal::chip!());

    let i2c = I2c::new(
        peripherals.I2C0,
        Config::default().with_frequency(Rate::from_khz(400)),
    )
    .expect("a valid I²C configuration")
    .with_sda(peripherals.GPIO8)
    .with_scl(peripherals.GPIO9)
    .into_async();
    let ft5x06 = match Ft5x06::new(i2c, ft5x06::ADDRESS, PANEL).await {
        Ok(ft5x06) => ft5x06,
        Err(error) => panic!("no FT5x06: {error}"),
    };
    println!("touch: FT5x06 family, chip {:#04x}, polled", ft5x06.chip());
    let (width, height) = ft5x06.resolution();
    let transform = Transform::new(PANEL, Size::new(width.into(), height.into()));
    let mut touch = Sampler::new(ft5x06, Wake::poll(), transform);
    println!("ready: {} s", RUN_TIME.as_secs());

    // ANCHOR: loop
    let mut tracer = Tracer::new();
    let mut last = Report::default();
    let mut reports = 0_u32;
    let deadline = Instant::now() + RUN_TIME;
    while Instant::now() < deadline {
        let report = match touch.next().await {
            Ok(report) => report,
            Err(error) => {
                println!("touch: {error}");
                continue;
            }
        };
        reports += 1;
        if report.points != last.points {
            println!("fingers: {}", Fingers(&report));
        }
        for stroke in tracer.update(&report.points).ended {
            println!("{stroke}");
        }
        last = report;
    }
    // ANCHOR_END: loop
    println!(
        "multitouch: {reports} reports, {} strokes",
        tracer.strokes()
    );
    println!("ch15_multitouch: done");
}
