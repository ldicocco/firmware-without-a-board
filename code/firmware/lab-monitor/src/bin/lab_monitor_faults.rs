// harness: build-only chips=s3
//! The Lab Monitor with a fault planted in each of its first three boots, for
//! the chapter's watchdog test on the S3 (the emulated S31's RTC watchdog does
//! not run, and its resets clear its RTC memory: Trial T8). Boot 1: the lab
//! task, which Chapter 23's supervisor knows as the sensors task, waits for
//! ever. Boot 2: the display spins. Boot 3: the lab task panics. Boot 4
//! follows three crashes in a row: safe mode.

#![no_std]
#![no_main]

use ch23_robust_logic::Task;
use embassy_executor::Spawner;
use esp_backtrace as _;
use lab_monitor::app::{self, Build, Fault};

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

// ANCHOR: faults
fn faults(boot: u32) -> Option<(Task, Fault)> {
    match boot {
        1 => Some((Task::Sensors, Fault::Hang)),
        2 => Some((Task::Display, Fault::Spin)),
        3 => Some((Task::Sensors, Fault::Panic)),
        _ => None,
    }
}
// ANCHOR_END: faults

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let build = Build {
        faults,
        ..Build::PRODUCT
    };
    app::run(spawner, build).await;
}
