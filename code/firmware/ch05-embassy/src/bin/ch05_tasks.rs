// harness: emulate exit-on="ch05_tasks: done" max-seconds=5 args="--script code/firmware/ch05-embassy/scripts/presses.txt" args-s3="--board atech14" args-s31="--board mosaico"
//! Chapter 5's program: Chapter 4's edge counter as three Embassy tasks on one core.
//! `blink` toggles an output from a `Ticker`, `button` counts debounced presses of a
//! button wired from GPIO 7 to ground, and `heartbeat` reports the time and the count
//! every half second. The main task ends the run after 3.25 seconds.
//!
//! From the repository's root, with the presses of `scripts/presses.txt`:
//!
//! `tools/fw.py s3 run -p ch05-embassy --bin ch05_tasks -- --board atech14 --script
//! code/firmware/ch05-embassy/scripts/presses.txt --exit-on "ch05_tasks: done"
//! --max-seconds 5` (or `s31` and `--board mosaico` for the ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::sync::atomic::{AtomicU32, Ordering};

use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Ticker, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{AnyPin, Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::peripherals::{FROM_CPU_INTR0, Peripherals, TIMG0};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

// The application descriptor that ESP-IDF's second-stage bootloader looks
// for in every image.
esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: board
/// What this program takes from the chip.
struct Board {
    /// A push button from GPIO 7 to ground, as in Chapter 4. On the ESP-Mosaico
    /// (S31) it is the AI key; on the S3 the `atech14` leaves GPIO 7 free.
    button: AnyPin<'static>,
    /// The output to blink: GPIO 21, a free pin on the `atech14` (S3), or GPIO 8,
    /// the ESP-Mosaico's vibration motor (S31).
    blink: AnyPin<'static>,
    /// The timer group whose first timer drives esp-rtos and Embassy's time.
    timg0: TIMG0<'static>,
    /// The software interrupt esp-rtos uses to switch between threads.
    sw_interrupt: FROM_CPU_INTR0<'static>,
}

impl From<Peripherals> for Board {
    fn from(peripherals: Peripherals) -> Self {
        Self {
            button: peripherals.GPIO7.into(),
            #[cfg(feature = "s3")]
            blink: peripherals.GPIO21.into(),
            #[cfg(feature = "s31")]
            blink: peripherals.GPIO8.into(),
            timg0: peripherals.TIMG0,
            sw_interrupt: peripherals.FROM_CPU_INTR0,
        }
    }
}
// ANCHOR_END: board

// ANCHOR: shared
/// How often the blink task toggles its output.
const BLINK_PERIOD: Duration = Duration::from_millis(250);
/// How often the heartbeat reports.
const HEARTBEAT_PERIOD: Duration = Duration::from_millis(500);
/// A press is a low level that lasts this long; a shorter one is a bounce.
const DEBOUNCE: Duration = Duration::from_millis(20);
/// How long the main task lets the others run before it reports and stops: six
/// heartbeats, and a quarter of a second more.
const RUN_TIME: Duration = Duration::from_millis(3_250);

/// Presses the button task has counted, for the others to read.
static PRESSES: AtomicU32 = AtomicU32::new(0);
// ANCHOR_END: shared

// ANCHOR: blink
#[embassy_executor::task]
async fn blink(mut output: Output<'static>) {
    let mut ticker = Ticker::every(BLINK_PERIOD);
    loop {
        ticker.next().await;
        output.toggle();
    }
}
// ANCHOR_END: blink

// ANCHOR: button
#[embassy_executor::task]
async fn button(mut input: Input<'static>) {
    loop {
        input.wait_for_low().await;
        let start = Instant::now();
        // Pressed, or bouncing? A press is still low when the debounce time is up.
        match select(input.wait_for_high(), Timer::after(DEBOUNCE)).await {
            Either::First(()) => {
                println!("button: bounce at {} ms, ignored", start.as_millis());
                continue;
            }
            Either::Second(()) => {}
        }
        let presses = PRESSES.fetch_add(1, Ordering::Relaxed) + 1;
        println!("button: press {presses} at {} ms", start.as_millis());
        input.wait_for_high().await;
    }
}
// ANCHOR_END: button

// ANCHOR: heartbeat
#[embassy_executor::task]
async fn heartbeat() {
    let mut ticker = Ticker::every(HEARTBEAT_PERIOD);
    loop {
        ticker.next().await;
        println!(
            "heartbeat: {} ms, {} presses",
            Instant::now().as_millis(),
            PRESSES.load(Ordering::Relaxed)
        );
    }
}
// ANCHOR_END: heartbeat

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let board = Board::from(peripherals);
    let timg0 = TimerGroup::new(board.timg0);
    esp_rtos::start(timg0.timer0, board.sw_interrupt);
    println!(
        "ch05_tasks: on the {}, the clock reads {} ms",
        esp_hal::chip!(),
        Instant::now().as_millis()
    );

    let input = Input::new(board.button, InputConfig::default().with_pull(Pull::Up));
    let output = Output::new(board.blink, Level::Low, OutputConfig::default());

    // A task's pool holds one instance unless `pool_size` says otherwise: a
    // second call of the same task function would return `SpawnError::Busy`.
    spawner.spawn(blink(output).expect("blink is spawned once"));
    spawner.spawn(button(input).expect("button is spawned once"));
    spawner.spawn(heartbeat().expect("heartbeat is spawned once"));

    Timer::after(RUN_TIME).await;
    println!(
        "ch05_tasks: {} presses at {} ms",
        PRESSES.load(Ordering::Relaxed),
        Instant::now().as_millis()
    );
    // Last, and on a line of its own: `--exit-on` stops the run at these words.
    println!("ch05_tasks: done");
}
// ANCHOR_END: main
