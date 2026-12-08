// harness: build-only chips=s3 features=ble
//! The Lab Monitor with Bluetooth LE on the S3: Chapter 20's Environmental
//! Sensing service beside Wi-Fi, with esp-radio's coexistence. Built, not
//! run: esp32sim cannot start esp-radio's Bluetooth controller (Trial T6), so
//! this build is for a board.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use esp_backtrace as _;
use lab_monitor::app::{self, Build};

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

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let build = Build {
        ble: true,
        ..Build::PRODUCT
    };
    app::run(spawner, build).await;
}
