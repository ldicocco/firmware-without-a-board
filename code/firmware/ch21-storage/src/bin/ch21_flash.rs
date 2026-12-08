// harness: emulate exit-on="flash: done" max-seconds=10
//! How NOR flash behaves, seen through esp-storage: the partition table, a
//! sector erased to ones, programming that only clears bits, and the
//! partition's bounds, which keep a bug from reaching the application.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Instant;
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use esp_backtrace as _;
use esp_bootloader_esp_idf::partitions::{self, PARTITION_TABLE_MAX_LEN};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_storage::FlashStorage;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // ANCHOR: table
    let mut flash = FlashStorage::new(peripherals.FLASH);
    println!(
        "flash: {} KiB on the {}",
        flash.capacity() / 1024,
        esp_hal::chip!()
    );
    let mut table = [0; PARTITION_TABLE_MAX_LEN];
    let Ok(table) = partitions::read_partition_table(&mut flash, &mut table) else {
        println!("flash: no partition table at 0x8000");
        return;
    };
    for entry in table.iter() {
        println!(
            "flash: {:<9} at {:#08x}, {:>4} KiB, {:?}",
            entry.label_as_str(),
            entry.offset(),
            entry.len() / 1024,
            entry.partition_type()
        );
    }
    let Some(log) = table.iter().find(|entry| entry.label_as_str() == "log") else {
        println!("flash: no partition named log");
        return;
    };
    // ANCHOR_END: table

    // ANCHOR: nor
    let mut region = log.as_flash_region(&mut flash);
    let Ok(mut nor) = region.as_nor_flash() else {
        println!("flash: the log partition is encrypted");
        return;
    };
    let mut word = [0; 4];

    let start = Instant::now();
    nor.erase(0, 4096).unwrap();
    let erased_us = start.elapsed().as_micros();
    nor.read(0, &mut word).unwrap();
    println!("flash: erased a sector in {erased_us} us: {word:02x?}");

    nor.write(0, &[0xf0; 4]).unwrap();
    nor.read(0, &mut word).unwrap();
    println!("flash: programmed f0: {word:02x?}");

    nor.write(0, &[0x0f; 4]).unwrap();
    nor.read(0, &mut word).unwrap();
    println!("flash: programmed 0f over it: {word:02x?}");

    nor.erase(0, 4096).unwrap();
    nor.read(0, &mut word).unwrap();
    println!("flash: erased again: {word:02x?}");
    // ANCHOR_END: nor

    // ANCHOR: bounds
    let end = u32::try_from(nor.capacity()).unwrap_or(u32::MAX);
    println!(
        "flash: a write past the partition: {:?}",
        nor.write(end, &[0; 4])
    );
    println!(
        "flash: an erase not on a sector: {:?}",
        nor.erase(100, 4196)
    );
    // ANCHOR_END: bounds
    println!("flash: done");
}
