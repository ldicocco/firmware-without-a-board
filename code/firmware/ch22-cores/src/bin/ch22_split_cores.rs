// harness: emulate exit-on="split: done" max-seconds=20
//! The display loop on the second core, sensors and handshakes on the first,
//! a `Watch` and a `Channel` between them, and how busy each core was.

#![no_std]
#![no_main]

use ch22_cores::{LoadCell, Meter, now_us};
use ch22_cores_logic::{FrameClock, Handshake, Report};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::watch::Watch;
use embassy_time::{Duration, Instant, Ticker, Timer};
use esp_backtrace as _;
use esp_hal::system::{Cpu, Stack};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_rtos::embassy::Executor;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

const PERIOD_MS: u64 = 33;
const TOLERANCE_US: u64 = 2_000;

// ANCHOR: shared
/// One reading of the (pretend) sensors.
#[derive(Clone, Copy, Debug, Default)]
struct Reading {
    n: u32,
    centi_celsius: i32,
}

impl core::fmt::Display for Reading {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let (whole, hundredths) = (self.centi_celsius / 100, self.centi_celsius % 100);
        write!(f, "reading {} ({whole}.{hundredths:02} C)", self.n)
    }
}

/// The latest reading: the sensors on core 0 send, the display on core 1 reads.
static READINGS: Watch<CriticalSectionRawMutex, Reading, 2> = Watch::new();
/// Once a second, the display's frame report and the reading it showed.
static UI_REPORTS: Channel<CriticalSectionRawMutex, (Report, Reading), 4> =
    Channel::new();
/// How busy each core's executor is.
static CORE0: LoadCell = LoadCell::new();
static CORE1: LoadCell = LoadCell::new();
// ANCHOR_END: shared

// ANCHOR: ui
/// Core 1: the display loop, with nothing else on its core.
#[embassy_executor::task]
async fn ui() {
    println!("split: the display loop runs on {:?}", Cpu::current());
    let start = Instant::now();
    let mut ticker = Ticker::every(Duration::from_millis(PERIOD_MS));
    ticker.reset_at(start);
    let mut clock = FrameClock::new(start.as_micros(), PERIOD_MS * 1000, TOLERANCE_US);
    let mut shown = Reading::default();
    let mut frame: u32 = 0;
    loop {
        ticker.next().await;
        frame = frame.wrapping_add(1);
        // What the frame would draw: the latest reading, without waiting.
        if let Some(reading) = READINGS.try_get() {
            shown = reading;
        }
        if let Some(late_us) = clock.woke(now_us()) {
            println!("split: frame {frame} woke {} ms late", late_us / 1000);
        }
        if frame.is_multiple_of(30) {
            UI_REPORTS.send((clock.report(), shown)).await;
        }
    }
}
// ANCHOR_END: ui

// ANCHOR: core0_tasks
/// Core 0: a reading every 100 ms.
#[embassy_executor::task]
async fn sensors() {
    let sender = READINGS.sender();
    let mut ticker = Ticker::every(Duration::from_millis(100));
    let mut n: u32 = 0;
    loop {
        ticker.next().await;
        n = n.wrapping_add(1);
        let centi_celsius = 2150 + i32::try_from(n % 10).unwrap_or(0);
        sender.send(Reading { n, centi_celsius });
    }
}

/// Core 0: a handshake 700 ms after the last one ended, as a device that
/// reconnects often.
#[embassy_executor::task]
async fn network(handshake: Handshake) {
    loop {
        Timer::after_millis(700).await;
        let start = Instant::now();
        match handshake.run() {
            Ok(_) => {
                println!("split: a handshake took {} ms", start.elapsed().as_millis())
            }
            Err(error) => println!("split: handshake failed: {error}"),
        }
    }
}

/// Core 0: what the display reported, and each core's load, once a second.
#[embassy_executor::task]
async fn report() {
    for second in 1..=3 {
        let (frames, shown) = UI_REPORTS.receive().await;
        println!(
            "split: {second} s: core 0 busy {}, core 1 busy {}",
            CORE0.take(),
            CORE1.take()
        );
        println!("split: {second} s: display {frames}, showing {shown}");
    }
    println!("split: done");
}
// ANCHOR_END: core0_tasks

// ANCHOR: main
#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("split: main runs on {:?}", Cpu::current());

    static STACK: StaticCell<Stack<8192>> = StaticCell::new();
    let stack = STACK.init(Stack::new());
    esp_rtos::start_second_core(
        peripherals.CPU_CTRL,
        peripherals.FROM_CPU_INTR1,
        stack,
        || {
            static EXECUTOR: StaticCell<Executor> = StaticCell::new();
            EXECUTOR.init(Executor::new()).run_with_callbacks(
                |spawner| spawner.spawn(ui().expect("one display loop")),
                Meter(&CORE1),
            )
        },
    );

    let handshake = Handshake::new().expect("the fixed keys are valid");
    static EXECUTOR: StaticCell<Executor> = StaticCell::new();
    EXECUTOR.init(Executor::new()).run_with_callbacks(
        |spawner| {
            spawner.spawn(sensors().expect("one sensors task"));
            spawner.spawn(network(handshake).expect("one network task"));
            spawner.spawn(report().expect("one report task"));
        },
        Meter(&CORE0),
    )
}
// ANCHOR_END: main
