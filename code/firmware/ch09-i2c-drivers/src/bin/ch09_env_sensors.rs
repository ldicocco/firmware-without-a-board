// harness: emulate chips=s3 exit-on="ch09_env_sensors: done" max-seconds=5 args="--board custom --device 0:0x48:tmp102 --device 0:0x38:aht20 --device 0:0x76:bmp280 --device 0:0x40:ina226"
//! Chapter 9: four drivers on one I²C bus. The TMP102 driver of this chapter and
//! three crates from crates.io, `embedded-aht20`, `edrv-bme280` (for the BMP280)
//! and `ina226`, each in a task of its own, each with a device that locks the
//! shared bus for one transaction at a time. The TMP102's task makes the readings
//! of Chapter 6's pipeline. On esp32sim's `custom` board (ESP32-S3 only).
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch09-i2c-drivers --bin ch09_env_sensors -- --board custom
//! --device 0:0x48:tmp102 --device 0:0x38:aht20 --device 0:0x76:bmp280
//! --device 0:0x40:ina226 --max-seconds 5`

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use ch06_sensor_pipeline_logic::{Reading, Temperature};
use ch09_tmp102::{Address, Tmp102};
use edrv_bme280::BME280;
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Duration, Instant, Ticker, Timer};
use embedded_aht20::Aht20;
use esp_backtrace as _;
use esp_hal::Async;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use ina226::INA226;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

type Bus = Mutex<CriticalSectionRawMutex, I2c<'static, Async>>;
type Device = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;

static BUS: StaticCell<Bus> = StaticCell::new();

/// Every sensor is read twice a second, three times.
const PERIOD: Duration = Duration::from_millis(500);
const READINGS: usize = 3;

/// The INA226's address with both address pins to ground, and the shunt
/// resistor it measures the current across, with the largest current expected.
const INA226: u8 = 0x40;
const SHUNT_OHMS: f64 = 0.1;
const MAX_AMPS: f64 = 0.8;

/// Milliseconds since `start`.
fn since(start: Instant) -> u64 {
    start.elapsed().as_millis()
}

// ANCHOR: to_pipeline
/// The pipeline's temperature, in hundredths of a degree, from the TMP102's
/// sixteenths. A sixteenth is 6.25 hundredths, so the division rounds toward zero.
fn to_pipeline(temperature: ch09_tmp102::Temperature) -> Temperature {
    Temperature::from_centi(i32::from(temperature.sixteenths()) * 100 / 16)
}

#[embassy_executor::task]
async fn thermometer(bus: Device, start: Instant) {
    let mut tmp102 = Tmp102::new(bus, Address::Ground);
    let mut ticker = Ticker::every(PERIOD);
    for _ in 0..READINGS {
        ticker.next().await;
        match tmp102.temperature().await {
            Ok(temperature) => {
                let reading = Reading {
                    at_ms: u32::try_from(since(start)).unwrap_or(u32::MAX),
                    value: to_pipeline(temperature),
                };
                println!("tmp102: {reading}");
            }
            Err(error) => println!("tmp102: {error}"),
        }
    }
}
// ANCHOR_END: to_pipeline

// ANCHOR: hygrometer
#[embassy_executor::task]
async fn hygrometer(bus: Device, start: Instant) {
    // `new` waits until the sensor reports itself calibrated.
    let address = embedded_aht20::DEFAULT_I2C_ADDRESS;
    let mut aht20 = match Aht20::new(bus, address, Delay).await {
        Ok(aht20) => aht20,
        Err(error) => {
            println!("aht20: {error:?}");
            return;
        }
    };
    let mut ticker = Ticker::every(PERIOD);
    for _ in 0..READINGS {
        ticker.next().await;
        // Starts a measurement, waits 80 ms with the bus free, checks the CRC.
        match aht20.measure().await {
            Ok(measured) => println!(
                "aht20: {:.2} °C, {:.1} % humidity at {} ms",
                measured.temperature.0,
                measured.relative_humidity.value(),
                since(start)
            ),
            Err(error) => println!("aht20: {error:?}"),
        }
    }
}
// ANCHOR_END: hygrometer

// ANCHOR: barometer
#[embassy_executor::task]
async fn barometer(bus: Device, start: Instant) {
    // Checks the chip ID (a BME280 or a BMP280) and reads the calibration.
    let mut bmp280 = BME280::new_primary(bus);
    if let Err(error) = bmp280.init().await {
        println!("bmp280: {error:?}");
        return;
    }
    let mut ticker = Ticker::every(PERIOD);
    for _ in 0..READINGS {
        ticker.next().await;
        // One forced conversion, a wait for it, and the integer compensation.
        match bmp280.read_measurement(Delay).await {
            Ok(measured) => println!(
                "bmp280: {:.2} °C, {:.2} hPa at {} ms",
                measured.temperature_celsius(),
                measured.pressure_hpa(),
                since(start)
            ),
            Err(error) => println!("bmp280: {error:?}"),
        }
    }
}
// ANCHOR_END: barometer

// ANCHOR: power_monitor
#[embassy_executor::task]
async fn power_monitor(bus: Device, start: Instant) {
    let mut ina226 = INA226::new(bus, INA226);
    // The crate's spelling. Without a calibration there is no current.
    if let Err(error) = ina226.callibrate(SHUNT_OHMS, MAX_AMPS).await {
        println!("ina226: {error:?}");
        return;
    }
    let mut ticker = Ticker::every(PERIOD);
    for _ in 0..READINGS {
        ticker.next().await;
        let voltage = ina226.bus_voltage_millivolts().await;
        let current = ina226.current_amps().await;
        match (voltage, current) {
            (Ok(millivolts), Ok(Some(amps))) => println!(
                "ina226: {:.3} V, {:.1} mA at {} ms",
                millivolts / 1000.0,
                amps * 1000.0,
                since(start)
            ),
            (Err(error), _) | (_, Err(error)) => println!("ina226: {error:?}"),
            (Ok(_), Ok(None)) => println!("ina226: not calibrated"),
        }
    }
}
// ANCHOR_END: power_monitor

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch09_env_sensors: on the {}", esp_hal::chip!());

    // ANCHOR: share
    let config = Config::default().with_frequency(Rate::from_khz(400));
    let i2c = I2c::new(peripherals.I2C0, config)
        .expect("400 kHz is a valid frequency")
        .with_sda(peripherals.GPIO8)
        .with_scl(peripherals.GPIO9)
        .into_async();
    let bus: &'static Bus = BUS.init(Mutex::new(i2c));

    let start = Instant::now();
    spawner.spawn(thermometer(I2cDevice::new(bus), start).expect("one thermometer"));
    spawner.spawn(hygrometer(I2cDevice::new(bus), start).expect("one hygrometer"));
    spawner.spawn(barometer(I2cDevice::new(bus), start).expect("one barometer"));
    spawner.spawn(power_monitor(I2cDevice::new(bus), start).expect("one monitor"));
    // ANCHOR_END: share

    Timer::after(PERIOD * 4).await;
    println!("ch09_env_sensors: done");
}
