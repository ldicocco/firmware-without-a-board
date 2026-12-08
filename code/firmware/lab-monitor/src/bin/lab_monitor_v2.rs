// harness: build-only
//! The Lab Monitor, version 1.1.0: what the update server offers in the
//! chapter's tests. The same firmware with a newer version in its descriptor.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use esp_backtrace as _;
use lab_monitor::app::{self, Build};

esp_bootloader_esp_idf::esp_app_desc!(
    "1.1.0",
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
    app::run(spawner, Build::PRODUCT).await;
}
