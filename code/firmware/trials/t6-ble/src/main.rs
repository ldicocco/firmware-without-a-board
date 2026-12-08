// harness: build-only chips=s3
//! Trial T6: does esp-radio's BLE controller start on the emulated S3, and
//! does it answer an HCI Reset?

#![no_std]
#![no_main]

extern crate alloc;

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, with_timeout};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::ble::controller::BleConnector;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 64 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t6: BLE on the {}", esp_hal::chip!());

    let mut hci = match BleConnector::new(peripherals.BT, Default::default()) {
        Ok(hci) => hci,
        Err(error) => {
            println!("t6: no controller: {error:?}");
            return;
        }
    };
    println!("t6: controller up at {} ms", Instant::now().as_millis());
    // H4: command packet, HCI_Reset (OGF 3, OCF 3), no parameters.
    hci.write_async(&[0x01, 0x03, 0x0c, 0x00]).await.ok();
    let mut buf = [0u8; 64];
    match with_timeout(Duration::from_secs(2), hci.read_async(&mut buf)).await {
        Ok(Ok(n)) => println!("t6: answer {:02x?}", &buf[..n]),
        Ok(Err(error)) => println!("t6: read failed: {error:?}"),
        Err(_) => println!("t6: no answer in 2 s"),
    }
    println!("t6: done");
}
