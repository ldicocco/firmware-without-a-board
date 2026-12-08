// harness: emulate exit-on="ch17_round_instrument: done" max-seconds=30 screen=ch17-round-instrument args-s3="--board waveshare-amoled18-v2 --flash-mb 16 --psram-mb 8 --imu-motion 1" args-s31="--board mosaico --imu-motion 1"
//! Chapter 17: a round instrument on a round AMOLED. A motion task reads the
//! board's sensors ten times a second and hands each reading to the face: a bubble
//! level, and on the ESP-Mosaico a compass. esp32sim's `--imu-motion 1` script
//! holds the board still for three seconds, then swings and tilts it.
//!
//! From the repository's root, on the S31:
//! `tools/fw.py s31 run -p ch17-lvgl --bin ch17_round_instrument -- --board mosaico
//! --imu-motion 1 --tft-png instrument.png`
//!
//! and on the S3: `tools/fw.py s3 run -p ch17-lvgl --bin ch17_round_instrument --
//! --board waveshare-amoled18-v2 --flash-mb 16 --psram-mb 8 --imu-motion 1
//! --tft-png instrument.png`

#![no_std]
#![no_main]

use ch17_lab_model::{Face, cardinal};
use ch17_lab_ui::{AttitudeSignal, Instrument};
use ch17_lvgl::motion::Sensors;
use ch17_lvgl::{CHIP, COMPASS, SIZE};
use embassy_executor::Spawner;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Ticker};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use oxivgl::view::RenderConfig;

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: settings
/// Ten readings a second, as the C demo takes them; a line on the console each
/// second, for eight seconds: the rest, then the first swing.
const PERIOD: Duration = Duration::from_millis(100);
const PER_LINE: u32 = 10;
const LINES: u32 = 8;

static ATTITUDE: AttitudeSignal = Signal::new();
// ANCHOR_END: settings

// ANCHOR: motion
/// Reads the sensors and hands each reading to the face, which takes the latest.
#[embassy_executor::task]
async fn motion(mut sensors: Sensors) {
    let mut ticker = Ticker::every(PERIOD);
    for reading in 1..=LINES * PER_LINE {
        ticker.next().await;
        let attitude = match sensors.read().await {
            Ok(attitude) => attitude,
            Err(error) => {
                println!("motion: {error}");
                continue;
            }
        };
        ATTITUDE.signal(attitude);
        if reading % PER_LINE == 0 {
            let face = Face::new(&attitude);
            let (x, y) = face.bubble;
            let second = reading / PER_LINE;
            match face.compass {
                Some(compass) => println!(
                    "{second} s: bubble ({x:+}, {y:+}), heading {}° {}",
                    compass.heading,
                    cardinal(compass.heading)
                ),
                None => {
                    println!("{second} s: bubble ({x:+}, {y:+}), roll {}°", face.roll)
                }
            }
        }
    }
    println!("ch17_round_instrument: done");
}
// ANCHOR_END: motion

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch17_round_instrument: on the {}", esp_hal::chip!());

    let parts = ch17_lvgl::instrument_parts!(peripherals);
    let ui = ch17_lvgl::start(parts.display, peripherals.FROM_CPU_INTR1);
    let sensors = match Sensors::new(parts.bus).await {
        Ok(sensors) => sensors,
        Err(error) => panic!("the motion sensors: {error}"),
    };
    spawner.spawn(motion(sensors).expect("one motion task"));

    let size = (i32::from(SIZE.0), i32::from(SIZE.1));
    let instrument = Instrument::new(&ATTITUDE, size, COMPASS, CHIP);
    ui.run(instrument, RenderConfig::default()).await
}
// ANCHOR_END: main
