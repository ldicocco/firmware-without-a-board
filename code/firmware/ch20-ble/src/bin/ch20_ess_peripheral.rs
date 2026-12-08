// harness: build-only chips=s3
//! The Lab Monitor as a Bluetooth LE peripheral: it advertises the
//! Environmental Sensing service, serves the latest temperature and humidity,
//! notifies a subscribed central of each change, and takes new alarm limits.
//! The readings here are made up; Chapter 25 connects the real sensors.

#![no_std]
#![no_main]

extern crate alloc;

use bt_hci::controller::ExternalController;
use ch20_ble_logic::advert::{self, Advertising};
use ch20_ble_logic::{Event, Reading, Shared, serve};
use ch21_storage_logic::{Centi, Settings};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::Watch;
use embassy_time::{Duration, Ticker};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::efuse::{self, InterfaceMacAddress};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::ble::controller::BleConnector;

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: statics
/// The latest reading, for the BLE task and one other receiver.
static READINGS: Watch<CriticalSectionRawMutex, Reading, 2> = Watch::new();
/// The settings, which a central may change: Chapter 21's `Watch`.
static SETTINGS: Watch<CriticalSectionRawMutex, Settings, 2> = Watch::new();
// ANCHOR_END: statics

/// A pretend sensor: a reading a second, the temperature rising by 0.05
/// degrees a second for 20 seconds and starting again.
#[embassy_executor::task]
async fn sensors() {
    let mut ticker = Ticker::every(Duration::from_secs(1));
    let sender = READINGS.sender();
    for step in (0..20).cycle() {
        sender.send(Reading {
            centi_celsius: Some(2150 + step * 5),
            centi_percent: Some(4520),
        });
        ticker.next().await;
    }
}

/// Where Chapter 21's settings keeper would save the new limits to flash.
#[embassy_executor::task]
async fn keeper() {
    let Some(mut changes) = SETTINGS.receiver() else {
        panic!("the Watch has room for the keeper's receiver");
    };
    loop {
        let settings = changes.changed().await;
        println!(
            "keeper: limits now {} to {} C",
            Centi::from(settings.alarm_low),
            Centi::from(settings.alarm_high)
        );
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 64 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    SETTINGS.sender().send(Settings::default());
    spawner.spawn(sensors().expect("one sensors task"));
    spawner.spawn(keeper().expect("one keeper task"));

    // ANCHOR: controller
    // esp-radio's controller, behind HCI. ExternalController turns the byte
    // transport into the Controller trait trouble-host needs, with room for
    // 20 commands in flight.
    let connector = match BleConnector::new(peripherals.BT, Default::default()) {
        Ok(connector) => connector,
        Err(error) => {
            println!("ble: no controller: {error:?}");
            return;
        }
    };
    let controller: ExternalController<_, 20> = ExternalController::new(connector);

    let mac = efuse::interface_mac_address(InterfaceMacAddress::Bluetooth);
    let Ok(mac) = <[u8; 6]>::try_from(mac.as_bytes()) else {
        println!("ble: the MAC address is not six bytes");
        return;
    };
    let address = advert::static_address(mac);
    println!("ble: {} on the {}", advert::name(address), esp_hal::chip!());

    let shared = Shared {
        readings: &READINGS,
        settings: &SETTINGS,
    };
    let report = |event: Event| println!("ble: {event}");
    let advertising = Advertising::new(address);
    if let Err(error) = serve(controller, advertising, shared, report).await {
        println!("ble: stopped: {error}");
    }
    // ANCHOR_END: controller
}
