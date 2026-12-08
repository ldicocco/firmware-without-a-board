// harness: emulate exit-on="t7: done" max-seconds=20
//! Trial T7: esp-storage with sequential-storage on both chips. Reads the
//! partition table, finds the book's `settings` and `log` partitions, keeps a
//! boot counter in a map and events in a queue, and resets itself once to see
//! that both survive.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use embassy_embedded_hal::adapter::BlockingAsync;
use embassy_executor::Spawner;
use embassy_time::Instant;
use esp_backtrace as _;
use esp_bootloader_esp_idf::partitions::{self, PARTITION_TABLE_MAX_LEN};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_storage::FlashStorage;
use sequential_storage::cache::Cache;
use sequential_storage::map::{MapConfig, MapStorage};
use sequential_storage::queue::{QueueConfig, QueueStorage};

esp_bootloader_esp_idf::esp_app_desc!();

const BOOTS: u8 = 1;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!(
        "t7: storage on the {}, reset reason {:?}",
        esp_hal::chip!(),
        esp_hal::system::reset_reason()
    );

    let mut flash = FlashStorage::new(peripherals.FLASH);
    println!("t7: flash capacity {} bytes", flash.capacity());
    let mut table_bytes = [0u8; PARTITION_TABLE_MAX_LEN];
    let table = partitions::read_partition_table(&mut flash, &mut table_bytes).unwrap();
    for entry in table.iter() {
        println!(
            "t7: partition {:<9} {:?} at {:#08x}, {:#x} bytes",
            entry.label_as_str(),
            entry.partition_type(),
            entry.offset(),
            entry.len()
        );
    }
    let settings = table
        .iter()
        .find(|e| e.label_as_str() == "settings")
        .unwrap();
    let log = table.iter().find(|e| e.label_as_str() == "log").unwrap();

    let t0 = Instant::now();
    let boots = {
        let mut region = settings.as_flash_region(&mut flash);
        let nor = region.as_nor_flash().unwrap();
        let len = u32::try_from(nor_len(&nor)).unwrap();
        let mut map = MapStorage::<u8, _, _>::new(
            BlockingAsync::new(nor),
            MapConfig::new(0..len),
            Cache::new_uncached(),
        );
        let mut buf = [0u8; 64];
        let before: Option<u32> = map.fetch_item(&mut buf, &BOOTS).await.unwrap();
        let boots = before.unwrap_or(0) + 1;
        map.store_item(&mut buf, &BOOTS, &boots).await.unwrap();
        boots
    };
    println!(
        "t7: boot number {boots}, map took {} us",
        t0.elapsed().as_micros()
    );

    let t0 = Instant::now();
    {
        let mut region = log.as_flash_region(&mut flash);
        let nor = region.as_nor_flash().unwrap();
        let len = u32::try_from(nor_len(&nor)).unwrap();
        let mut queue = QueueStorage::new(
            BlockingAsync::new(nor),
            QueueConfig::new(0..len),
            Cache::new_uncached(),
        );
        let mut event = [0u8; 16];
        event[..4].copy_from_slice(&boots.to_le_bytes());
        queue.push(&event[..4], true).await.unwrap();
        let mut buf = [0u8; 64];
        let mut it = queue.iter().await.unwrap();
        let mut n = 0;
        while let Some(entry) = it.next(&mut buf).await.unwrap() {
            let v = u32::from_le_bytes(entry[..4].try_into().unwrap());
            println!("t7: log entry {n}: boot {v}");
            n += 1;
        }
    }
    println!("t7: log took {} us", t0.elapsed().as_micros());

    if boots == 1 {
        println!("t7: resetting");
        esp_hal::system::software_reset();
    }
    println!("t7: done");
}

fn nor_len(nor: &impl embedded_storage::nor_flash::ReadNorFlash) -> usize {
    nor.capacity()
}
