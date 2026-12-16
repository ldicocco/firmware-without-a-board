// harness: emulate chips=s3 exit-on="ch17_dashboard: done" max-seconds=40 screen=ch17-dashboard args="--script code/firmware/ch17-lvgl/scripts/dashboard.txt" args-s3="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8"
//! Chapter 17: the Lab Monitor's dashboard on Waveshare's 4-inch board. A lab task
//! runs the simulated lab one minute a second, from 09:00, and publishes every
//! reading and every change of its alarms; a thermal task publishes the bench's
//! thermal image five times a second. The dashboard shows them on five tabs and
//! sends back what the user does. The script visits each tab, acknowledges an
//! alarm, types a new limit and disarms the alarms.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch17-lvgl --bin ch17_dashboard -- --board waveshare-lcd4b
//! --flash-mb 16 --psram-mb 8 --script code/firmware/ch17-lvgl/scripts/dashboard.txt
//! --tft-png dashboard.png`

#![no_std]
#![no_main]

use ch17_lab_model::{Bench, History, scene};
use ch17_lab_ui::{
    CommandChannel, CommandReceiver, Dashboard, Links, PoolSignal, ReadingChannel,
    ReadingSender, StateSignal, ThermalSignal,
};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Ticker};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use oxivgl::view::RenderConfig;

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: settings
/// The simulated lab's seed; the alarm above 28 °C, armed.
const SEED: u32 = 17;
const LIMIT: i32 = 2800;
const ARMED: bool = true;

/// One minute of the lab each second, from 09:00 to 09:15.
const MINUTE: Duration = Duration::from_secs(1);
const MINUTES: u32 = 16;
/// The thermal sensor's frames, five a second.
const FRAME: Duration = Duration::from_millis(200);
// ANCHOR_END: settings

// ANCHOR: links
static READINGS: ReadingChannel = Channel::new();
static STATE: StateSignal = Signal::new();
static THERMAL: ThermalSignal = Signal::new();
static COMMANDS: CommandChannel = Channel::new();
static POOL: PoolSignal = Signal::new();
// ANCHOR_END: links

// ANCHOR: lab
/// Runs the lab: each minute, the readings for the chart and any alarm the
/// readings raised or cleared; between minutes, the panel's commands, at once.
/// After every change it publishes the alarms and settings.
#[embassy_executor::task]
async fn lab(mut bench: Bench, readings: ReadingSender, commands: CommandReceiver) {
    let mut ticker = Ticker::every(MINUTE);
    let mut minutes = 0;
    while minutes < MINUTES {
        match select(ticker.next(), commands.receive()).await {
            Either::First(()) => {
                minutes += 1;
                let (sample, events) = bench.tick();
                for event in &events {
                    println!("lab: {event}");
                }
                if readings.try_send(sample).is_err() {
                    println!("lab: the panel missed {}", sample.minute);
                }
                if !events.is_empty() {
                    STATE.signal(bench.state());
                }
            }
            Either::Second(command) => {
                if bench.apply(command) {
                    println!("lab: {command}");
                    STATE.signal(bench.state());
                }
            }
        }
    }
    if let Some(pool) = POOL.try_take() {
        println!(
            "lvgl: pool {} of {} bytes in use, at most {}",
            pool.used, pool.size, pool.peak
        );
    }
    println!("ch17_dashboard: done");
}

/// The thermal sensor: a new frame five times a second.
#[embassy_executor::task]
async fn thermal() {
    let start = Instant::now();
    let mut ticker = Ticker::every(FRAME);
    loop {
        let at_ms = u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX);
        THERMAL.signal(scene(at_ms));
        ticker.next().await;
    }
}
// ANCHOR_END: lab

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch17_dashboard: on the {}", esp_hal::chip!());

    let parts = ch16_lvgl::board_parts!(peripherals);
    let lvgl =
        ch16_lvgl::start(parts, peripherals.FROM_CPU_INTR1).expect("LVGL starts");

    // The hour before 09:00, for the chart; then the lab runs on its own.
    let mut bench = Bench::new(SEED, LIMIT, ARMED);
    let mut history = History::new();
    bench.backfill(&mut history);
    let initial = bench.state();
    spawner.spawn(lab(bench, READINGS.sender(), COMMANDS.receiver()).expect("one lab"));
    spawner.spawn(thermal().expect("one thermal task"));

    let dashboard = Dashboard::new(Links {
        readings: READINGS.receiver(),
        state: &STATE,
        thermal: &THERMAL,
        commands: COMMANDS.sender(),
        pool: &POOL,
        history,
        initial,
    });
    // Held while the UI runs: dropping it would remove LVGL's input device.
    let _pointer = lvgl.pointer;
    lvgl.ui.run(dashboard, RenderConfig::default()).await
}
// ANCHOR_END: main
