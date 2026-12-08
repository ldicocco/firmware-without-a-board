// harness: emulate exit-on="t14_scan: done" max-seconds=10 args-s3="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8" args-s31="--board mosaico"
//! Trial T14, the firmware's side of a composed board: scan the carrier's I2C0
//! and read each Lab Monitor sensor's identity or first register, raw, so the
//! trial sees what the bus carries without a driver in between. On the plain
//! boards (the command line) only the boards' own parts answer; on the book's
//! `lab-board` (code/host) the sensors answer too.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use embassy_executor::Spawner;
use embassy_time::{Instant, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t14_scan: on the {}", esp_hal::chip!());

    let config = Config::default().with_frequency(Rate::from_khz(400));
    #[cfg(feature = "s3")]
    let mut i2c = I2c::new(peripherals.I2C0, config)
        .unwrap()
        .with_sda(peripherals.GPIO47)
        .with_scl(peripherals.GPIO48);
    #[cfg(feature = "s31")]
    let mut i2c = I2c::new(peripherals.I2C0, config)
        .unwrap()
        .with_sda(peripherals.GPIO56)
        .with_scl(peripherals.GPIO3);

    // Give the board's devices time to come out of reset.
    Timer::after_millis(50).await;
    let start = Instant::now();
    let mut found = 0;
    for address in 0x08..=0x77u8 {
        let mut byte = [0];
        if i2c.read(address, &mut byte).is_ok() {
            println!("scan: {address:#04x} answers");
            found += 1;
        }
    }
    println!("scan: {found} parts in {} us", start.elapsed().as_micros());

    let mut one = [0];
    let mut two = [0; 2];
    let aht20 = i2c.read(0x38, &mut one).map(|()| one[0]);
    println!("aht20 status: {aht20:x?}");
    let bmp280 = i2c.write_read(0x76, &[0xd0], &mut one).map(|()| one[0]);
    println!("bmp280 id: {bmp280:x?}");
    let ina226 = i2c
        .write_read(0x41, &[0xfe], &mut two)
        .map(|()| u16::from_be_bytes(two));
    println!("ina226 manufacturer: {ina226:x?}");
    let tcs34725 = i2c.write_read(0x29, &[0x92], &mut one).map(|()| one[0]);
    println!("tcs34725 id: {tcs34725:x?}");
    let amg8833 = i2c
        .write_read(0x68, &[0x0e], &mut two)
        .map(|()| u16::from_le_bytes(two));
    println!("amg8833 thermistor: {amg8833:x?}");

    // The cost of one register read at 400 kHz, in emulated time.
    let start = Instant::now();
    let reads = (0..100)
        .filter(|_| i2c.write_read(0x41, &[0x02], &mut two).is_ok())
        .count();
    println!(
        "ina226: {reads} reads of a register in {} us",
        start.elapsed().as_micros()
    );
    println!("t14_scan: done");
}
