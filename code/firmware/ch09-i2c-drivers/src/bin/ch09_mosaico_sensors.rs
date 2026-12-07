// harness: emulate chips=s31 exit-on="ch09_mosaico_sensors: done" max-seconds=30 args="--board mosaico --imu-motion 1"
//! Chapter 9: the ESP-Mosaico's sensors from the ESP32-S31. The program scans the
//! board's I²C bus, reads the BQ27220 fuel gauge with the `bq27220-async` crate,
//! and follows the BMI270's accelerometer and a BMM150 magnetometer, with drivers
//! of this crate, while esp32sim's `--imu-motion 1` script turns the board over.
//!
//! From the repository's root:
//! `tools/fw.py s31 run -p ch09-i2c-drivers --bin ch09_mosaico_sensors -- --board mosaico
//! --imu-motion 1 --max-seconds 30`

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use bq27220_async::Bq27220;
use ch09_i2c_drivers::bmi270::{self, Acceleration, Bmi270};
use ch09_i2c_drivers::bmm150::{self, Bmm150, MagneticField};
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Duration, Instant, Ticker, Timer};
use embedded_hal_async::i2c::I2c as _;
use esp_backtrace as _;
use esp_hal::Async;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

type Bus = Mutex<CriticalSectionRawMutex, I2c<'static, Async>>;
type Device = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;

static BUS: StaticCell<Bus> = StaticCell::new();

/// The fuel gauge's address.
const BQ27220: u8 = 0x55;

/// How often the motion is sampled, and for how long: through the script's
/// swing, its first shake at 10 s and its flip from 13 s.
const PERIOD: Duration = Duration::from_millis(1_500);
const SAMPLES: u32 = 16;

// ANCHOR: scan
/// Every address that acknowledges a one-byte read.
async fn scan(bus: &mut Device) -> heapless::Vec<u8, 16> {
    let mut found = heapless::Vec::new();
    for address in 0x08..0x78 {
        let mut byte = [0];
        if bus.read(address, &mut byte).await.is_ok() && found.push(address).is_err() {
            break;
        }
    }
    found
}
// ANCHOR_END: scan

/// The length of a vector, which stays the same however the board is turned.
fn length(x: f32, y: f32, z: f32) -> f32 {
    libm::sqrtf(x * x + y * y + z * z)
}

// ANCHOR: motion
/// Reads both sensors in turn, from one task.
#[embassy_executor::task]
async fn motion(mut imu: Bmi270<Device>, mut compass: Bmm150<Device>, start: Instant) {
    let mut ticker = Ticker::every(PERIOD);
    for _ in 0..SAMPLES {
        let at_ms = start.elapsed().as_millis();
        match (imu.acceleration().await, compass.field().await) {
            (Ok(Acceleration { x, y, z }), Ok(field)) => {
                let MagneticField {
                    x: bx,
                    y: by,
                    z: bz,
                } = field;
                println!(
                    "{at_ms:>6} ms  a ({x:+.2}, {y:+.2}, {z:+.2}) g, |a| {:.2}  \
                     B ({bx:+5.1}, {by:+5.1}, {bz:+5.1}) uT, |B| {:.1}",
                    length(x, y, z),
                    length(bx, by, bz)
                );
            }
            (Err(error), _) => println!("bmi270: {error}"),
            (_, Err(error)) => println!("bmm150: {error}"),
        }
        ticker.next().await;
    }
}
// ANCHOR_END: motion

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch09_mosaico_sensors: on the {}", esp_hal::chip!());

    // ANCHOR: bus
    // The Mosaico's I2C0: SDA on GPIO56, SCL on GPIO3.
    let config = Config::default().with_frequency(Rate::from_khz(400));
    let i2c = I2c::new(peripherals.I2C0, config)
        .expect("400 kHz is a valid frequency")
        .with_sda(peripherals.GPIO56)
        .with_scl(peripherals.GPIO3)
        .into_async();
    let bus: &'static Bus = BUS.init(Mutex::new(i2c));
    // ANCHOR_END: bus

    let mut device = I2cDevice::new(bus);
    let found = scan(&mut device).await;
    println!("devices: {found:02x?}");

    // ANCHOR: gauge
    let mut gauge = Bq27220::new(I2cDevice::new(bus), BQ27220);
    match gauge.status().await {
        Ok(status) => println!(
            "battery: {} mV, {} mA, {} %, {}.{} °C",
            status.voltage_mv,
            status.current_ma,
            status.state_of_charge_pct,
            status.temperature_dc / 10,
            status.temperature_dc % 10
        ),
        Err(error) => println!("bq27220: {error:?}"),
    }
    // ANCHOR_END: gauge

    // ANCHOR: sensors
    let imu = Bmi270::new(I2cDevice::new(bus), bmi270::ADDRESS, &mut Delay).await;
    let compass = Bmm150::new(
        I2cDevice::new(bus),
        bmm150::MOSAICO_ADDRESSES[0],
        &mut Delay,
    )
    .await;
    let (imu, compass) = match (imu, compass) {
        (Ok(imu), Ok(compass)) => (imu, compass),
        (Err(error), _) => panic!("bmi270: {error}"),
        (_, Err(error)) => panic!("bmm150: {error}"),
    };
    let start = Instant::now();
    spawner.spawn(motion(imu, compass, start).expect("one motion task"));
    // ANCHOR_END: sensors

    Timer::after(PERIOD * SAMPLES).await;
    println!("ch09_mosaico_sensors: done");
}
