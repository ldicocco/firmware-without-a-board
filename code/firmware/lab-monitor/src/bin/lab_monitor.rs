// harness: emulate exit-on="supervisor: watching" max-seconds=40 args="--wifi ssid=lab,psk=lab-pass-2026 --net none,epoch=1796083200" args-s3="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8" args-s31="--board mosaico"
//! The Lab Monitor, version 1.0.0: the firmware as it ships. On the command
//! line it runs on the plain board, without the sensor board, the broker or
//! the update server, so it says so and carries on; the chapter's tests run
//! it on `lab-board`, with all three.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p lab-monitor --bin lab_monitor -- --board waveshare-lcd4b
//! --flash-mb 16 --psram-mb 8`, or `tools/fw.py s31 run -p lab-monitor --bin
//! lab_monitor -- --board mosaico`.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use esp_backtrace as _;
use lab_monitor::app::{self, Build};

// ANCHOR: descriptor
esp_bootloader_esp_idf::esp_app_desc!(
    "1.0.0",
    "lab-monitor",
    esp_bootloader_esp_idf::BUILD_TIME,
    esp_bootloader_esp_idf::BUILD_DATE,
    esp_bootloader_esp_idf::ESP_IDF_COMPATIBLE_VERSION,
    esp_bootloader_esp_idf::MMU_PAGE_SIZE,
    0,
    u16::MAX,
    esp_bootloader_esp_idf::SECURE_VERSION
);
// ANCHOR_END: descriptor

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    app::run(spawner, Build::PRODUCT).await;
}
