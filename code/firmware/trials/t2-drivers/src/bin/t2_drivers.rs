// harness: emulate chips=s31 exit-on="t2_drivers: done" max-seconds=5 args="--board mosaico --imu-motion 1"
//! Trial T2: esp-hal 1.2.3's I²C master and RNG on the emulated ESP32-S31, against the
//! ESP-Mosaico's devices on I2C0 (SDA 56, SCL 3).

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Timer;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t2_drivers: on the {}", esp_hal::chip!());

    let mut i2c = I2c::new(peripherals.I2C0, Config::default())
        .expect("the default configuration is valid")
        .with_sda(peripherals.GPIO56)
        .with_scl(peripherals.GPIO3)
        .into_async();

    let mut found = 0;
    for address in 0x08_u8..0x78 {
        let mut byte = [0];
        if i2c.read_async(address, &mut byte).await.is_ok() {
            println!("scan: device at {address:#04x}");
            found += 1;
        }
    }
    println!("scan: {found} devices");

    let mut id = [0];
    println!(
        "bmi270 chip id: {:?} {id:02x?}",
        i2c.write_read_async(0x69, &[0x00], &mut id).await
    );
    for address in [0x11_u8, 0x12] {
        let power = i2c.write_async(address, &[0x4b, 0x01]).await;
        Timer::after_millis(3).await;
        let result = i2c.write_read_async(address, &[0x40], &mut id).await;
        println!(
            "bmm150 {address:#04x}: power {power:?}, chip id {result:?} {id:02x?}"
        );
    }
    let mut word = [0; 2];
    for (name, command) in [
        ("voltage mV", 0x08_u8),
        ("state of charge %", 0x2c),
        ("temperature 0.1K", 0x06),
    ] {
        let result = i2c.write_read_async(0x55, &[command], &mut word).await;
        println!("bq27220 {name}: {result:?} {}", u16::from_le_bytes(word));
    }
    let mut missing = [0];
    println!(
        "missing device: {:?}",
        i2c.read_async(0x50, &mut missing).await
    );

    let rng = Rng::new();
    println!("rng: {:#010x} {:#010x}", rng.random(), rng.random());
    println!("t2_drivers: done");
}
