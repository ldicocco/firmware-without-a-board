// harness: emulate exit-on="ch16_widgets: done" max-seconds=20 screen=ch16-widgets args="--script code/firmware/ch16-lvgl/scripts/widgets.txt" args-s3="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8" args-s31="--board mosaico"
//! Chapter 16: the Lab Monitor's bench panel. A sensor task follows Chapter 6's
//! heater profile and publishes each smoothed reading; the panel shows it, and
//! sends back the alarm's limit from a slider and whether it is armed from a
//! switch. The script drags the limit down, then disarms the alarm and arms it
//! again.
//!
//! From the repository's root, on the ESP-Mosaico (or `s3` and `--board
//! waveshare-lcd4b --flash-mb 16 --psram-mb 8` for the ESP32-S3):
//! `tools/fw.py s31 run -p ch16-lvgl --bin ch16_widgets -- --board mosaico
//! --script code/firmware/ch16-lvgl/scripts/widgets.txt --tft-png widgets.png`

#![no_std]
#![no_main]

use ch06_sensor_pipeline_logic::Temperature;
use ch16_lab_ui::{
    Bench, BenchSensor, Links, SettingChannel, SettingReceiver, StatusSignal,
};
use embassy_executor::Spawner;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Ticker};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use oxivgl::view::RenderConfig;

esp_bootloader_esp_idf::esp_app_desc!();

/// A sample every 100 ms, for five seconds of the heater profile.
const PERIOD_MS: u32 = 100;
const RUN_MS: u32 = 5000;

/// The settings the program starts with: armed, above 28 °C.
const LIMIT: Temperature = Temperature::from_centi(2800);
const ARMED: bool = true;

// ANCHOR: links
/// The sensor task's latest status, for the panel.
static STATUS: StatusSignal = Signal::new();
/// The panel's settings, for the sensor task.
static SETTINGS: SettingChannel = Channel::new();
// ANCHOR_END: links

// ANCHOR: sensor
/// Samples the bench's sensor ten times a second and publishes each status.
/// Before each sample it applies the settings the panel sent.
#[embassy_executor::task]
async fn sensor(settings: SettingReceiver) {
    let mut bench = BenchSensor::new(LIMIT, ARMED);
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
    for at_ms in (0..=RUN_MS / PERIOD_MS).map(|n| n * PERIOD_MS) {
        ticker.next().await;
        while let Ok(setting) = settings.try_receive() {
            bench.apply(setting);
            println!("sensor: {setting} at {at_ms} ms");
        }
        let (status, alarm) = bench.sample(at_ms);
        if let Some(alarm) = alarm {
            println!("sensor: {alarm}");
        }
        STATUS.signal(status);
    }
    println!("ch16_widgets: done");
}
// ANCHOR_END: sensor

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch16_widgets: on the {}", esp_hal::chip!());

    let parts = ch16_lvgl::board_parts!(peripherals);
    let lvgl =
        ch16_lvgl::start(parts, peripherals.FROM_CPU_INTR1).expect("LVGL starts");
    spawner.spawn(sensor(SETTINGS.receiver()).expect("one sensor task"));

    let bench = Bench::new(Links {
        status: &STATUS,
        settings: SETTINGS.sender(),
        limit: LIMIT,
        armed: ARMED,
    });
    // Held while the UI runs: dropping it would remove LVGL's input device.
    let _pointer = lvgl.pointer;
    lvgl.ui.run(bench, RenderConfig::default()).await
}
// ANCHOR_END: main
