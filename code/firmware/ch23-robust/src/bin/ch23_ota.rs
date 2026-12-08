// harness: emulate exit-on="ota: done" max-seconds=30 args="--wifi ssid=lab,psk=lab-pass-2026 --net none,epoch=1796083200"
//! The updater as the device runs it, version 1.0.0: it settles the OTA slots,
//! joins the network, asks the update server for an image and installs it if
//! it is newer. On the command line there is no server, so it keeps 1.0.0;
//! the chapter's tests serve it 2.0.0, a broken 2.0.1, and damaged images.

#![no_std]
#![no_main]

use ch23_robust::updater::{self, SelfTestFailed};
use embassy_executor::Spawner;
use esp_backtrace as _;

// ANCHOR: descriptor
// The app descriptor, which the image carries at the start of its first
// segment: the version the updater compares, and the project's name.
esp_bootloader_esp_idf::esp_app_desc!(
    "1.0.0",
    "ch23-robust",
    esp_bootloader_esp_idf::BUILD_TIME,
    esp_bootloader_esp_idf::BUILD_DATE,
    esp_bootloader_esp_idf::ESP_IDF_COMPATIBLE_VERSION,
    esp_bootloader_esp_idf::MMU_PAGE_SIZE,
    0,
    u16::MAX,
    esp_bootloader_esp_idf::SECURE_VERSION
);
// ANCHOR_END: descriptor

/// Nothing to check beyond the network.
fn self_test() -> Result<(), SelfTestFailed> {
    Ok(())
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    updater::run(spawner, self_test).await;
}
