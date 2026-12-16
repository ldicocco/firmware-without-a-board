// harness: emulate chips=s3 exit-on="ch06_shared_bus: done" max-seconds=5 args="--board custom --device 0:0x48:tmp102 --device 0:0x38:aht20"
//! Chapter 6's preview of Chapter 9: two sensors on one I²C bus, each read by a
//! task of its own through a device that locks the shared bus for one transaction
//! at a time. A TMP102 thermometer at 0x48 and an AHT20 temperature and humidity
//! sensor at 0x38, on esp32sim's `custom` board (ESP32-S3 only).
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch06-sensor-pipeline --bin ch06_shared_bus -- --board custom
//! --device 0:0x48:tmp102 --device 0:0x38:aht20 --exit-on "ch06_shared_bus: done"
//! --max-seconds 5`

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use ch06_sensor_pipeline_logic::Temperature;
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::{Duration, Instant, Ticker, Timer};
use embedded_hal_async::i2c::I2c as _;
use esp_backtrace as _;
use esp_hal::Async;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

const TMP102: u8 = 0x48;
const AHT20: u8 = 0x38;

// ANCHOR: bus
/// The bus: one I²C driver behind an async mutex, in a static made at run time.
type Bus = Mutex<CriticalSectionRawMutex, I2c<'static, Async>>;
/// One sensor's view of the bus: it locks the mutex for each transaction.
type Device = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;

static BUS: StaticCell<Bus> = StaticCell::new();
// ANCHOR_END: bus

/// Milliseconds since `start`.
fn since(start: Instant) -> u64 {
    start.elapsed().as_millis()
}

// ANCHOR: thermometer
/// Reads the TMP102's temperature register four times, every 250 ms.
#[embassy_executor::task]
async fn thermometer(mut bus: Device, start: Instant) {
    let mut ticker = Ticker::every(Duration::from_millis(250));
    for _ in 0..4 {
        ticker.next().await;
        let mut raw = [0; 2];
        match bus.write_read(TMP102, &[0x00], &mut raw).await {
            // A 12-bit two's complement value in the top bits, 0.0625 °C a step.
            Ok(()) => {
                let steps = i32::from(i16::from_be_bytes(raw) >> 4);
                let temperature = Temperature::from_centi(steps * 625 / 100);
                println!("tmp102: {temperature} at {} ms", since(start));
            }
            Err(error) => println!("tmp102: {error:?}"),
        }
    }
}
// ANCHOR_END: thermometer

// ANCHOR: hygrometer
/// Starts an AHT20 measurement, waits the 80 ms the datasheet gives it, and reads
/// the result; twice, 500 ms apart. The bus is free while it waits.
#[embassy_executor::task]
async fn hygrometer(mut bus: Device, start: Instant) {
    Timer::after_millis(200).await;
    for _ in 0..2 {
        if let Err(error) = bus.write(AHT20, &[0xac, 0x33, 0x00]).await {
            println!("aht20: {error:?}");
            return;
        }
        println!("aht20: measuring from {} ms", since(start));
        Timer::after_millis(80).await;
        // A status byte, 20 bits of humidity, 20 bits of temperature and a CRC,
        // which Chapter 9's driver checks.
        let mut frame = [0; 7];
        match bus.read(AHT20, &mut frame).await {
            Ok(()) => {
                let [_, h0, h1, mixed, t1, t2, _] = frame.map(u32::from);
                let humidity = (h0 << 12) | (h1 << 4) | (mixed >> 4);
                let temperature = ((mixed & 0x0f) << 16) | (t1 << 8) | t2;
                // Both are fractions of 2^20: of 100 % and of 200 °C from -50 °C.
                let per_mille = u64::from(humidity) * 1000 / (1 << 20);
                let centi = i64::from(temperature) * 20_000 / (1 << 20) - 5_000;
                let temperature = Temperature::from_centi(
                    i32::try_from(centi).expect("between -50 and 150 °C"),
                );
                println!(
                    "aht20: {temperature}, {}.{} % humidity at {} ms",
                    per_mille / 10,
                    per_mille % 10,
                    since(start)
                );
            }
            Err(error) => println!("aht20: {error:?}"),
        }
        Timer::after_millis(420).await;
    }
}
// ANCHOR_END: hygrometer

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch06_shared_bus on the {}", esp_hal::chip!());

    // ANCHOR: share
    let i2c = I2c::new(peripherals.I2C0, Config::default())
        .expect("the default configuration is valid")
        .with_sda(peripherals.GPIO8)
        .with_scl(peripherals.GPIO9)
        .into_async();
    let bus: &'static Bus = BUS.init(Mutex::new(i2c));

    let start = Instant::now();
    spawner.spawn(thermometer(I2cDevice::new(bus), start).expect("one thermometer"));
    spawner.spawn(hygrometer(I2cDevice::new(bus), start).expect("one hygrometer"));
    // ANCHOR_END: share

    Timer::after_millis(1_100).await;
    println!("ch06_shared_bus: done");
}
