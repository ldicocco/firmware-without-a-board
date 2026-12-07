// harness: emulate chips=s3 exit-on="ch09_tmp102: done" max-seconds=5 args="--board custom --device 0:0x48:tmp102"
//! Chapter 9: the TMP102 driver of this chapter against esp32sim's model of the
//! part. The program reads the configuration and the temperature, sets limits
//! that start and end the alert, switches to the extended format, converts once
//! in shutdown, and meets the driver's errors: a limit the format cannot hold and
//! an address where nothing answers. On esp32sim's `custom` board (ESP32-S3 only).
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch09-i2c-drivers --bin ch09_tmp102 -- --board custom
//! --device 0:0x48:tmp102 --max-seconds 5`

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use ch09_tmp102::{Address, Configuration, Error, Temperature, Tmp102};
use embassy_executor::Spawner;
use embassy_time::{Delay, Duration, Ticker};
use embedded_hal_async::i2c::I2c as I2cTrait;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: extended_limits
/// Switches to the 13-bit format and sets limits only that format can hold.
/// Each step can fail, and `?` returns the driver's error from the first that does.
async fn extended_limits<I2C: I2cTrait>(
    tmp102: &mut Tmp102<I2C>,
    low: Temperature,
    high: Temperature,
) -> Result<(Temperature, Temperature), Error<I2C::Error>> {
    let config = tmp102.configuration().await?;
    tmp102
        .set_configuration(Configuration {
            extended: true,
            ..config
        })
        .await?;
    tmp102.set_limits(low, high).await?;
    tmp102.limits().await
}
// ANCHOR_END: extended_limits

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch09_tmp102: on the {}", esp_hal::chip!());

    // ANCHOR: bus
    // I2C0 at 400 kHz, SDA on GPIO8 and SCL on GPIO9, async.
    let config = Config::default().with_frequency(Rate::from_khz(400));
    let i2c = I2c::new(peripherals.I2C0, config)
        .expect("400 kHz is a valid frequency")
        .with_sda(peripherals.GPIO8)
        .with_scl(peripherals.GPIO9)
        .into_async();
    // ANCHOR_END: bus

    // ANCHOR: read
    let mut tmp102 = Tmp102::new(i2c, Address::Ground);
    match tmp102.configuration().await {
        Ok(config) => println!("configuration: {config:?}"),
        Err(error) => panic!("no TMP102 at 0x48: {error}"),
    }
    // Four readings at the TMP102's own rate, 4 Hz.
    let mut ticker = Ticker::every(Duration::from_millis(250));
    for _ in 0..4 {
        ticker.next().await;
        match tmp102.temperature().await {
            Ok(temperature) => println!("temperature: {temperature}"),
            Err(error) => println!("temperature: {error}"),
        }
    }
    // ANCHOR_END: read

    // ANCHOR: alert
    // A high limit below the temperature starts the alert at the next
    // conversion; a low limit above it ends the alert, in comparator mode.
    for (low, high) in [(20, 24), (26, 30)] {
        let low = Temperature::from_celsius(low);
        let high = Temperature::from_celsius(high);
        if let Err(error) = tmp102.set_limits(low, high).await {
            println!("limits: {error}");
        }
        ticker.next().await;
        if let Ok(config) = tmp102.configuration().await {
            println!("limits {low} and {high}: alert {}", config.alert);
        }
    }
    // ANCHOR_END: alert

    // ANCHOR: extended
    // 200 °C does not fit the 12-bit format, which ends at 127.9375 °C ...
    let hot = Temperature::from_sixteenths(200 * 16);
    let cold = Temperature::from_celsius(-40);
    if let Err(error) = tmp102.set_limits(cold, hot).await {
        println!("limits: {error}");
    }
    // ... and fits the extended one.
    match extended_limits(&mut tmp102, cold, hot).await {
        Ok((low, high)) => println!("extended limits: {low} and {high}"),
        Err(error) => println!("extended limits: {error}"),
    }
    // ANCHOR_END: extended

    // ANCHOR: one_shot
    match tmp102.one_shot(&mut Delay).await {
        Ok(temperature) => println!("one-shot: {temperature}"),
        Err(error) => println!("one-shot: {error}"),
    }
    if let Ok(config) = tmp102.configuration().await {
        println!(
            "after the one-shot: shutdown {}, one_shot {}",
            config.shutdown, config.one_shot
        );
    }
    // ANCHOR_END: one_shot

    // ANCHOR: missing
    // The bus back from the driver, for a TMP102 at an address with nothing on it.
    let i2c = tmp102.release();
    let mut missing = Tmp102::new(i2c, Address::Supply);
    if let Err(error) = missing.temperature().await {
        println!("at 0x49: {error}");
        println!("at 0x49, as esp-hal reports it: {error:?}");
    }
    // ANCHOR_END: missing

    println!("ch09_tmp102: done");
}
