//! Bluetooth LE (Chapter 20), in the S3's `ble` build: the Environmental
//! Sensing service with the lab's temperature and humidity, and its alarm
//! limit, which a phone may write. Built, not run: esp32sim cannot start
//! esp-radio's controller (Trial T6), so the emulated builds leave it out.

use bt_hci::controller::ExternalController;
use ch17_lab_model::{Command, Quantity, Readings};
use ch20_ble_logic::advert::{self, Advertising};
use ch20_ble_logic::{Event, Reading, Shared, serve};
use ch21_storage_logic::Settings;
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::Watch;
use esp_hal::efuse::{self, InterfaceMacAddress};
use esp_hal::peripherals::BT;
use esp_println::println;
use esp_radio::ble::controller::BleConnector;

use crate::links::COMMANDS;

/// The lab task's readings and settings, for the GATT server.
static READINGS: Watch<CriticalSectionRawMutex, Reading, 2> = Watch::new();
static SETTINGS: Watch<CriticalSectionRawMutex, Settings, 2> = Watch::new();

// ANCHOR: feed
/// A sample's temperature and humidity, for the service's characteristics.
pub fn feed(readings: &Readings) {
    let centi_celsius = Some(readings[Quantity::Temperature]);
    let centi_percent = u32::try_from(readings[Quantity::Humidity]).ok();
    READINGS.sender().send(Reading {
        centi_celsius,
        centi_percent,
    });
}

/// The settings, as the service shows the alarm limits.
pub fn settings(settings: &Settings) {
    SETTINGS.sender().send(settings.clone());
}
// ANCHOR_END: feed

/// Starts the controller and the server's task, or says why not.
pub fn start(spawner: Spawner, bt: BT<'static>) {
    let connector = match BleConnector::new(bt, Default::default()) {
        Ok(connector) => connector,
        Err(error) => {
            println!("ble: no controller: {error:?}");
            return;
        }
    };
    spawner.spawn(server(connector).expect("one BLE server"));
    spawner.spawn(limits().expect("one limits task"));
}

#[embassy_executor::task]
async fn server(connector: BleConnector<'static>) {
    let controller: ExternalController<_, 20> = ExternalController::new(connector);
    let mac = efuse::interface_mac_address(InterfaceMacAddress::Bluetooth);
    let Ok(mac) = <[u8; 6]>::try_from(mac.as_bytes()) else {
        println!("ble: the MAC address is not six bytes");
        return;
    };
    let address = advert::static_address(mac);
    println!("ble: {}", advert::name(address));
    let shared = Shared {
        readings: &READINGS,
        settings: &SETTINGS,
    };
    let report = |event: Event| println!("ble: {event}");
    if let Err(error) =
        serve(controller, Advertising::new(address), shared, report).await
    {
        println!("ble: stopped: {error}");
    }
}

/// A limit a phone wrote, as a command to the lab task, which checks and
/// saves it as it does the panel's and the network's.
#[embassy_executor::task]
async fn limits() {
    let Some(mut changes) = SETTINGS.receiver() else {
        println!("ble: no room for the limits' receiver");
        return;
    };
    let mut last = changes.get().await.alarm_high;
    loop {
        let settings = changes.changed().await;
        if settings.alarm_high != last {
            last = settings.alarm_high;
            COMMANDS.send(Command::Limit(i32::from(last))).await;
        }
    }
}
