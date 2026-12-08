// harness: emulate exit-on="ch15_gestures: done" max-seconds=25 screen=ch15-gestures args="--script code/firmware/ch15-touch/scripts/gestures.txt" args-s3="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8" args-s31="--board mosaico"
//! Chapter 15: gestures turn the Lab Monitor's pages. A touch task samples the
//! controller and runs the gesture recognizer; each gesture goes through a channel
//! to the main task, which applies it to the pages and redraws them. A swipe to
//! the left shows the next page, a long press locks the pages against swipes, and
//! a tap leaves a mark. After four seconds without a gesture the program stops.
//!
//! On the S3, Waveshare's 4-inch board: its GT911 is polled, on the I²C bus that
//! woke the RGB panel. On the S31, the ESP-Mosaico: its CST9220 has an interrupt
//! line. From the repository's root:
//! `tools/fw.py s3 run -p ch15-touch --bin ch15_gestures -- --board
//! waveshare-lcd4b --flash-mb 16 --psram-mb 8 --script
//! code/firmware/ch15-touch/scripts/gestures.txt`

#![no_std]
#![no_main]

use ch15_touch_logic::{Gesture, Pages, Recognizer};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Sender};
use embassy_time::{Duration, with_timeout};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

#[cfg(feature = "s3")]
use ch15_touch::{lcd4b as board, lcd4b_board as board_parts};
#[cfg(feature = "s31")]
use ch15_touch::{mosaico as board, mosaico_board as board_parts};

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the program waits for another gesture before it stops.
const IDLE_END: Duration = Duration::from_secs(4);

// ANCHOR: channel
/// Gestures, from the touch task to the user interface. Four is plenty: a person
/// makes a few gestures a second, and the interface takes each in milliseconds.
static GESTURES: Channel<CriticalSectionRawMutex, Gesture, 4> = Channel::new();
// ANCHOR_END: channel

// ANCHOR: touch_task
/// Samples the controller and turns its reports into gestures. The task owns the
/// controller, and with it the I²C bus: nothing else needs either.
#[embassy_executor::task]
async fn touch_task(
    mut touch: board::Touch,
    gestures: Sender<'static, CriticalSectionRawMutex, Gesture, 4>,
) {
    let mut recognizer = Recognizer::default();
    loop {
        match touch.next().await {
            Ok(report) => {
                if let Some(gesture) = recognizer.update(report.sample()) {
                    println!("gesture: {gesture}");
                    gestures.send(gesture).await;
                }
            }
            Err(error) => println!("touch: {error}"),
        }
    }
}
// ANCHOR_END: touch_task

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch15_gestures: on the {}", esp_hal::chip!());

    // ANCHOR: main
    let board::Board {
        mut screen,
        touch,
        about,
    } = board::start(board_parts!(peripherals))
        .await
        .expect("the board starts");
    println!("touch: {about}");
    let size = screen.size();
    let mut pages = Pages::new();
    screen
        .show(&pages.view(size))
        .await
        .expect("the first page");
    spawner.spawn(touch_task(touch, GESTURES.sender()).expect("one touch task"));
    println!("ready: {}", pages.page().title());

    let mut count = 0_u32;
    loop {
        let Ok(gesture) = with_timeout(IDLE_END, GESTURES.receive()).await else {
            if count > 0 {
                break;
            }
            continue;
        };
        count += 1;
        println!("pages: {}", pages.apply(gesture));
        if let Err(error) = screen.show(&pages.view(size)).await {
            println!("display: {error}");
        }
    }
    // ANCHOR_END: main
    println!(
        "gestures: {count}, showing {}{}",
        pages.page().title(),
        if pages.is_locked() { ", locked" } else { "" }
    );
    println!("ch15_gestures: done");
}
