// harness: build-only
//! The updater, version 2.0.1, with a bug: its calibration table lost an
//! entry, and the self-test reads all four channels. The panic restarts the
//! chip before the image confirms itself, and the next boot rolls it back.

#![no_std]
#![no_main]

use ch23_robust::updater::{self, SelfTestFailed};
use embassy_executor::Spawner;
use esp_backtrace as _;

esp_bootloader_esp_idf::esp_app_desc!(
    "2.0.1",
    "ch23-robust",
    esp_bootloader_esp_idf::BUILD_TIME,
    esp_bootloader_esp_idf::BUILD_DATE,
    esp_bootloader_esp_idf::ESP_IDF_COMPATIBLE_VERSION,
    esp_bootloader_esp_idf::MMU_PAGE_SIZE,
    0,
    u16::MAX,
    esp_bootloader_esp_idf::SECURE_VERSION
);

// ANCHOR: bug
/// Three gains for four channels.
const CALIBRATION: [f32; 3] = [0.98, 1.0, 1.01];

/// The channels the board has.
const CHANNELS: usize = 4;

/// Each channel's gain must be close to 1: channel 3's is out of bounds.
fn self_test() -> Result<(), SelfTestFailed> {
    (0..core::hint::black_box(CHANNELS))
        .map(|channel| CALIBRATION[channel])
        .all(|gain| (0.9..1.1).contains(&gain))
        .then_some(())
        .ok_or(SelfTestFailed("a calibration gain is out of range"))
}
// ANCHOR_END: bug

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    updater::run(spawner, self_test).await;
}
