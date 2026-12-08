// harness: emulate exit-on="log: done" max-seconds=60
//! The Lab Monitor's event log: every boot and a few events of a first boot
//! appended to a sequential-storage queue, read back after a reset, then the
//! log filled past its end to see the oldest events make room.

#![no_std]
#![no_main]

use ch21_storage::{Storage, StorageError, reset};
use ch21_storage_logic::{Event, Stamped};
use embassy_executor::Spawner;
use embassy_time::{Instant, Timer};
use esp_backtrace as _;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How many events the second boot writes to fill the log.
const FILL: u32 = 8000;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    if let Err(error) = run(Storage::new(peripherals.FLASH)).await {
        println!("log: {error}");
    }
}

// ANCHOR: stamp
/// `event` as it happened now, in boot `boot`.
fn stamped(boot: u32, event: Event) -> Stamped {
    let uptime_ms = u32::try_from(Instant::now().as_millis()).unwrap_or(u32::MAX);
    Stamped {
        boot,
        uptime_ms,
        event,
    }
}
// ANCHOR_END: stamp

async fn run(storage: Result<Storage, StorageError>) -> Result<(), StorageError> {
    let mut storage = storage?;
    // ANCHOR: first_boot
    let boot = storage.count_boot().await?;
    storage
        .append(&stamped(boot, Event::Boot(reset::last())))
        .await?;
    if boot == 1 {
        for event in [
            Event::AlarmRaised(3150),
            Event::AlarmCleared,
            Event::LinkLost,
            Event::LinkBack,
        ] {
            Timer::after_millis(250).await;
            storage.append(&stamped(boot, event)).await?;
        }
        println!("log: boot 1 wrote its events, resetting");
        esp_hal::system::software_reset();
    }
    // ANCHOR_END: first_boot

    // ANCHOR: read_back
    let count = storage
        .for_each_event(|event| println!("log: {event}"))
        .await?;
    println!(
        "log: {} events, {} unreadable",
        count.events, count.unreadable
    );
    // ANCHOR_END: read_back

    // ANCHOR: fill
    let start = Instant::now();
    for n in 0..FILL {
        let event = if n % 2 == 0 {
            Event::LinkLost
        } else {
            Event::LinkBack
        };
        storage.append(&stamped(boot, event)).await?;
    }
    println!(
        "log: {FILL} more events in {} ms",
        start.elapsed().as_millis()
    );
    let mut first = None;
    let mut last = None;
    let count = storage
        .for_each_event(|event| {
            first.get_or_insert(event);
            last = Some(event);
        })
        .await?;
    println!("log: {} events kept", count.events);
    if let (Some(first), Some(last)) = (first, last) {
        println!("log: oldest {first}");
        println!("log: newest {last}");
    }
    // ANCHOR_END: fill
    println!("log: done");
    Ok(())
}
