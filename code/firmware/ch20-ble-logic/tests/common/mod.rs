//! What the BLE tests share: the Lab Monitor's side of the link, and the
//! UUIDs a phone looks for. trouble-host's GATT server keeps its values in
//! statics, so one program builds it once: each test is a file of its own,
//! which Cargo builds into a program of its own.

#![allow(dead_code, reason = "each test uses part of this module")]

use std::cell::RefCell;

use ch20_ble_logic::advert::{self, Advertising};
use ch20_ble_logic::{Event, Reading, Shared, serve};
use ch21_storage_logic::Settings;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::Watch;
use embassy_time::{Duration, with_timeout};

/// Short rounds, so that a test that needs a second one does not wait long.
pub const ROUND: Duration = Duration::from_millis(250);
use futures_executor::block_on;
use lab_central::{Central, Uuid};
use trouble_host::prelude::ExternalController;

/// A made-up Bluetooth MAC address, as esp-hal gives it.
pub const MAC: [u8; 6] = [0x24, 0x58, 0x7c, 0x12, 0x1a, 0x2b];

pub const ENVIRONMENTAL_SENSING: Uuid = Uuid::Short(0x181a);
pub const TEMPERATURE: Uuid = Uuid::Short(0x2a6e);
pub const HUMIDITY: Uuid = Uuid::Short(0x2a6f);
pub const LAB_SERVICE: Uuid = Uuid::Long(0x1ab50000_c0de_4e20_8b1e_2026b0a0d000);
pub const ALARM_LIMITS: Uuid = Uuid::Long(0x1ab50001_c0de_4e20_8b1e_2026b0a0d000);

// ANCHOR: harness
/// What the rest of the firmware shares with the BLE task, and what it
/// reported.
pub struct Lab {
    pub readings: Watch<CriticalSectionRawMutex, Reading, 2>,
    pub settings: Watch<CriticalSectionRawMutex, Settings, 2>,
    events: RefCell<Vec<Event>>,
}

impl Lab {
    pub fn new() -> Self {
        let lab = Self {
            readings: Watch::new(),
            settings: Watch::new(),
            events: RefCell::new(Vec::new()),
        };
        lab.settings.sender().send(Settings::default());
        lab
    }

    /// Runs the peripheral and `script`, the phone, side by side until the
    /// script ends; five seconds at most.
    pub fn run(&self, script: impl AsyncFnOnce(&Central)) {
        let (transport, central) = lab_central::link(MAC);
        // As on the S3: HCI bytes behind bt-hci's ExternalController.
        let controller: ExternalController<_, 10> = ExternalController::new(transport);
        let shared = Shared {
            readings: &self.readings,
            settings: &self.settings,
        };
        let advertising = Advertising {
            address: advert::static_address(MAC),
            round: ROUND,
        };
        let report = |event| self.events.borrow_mut().push(event);
        let peripheral = serve(controller, advertising, shared, report);
        let phone = with_timeout(Duration::from_secs(5), script(&central));
        match block_on(select(peripheral, phone)) {
            Either::First(result) => panic!("the peripheral stopped: {result:?}"),
            Either::Second(Err(_)) => panic!("the script did not finish in 5 s"),
            Either::Second(Ok(())) => {}
        }
    }

    pub fn events(&self) -> Vec<Event> {
        self.events.borrow().clone()
    }

    pub fn reading(&self, centi_celsius: i32, centi_percent: u32) {
        self.readings.sender().send(Reading {
            centi_celsius: Some(centi_celsius),
            centi_percent: Some(centi_percent),
        });
    }
}
// ANCHOR_END: harness
