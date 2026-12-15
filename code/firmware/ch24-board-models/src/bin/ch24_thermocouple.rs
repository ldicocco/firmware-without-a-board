// harness: emulate exit-on="ch24_thermocouple: done" max-seconds=10
//! Chapter 24: a K-type thermocouple's converter, a MAX31855, on SPI2, read by
//! DMA twice a second on either chip. Each read is one 32-bit transaction on
//! the converter's own chip select, a GPIO the program drives.
//!
//! On the command line, on `--board none`, nothing answers: MISO, pulled up,
//! reads all ones, which the driver knows is no converter; so does a real
//! board without the part. The tests put one there, with
//! code/host's `lab-board::ThermocoupleBoard`, a board model that watches chip
//! select and answers the transaction.
//!
//! From the repository's root: `tools/fw.py s3 run -p ch24-board-models --bin
//! ch24_thermocouple` (or `s31`).

#![no_std]
#![no_main]

use ch24_board_models::{start_thermocouple, thermocouple};
use ch24_board_models_logic::wiring::MAX31855;
use embassy_executor::Spawner;
use embassy_time::{Duration, Ticker};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How many readings the program takes, and how often: the converter starts
/// a new conversion when chip select rises, and one takes up to 100 ms.
const READINGS: u32 = 8;
const PERIOD: Duration = Duration::from_millis(500);

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch24_thermocouple: on the {}", esp_hal::chip!());

    let mut converter = match start_thermocouple(thermocouple!(peripherals)) {
        Ok(converter) => converter,
        Err(error) => panic!("thermocouple: {error}"),
    };
    println!(
        "thermocouple: MAX31855 on SPI2 with DMA, SCLK GPIO {}, MISO GPIO {}, CS GPIO {}",
        MAX31855.sclk, MAX31855.miso, MAX31855.cs
    );

    // ANCHOR: read
    let mut ticker = Ticker::every(PERIOD);
    for n in 1..=READINGS {
        ticker.next().await;
        match converter.read().await {
            Ok(reading) => println!("reading {n}: {reading}"),
            Err(error) => println!("reading {n}: {error}"),
        }
    }
    // ANCHOR_END: read
    println!("ch24_thermocouple: done");
}
