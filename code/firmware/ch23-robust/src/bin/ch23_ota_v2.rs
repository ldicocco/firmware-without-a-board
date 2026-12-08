// harness: build-only
//! The updater, version 2.0.0: the update the tests serve to 1.0.0. It
//! differs from `ch23_ota` in its version and its self-test.

#![no_std]
#![no_main]

use ch23_robust::updater::{self, SelfTestFailed};
use embassy_executor::Spawner;
use esp_backtrace as _;

esp_bootloader_esp_idf::esp_app_desc!(
    "2.0.0",
    "ch23-robust",
    esp_bootloader_esp_idf::BUILD_TIME,
    esp_bootloader_esp_idf::BUILD_DATE,
    esp_bootloader_esp_idf::ESP_IDF_COMPATIBLE_VERSION,
    esp_bootloader_esp_idf::MMU_PAGE_SIZE,
    0,
    u16::MAX,
    esp_bootloader_esp_idf::SECURE_VERSION
);

/// 2.0.0 brings a calibration table for the sensors: one entry per channel.
const CALIBRATION: [f32; 4] = [0.98, 1.0, 1.01, 1.02];

/// Each channel's gain must be close to 1.
fn self_test() -> Result<(), SelfTestFailed> {
    CALIBRATION
        .iter()
        .all(|gain| (0.9..1.1).contains(gain))
        .then_some(())
        .ok_or(SelfTestFailed("a calibration gain is out of range"))
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    updater::run(spawner, self_test).await;
}
