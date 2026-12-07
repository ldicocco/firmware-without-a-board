// harness: emulate chips=s3 exit-on="(sampled at 6000 ms)" max-seconds=10 args="--board custom --device 0:0x48:tmp102"
//! Chapter 10: a program written to be tested. The Lab Monitor's over-temperature
//! alarm, fed by the TMP102 of Chapter 9: four reads a second, smoothed, checked
//! against two limits, and a sensor that stops answering. Every decision is in
//! `ch10-testing-logic`, tested on the host; this program only reads, times and
//! prints, and it runs until the chip is switched off. Chapter 10's emulated tests
//! heat the thermometer and unplug it while the program runs.
//!
//! From the repository's root, on the S3 (the `custom` board is the S3's only):
//! `tools/fw.py s3 run -p ch10-testing --bin ch10_alarm -- --board custom
//! --device 0:0x48:tmp102 --max-seconds 10`

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use ch06_sensor_pipeline_logic::{Temperature, Threshold};
use ch09_tmp102::{Address, Tmp102};
use ch10_testing_logic::Monitor;
use embassy_executor::Spawner;
use embassy_time::{Duration, Ticker};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// The alarm: raised above 28 °C, cleared below 27 °C, as in Chapter 6.
const RAISE_ABOVE: Temperature = Temperature::from_centi(2800);
const CLEAR_BELOW: Temperature = Temperature::from_centi(2700);

/// Four reads a second; a reading printed every two seconds.
const PERIOD_MS: u32 = 250;
const REPORT_EVERY_MS: u32 = 2000;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // ANCHOR: pins
    // Where each chip's board wires I2C0: GPIO8 and GPIO9 on the S3, as in
    // Chapter 9; GPIO56 and GPIO3, the Mosaico's, on the S31.
    #[cfg(feature = "s3")]
    let (sda, scl) = (peripherals.GPIO8, peripherals.GPIO9);
    #[cfg(feature = "s31")]
    let (sda, scl) = (peripherals.GPIO56, peripherals.GPIO3);
    // ANCHOR_END: pins
    let config = Config::default().with_frequency(Rate::from_khz(400));
    let i2c = I2c::new(peripherals.I2C0, config)
        .expect("400 kHz is a valid frequency")
        .with_sda(sda)
        .with_scl(scl)
        .into_async();

    let threshold = Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
    println!(
        "ch10_alarm: on the {}, alarm above {}, cleared below {}",
        esp_hal::chip!(),
        threshold.raise_above(),
        threshold.clear_below()
    );

    // ANCHOR: loop
    let mut tmp102 = Tmp102::new(i2c, Address::Ground);
    let mut monitor = Monitor::new(threshold);
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
    let mut at_ms: u32 = 0;
    loop {
        ticker.next().await;
        // Wraps after 49 days, as every `u32` millisecond count does.
        at_ms = at_ms.wrapping_add(PERIOD_MS);
        match tmp102.temperature().await {
            Ok(temperature) => {
                let measured = monitor.measured(at_ms, temperature);
                if measured.recovered {
                    println!("sensor back: {}", measured.reading);
                }
                if let Some(alarm) = measured.alarm {
                    println!("{alarm}");
                }
                if at_ms.is_multiple_of(REPORT_EVERY_MS) {
                    println!("reading: {}", measured.reading);
                }
            }
            Err(error) => {
                if monitor.missed() {
                    println!("sensor lost at {at_ms} ms: {error}");
                }
            }
        }
    }
    // ANCHOR_END: loop
}
