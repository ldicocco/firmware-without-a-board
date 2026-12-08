// harness: emulate exit-on="ch04_edge_counter: done" max-seconds=5 args="--script code/firmware/ch04-interrupts/scripts/presses.txt"
//! Chapter 4's program: a GPIO interrupt counts the falling edges on GPIO 7, a timer
//! interrupt asks for a report every half second, and the main loop sleeps in between.
//!
//! From the repository's root, on a bare module, with a script that presses a button
//! wired from GPIO 7 to ground:
//!
//! `tools/fw.py s3 run -p ch04-interrupts --bin ch04_edge_counter -- --script
//! code/firmware/ch04-interrupts/scripts/presses.txt --exit-on
//! "ch04_edge_counter: done" --max-seconds 5` (or `s31` for the ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering};

use critical_section::Mutex;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Event, Input, InputConfig, Io, Pull};
use esp_hal::interrupt::{self, Priority};
use esp_hal::time::{Duration, Instant};
use esp_hal::timer::PeriodicTimer;
use esp_hal::timer::systimer::SystemTimer;
use esp_hal::{Blocking, handler};
use esp_println::println;

// The application descriptor that ESP-IDF's second-stage bootloader looks
// for in every image.
esp_bootloader_esp_idf::esp_app_desc!();

/// How often the timer asks for a report.
const REPORT_PERIOD: Duration = Duration::from_millis(500);
/// How many reports the program prints before it stops.
const REPORTS: u32 = 6;

// ANCHOR: statics
/// Falling edges on the button's pin, counted by the GPIO handler.
static EDGES: AtomicU32 = AtomicU32::new(0);
/// Report periods that have ended, counted by the timer handler.
static TICKS: AtomicU32 = AtomicU32::new(0);

/// The button's driver: `main` creates it, the GPIO handler clears its interrupt.
static BUTTON: Mutex<RefCell<Option<Input<'static>>>> = Mutex::new(RefCell::new(None));
/// The timer's driver: `main` creates it, the timer handler clears its interrupt.
static TIMER: Mutex<RefCell<Option<PeriodicTimer<'static, Blocking>>>> =
    Mutex::new(RefCell::new(None));
// ANCHOR_END: statics

// ANCHOR: on_edge
/// Runs when a GPIO pin that listens for an event has seen it.
#[handler(priority = Priority::Priority2)]
fn on_edge() {
    critical_section::with(|cs| {
        let mut button = BUTTON.borrow_ref_mut(cs);
        // `None` until `main` has stored the driver; then there is nothing to clear.
        if let Some(button) = button.as_mut()
            && button.is_interrupt_set()
        {
            button.clear_interrupt();
            EDGES.fetch_add(1, Ordering::Relaxed);
        }
    });
}
// ANCHOR_END: on_edge

// ANCHOR: on_tick
/// Runs when the timer's alarm fires, once per report period.
#[handler]
fn on_tick() {
    critical_section::with(|cs| {
        if let Some(timer) = TIMER.borrow_ref_mut(cs).as_mut() {
            timer.clear_interrupt();
        }
    });
    TICKS.fetch_add(1, Ordering::Relaxed);
}
// ANCHOR_END: on_tick

#[esp_hal::main]
fn main() -> ! {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    println!(
        "ch04_edge_counter on the {}: counting falling edges on GPIO 7",
        esp_hal::chip!()
    );

    // ANCHOR: setup_gpio
    let mut io = Io::new(peripherals.IO_MUX);
    io.set_interrupt_handler(on_edge);

    let mut button = Input::new(
        peripherals.GPIO7,
        InputConfig::default().with_pull(Pull::Up),
    );
    critical_section::with(|cs| {
        button.listen(Event::FallingEdge);
        BUTTON.borrow_ref_mut(cs).replace(button);
    });
    // ANCHOR_END: setup_gpio

    // ANCHOR: setup_timer
    let systimer = SystemTimer::new(peripherals.SYSTIMER);
    let mut timer = PeriodicTimer::new(systimer.alarm0);
    timer.set_interrupt_handler(on_tick);
    let start = Instant::now();
    timer
        .start(REPORT_PERIOD)
        .expect("half a second fits the timer's counter");
    critical_section::with(|cs| {
        timer.listen();
        TIMER.borrow_ref_mut(cs).replace(timer);
    });
    // ANCHOR_END: setup_timer

    // ANCHOR: main_loop
    let mut wakeups: u32 = 0;
    let mut reported = 0;
    for report in 1..=REPORTS {
        // Sleep until the timer handler has counted this report's period.
        while TICKS.load(Ordering::Relaxed) < report {
            interrupt::wait_for_interrupt();
            wakeups += 1;
        }
        let edges = EDGES.load(Ordering::Relaxed);
        println!(
            "report {report} at {} ms: edges {edges} (+{}), wake-ups {wakeups}",
            start.elapsed().as_millis(),
            edges - reported
        );
        reported = edges;
    }
    // ANCHOR_END: main_loop

    // ANCHOR: stop
    // `main` gave the timer away; to stop it, it has to borrow it back.
    critical_section::with(|cs| {
        if let Some(timer) = TIMER.borrow_ref_mut(cs).as_mut() {
            timer.unlisten();
            timer.cancel().expect("the timer is running");
        }
    });
    println!(
        "ch04_edge_counter: done, {} edges",
        EDGES.load(Ordering::Relaxed)
    );
    // ANCHOR_END: stop

    loop {
        interrupt::wait_for_interrupt();
    }
}
