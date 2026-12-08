// harness: emulate exit-on="late_frames: done" max-seconds=20
//! A display loop that should wake every 33 ms, on the same chip as a
//! computation that does not yield: a TLS handshake's elliptic-curve work.
//! First the loop shares the thread-mode executor with it, and the handshakes
//! make frames late; then it runs on an interrupt executor, which preempts them.

#![no_std]
#![no_main]

use ch22_cores::now_us;
use ch22_cores_logic::{FrameClock, Handshake, Report};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Ticker, Timer};
use esp_backtrace as _;
use esp_hal::interrupt::Priority;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_rtos::embassy::InterruptExecutor;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

/// A frame every 33 ms: a display drawn at 30 frames a second.
const PERIOD_MS: u64 = 33;
/// Later than this, a viewer may see the frame come late.
const TOLERANCE_US: u64 = 2_000;
/// Two seconds of frames.
const FRAMES: u32 = 60;

/// The display loop's report, when its frames are done.
static DONE: Signal<CriticalSectionRawMutex, Report> = Signal::new();

// ANCHOR: display_loop
/// A display loop without the drawing: it wakes for every frame, notes how
/// late it woke, and prints the frames that came late.
#[embassy_executor::task]
async fn display_loop(executor: &'static str) {
    let start = Instant::now();
    let mut ticker = Ticker::every(Duration::from_millis(PERIOD_MS));
    ticker.reset_at(start);
    let mut clock = FrameClock::new(start.as_micros(), PERIOD_MS * 1000, TOLERANCE_US);
    for frame in 1..=FRAMES {
        ticker.next().await;
        // The frame would be drawn here (Chapters 11 to 17).
        if let Some(late_us) = clock.woke(now_us()) {
            println!(
                "late_frames: {executor}: frame {frame} woke {} ms late",
                late_us / 1000
            );
        }
    }
    DONE.signal(clock.report());
}
// ANCHOR_END: display_loop

// ANCHOR: handshakes
/// Two handshakes 400 ms apart, as a device that connects to two servers.
async fn handshakes(handshake: &Handshake) {
    for _ in 0..2 {
        Timer::after_millis(400).await;
        if let Err(error) = handshake.run() {
            println!("late_frames: handshake failed: {error}");
        }
    }
}
// ANCHOR_END: handshakes

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // ANCHOR: alone
    let Ok(handshake) = Handshake::new() else {
        println!("late_frames: the fixed keys are not valid");
        return;
    };
    let start = Instant::now();
    let _ = handshake.run();
    println!(
        "late_frames: one handshake computes for {} ms on the {}",
        start.elapsed().as_millis(),
        esp_hal::chip!()
    );
    // ANCHOR_END: alone

    // ANCHOR: thread_mode
    spawner.spawn(display_loop("thread mode").expect("one display loop"));
    handshakes(&handshake).await;
    println!("late_frames: thread mode: {}", DONE.wait().await);
    // ANCHOR_END: thread_mode

    // ANCHOR: interrupt_mode
    static HIGH: StaticCell<InterruptExecutor<2>> = StaticCell::new();
    let high = HIGH.init(InterruptExecutor::new(peripherals.FROM_CPU_INTR2));
    let high_spawner = high.start(Priority::Priority2);
    high_spawner.spawn(display_loop("interrupt executor").expect("one display loop"));
    handshakes(&handshake).await;
    println!("late_frames: interrupt executor: {}", DONE.wait().await);
    // ANCHOR_END: interrupt_mode
    println!("late_frames: done");
}
