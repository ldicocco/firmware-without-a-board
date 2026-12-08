// harness: build-only
//! The Lab Monitor, version 1.1.1, with a bug that its first boot finds: the
//! self-test reads a calibration table past its end, and panics. The update
//! is on trial by then, so the next boot rolls it back.

#![no_std]
#![no_main]

use ch23_robust::updater::SelfTestFailed;
use embassy_executor::Spawner;
use esp_backtrace as _;
use lab_monitor::app::{self, Build};

esp_bootloader_esp_idf::esp_app_desc!(
    "1.1.1",
    "lab-monitor",
    esp_bootloader_esp_idf::BUILD_TIME,
    esp_bootloader_esp_idf::BUILD_DATE,
    esp_bootloader_esp_idf::ESP_IDF_COMPATIBLE_VERSION,
    esp_bootloader_esp_idf::MMU_PAGE_SIZE,
    0,
    u16::MAX,
    esp_bootloader_esp_idf::SECURE_VERSION
);

/// A gain for three of the sensor board's four channels.
const CALIBRATION: [f32; 3] = [0.98, 1.0, 1.01];
const CHANNELS: usize = 4;

/// Every channel's gain in range: the fourth is not there.
fn self_test() -> Result<(), SelfTestFailed> {
    (0..core::hint::black_box(CHANNELS))
        .map(|channel| CALIBRATION[channel])
        .all(|gain| (0.9..1.1).contains(&gain))
        .then_some(())
        .ok_or(SelfTestFailed("a calibration gain is out of range"))
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let build = Build {
        self_test,
        ..Build::PRODUCT
    };
    app::run(spawner, build).await;
}
