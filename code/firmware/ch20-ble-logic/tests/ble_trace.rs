//! A phone's visit, byte by byte: the ATT PDUs both ways, kept in
//! `golden/ble_trace.txt` for the book. `SIM_BLESS=1` rewrites the file.

mod common;

use std::fs;
use std::path::Path;

use common::{ALARM_LIMITS, ENVIRONMENTAL_SENSING, LAB_SERVICE, Lab, TEMPERATURE};
use lab_central::{Client, Service, Uuid};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/golden/ble_trace.txt");

fn service(services: &[Service], uuid: Uuid) -> &Service {
    services
        .iter()
        .find(|service| service.uuid == uuid)
        .expect("the Lab Monitor serves it")
}

#[test]
fn a_phone_visit_byte_by_byte() {
    let lab = Lab::new();
    lab.reading(2150, 4520);
    let mut trace = Vec::new();
    lab.run(async |central| {
        central.advertisement().await;
        central.connect().unwrap();
        let phone = Client::new(central);

        central.note("Which primary services are there, from handle 1 on?");
        let services = phone.services().await.unwrap();
        central.note("Which characteristics has Environmental Sensing?");
        let environment = service(&services, ENVIRONMENTAL_SENSING);
        let characteristics = phone.characteristics(environment).await.unwrap();
        let temperature = characteristics
            .into_iter()
            .find(|characteristic| characteristic.uuid == TEMPERATURE)
            .unwrap();
        central.note("Read the temperature.");
        phone.read(temperature.value_handle).await.unwrap();
        central.note("Subscribe: find its descriptors, write 1 into the CCCD.");
        phone.subscribe(&temperature).await.unwrap();
        central.note("The sensor reads 21.55 degrees.");
        lab.reading(2155, 4520);
        phone.notification().await.unwrap();

        central.note("Which characteristics has the Lab Monitor's own service?");
        let own = service(&services, LAB_SERVICE);
        let limits = phone
            .characteristics(own)
            .await
            .unwrap()
            .into_iter()
            .find(|characteristic| characteristic.uuid == ALARM_LIMITS)
            .unwrap();
        central.note("Set the alarm limits to 15.00 and 28.00 degrees.");
        phone
            .write(limits.value_handle, &[0xdc, 0x05, 0xf0, 0x0a])
            .await
            .unwrap();
        central.note("Set them the wrong way round.");
        phone
            .write(limits.value_handle, &[0xf0, 0x0a, 0xdc, 0x05])
            .await
            .unwrap_err();
        trace = central.trace();
    });

    let text: String = trace.iter().map(|entry| format!("{entry}\n")).collect();
    if std::env::var_os("SIM_BLESS").is_some() {
        fs::create_dir_all(Path::new(GOLDEN).parent().unwrap()).unwrap();
        fs::write(GOLDEN, &text).unwrap();
    } else {
        let golden =
            fs::read_to_string(GOLDEN).expect("SIM_BLESS=1 writes the golden file");
        assert_eq!(text, golden, "the trace changed; SIM_BLESS=1 accepts it");
    }
}
