// harness: emulate exit-on="settings: done" max-seconds=20 flash-file
//! The Lab Monitor's settings: loaded at start, published in a `Watch`, and
//! saved by one task a quiet second after they last changed. On its first
//! boot the program plays a configuration page (a slider dragged, a value
//! typed), waits for the save and resets itself; on the second it finds what
//! it saved. Run again with esp32sim's `--flash-file`, it boots a third time,
//! after a power-on, and finds the settings still there.

#![no_std]
#![no_main]

use ch21_storage::{Storage, StorageError, reset};
use ch21_storage_logic::{SaveDelay, Settings};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Watch;
use embassy_time::{Instant, Timer};
use esp_backtrace as _;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: statics
/// The settings in use: the configuration page sends, everyone else reads.
static SETTINGS: Watch<CriticalSectionRawMutex, Settings, 2> = Watch::new();

/// Raised by the keeper each time it has saved.
static SAVED: Signal<CriticalSectionRawMutex, Instant> = Signal::new();
// ANCHOR_END: statics

// ANCHOR: keeper
/// Owns the flash. Saves the settings once they have been quiet for a
/// second, or five seconds after the first unsaved change at the latest.
#[embassy_executor::task]
async fn keeper(mut storage: Storage) -> ! {
    let Some(mut changes) = SETTINGS.receiver() else {
        panic!("the Watch has room for the keeper's receiver");
    };
    let mut latest = changes.get().await;
    let mut delay = SaveDelay::new(1000, 5000);
    let mut unsaved = 0;
    loop {
        let next = match delay.due() {
            None => Either::First(changes.changed().await),
            Some(due) => {
                select(changes.changed(), Timer::at(Instant::from_millis(due))).await
            }
        };
        match next {
            Either::First(settings) => {
                latest = settings;
                delay.changed(Instant::now().as_millis());
                unsaved += 1;
            }
            Either::Second(()) => {
                let start = Instant::now();
                match storage.save_settings(&latest).await {
                    Ok(()) => println!(
                        "settings: saved {unsaved} changes at {} ms, in {} us",
                        start.as_millis(),
                        start.elapsed().as_micros()
                    ),
                    Err(error) => println!("settings: not saved: {error}"),
                }
                delay.saved();
                unsaved = 0;
                SAVED.signal(Instant::now());
            }
        }
    }
}
// ANCHOR_END: keeper

// ANCHOR: page
/// What a person at the configuration page does: drags the brightness slider
/// from 80 % to 40 %, a new value every 30 ms, then types a high alarm.
#[embassy_executor::task]
async fn page() {
    let sender = SETTINGS.sender();
    let Some(mut settings) = sender.try_get() else {
        return;
    };
    Timer::after_millis(200).await;
    for brightness in (40..=78).rev().step_by(2) {
        settings.brightness = brightness;
        sender.send(settings.clone());
        Timer::after_millis(30).await;
    }
    Timer::after_millis(400).await;
    settings.alarm_high = 3500;
    sender.send(settings);
}
// ANCHOR_END: page

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    if let Err(error) = run(spawner, Storage::new(peripherals.FLASH)).await {
        println!("settings: {error}");
    }
}

// ANCHOR: run
async fn run(
    spawner: Spawner,
    storage: Result<Storage, StorageError>,
) -> Result<(), StorageError> {
    let mut storage = storage?;
    let boot = storage.count_boot().await?;
    let loaded = storage.load_settings().await?;
    println!("settings: boot {boot}, after {:?}", reset::last());
    println!("settings: found {:?}: {}", loaded.found, loaded.settings);
    for field in &loaded.repaired {
        println!("settings: {field} was out of range, now its default");
    }
    SETTINGS.sender().send(loaded.settings);
    spawner.spawn(keeper(storage).expect("one keeper"));

    if boot == 1 {
        spawner.spawn(page().expect("one page"));
        let saved = SAVED.wait().await;
        println!(
            "settings: resetting, {} ms after the save",
            (Instant::now() - saved).as_millis()
        );
        esp_hal::system::software_reset();
    }
    println!("settings: done");
    Ok(())
}
// ANCHOR_END: run
