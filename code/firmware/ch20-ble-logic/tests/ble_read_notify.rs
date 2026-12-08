//! A phone reads the temperature, subscribes, and is notified of changes.

mod common;

use common::{ENVIRONMENTAL_SENSING, HUMIDITY, Lab, TEMPERATURE};
use lab_central::{Client, Entry, Sender, properties};

// ANCHOR: read_notify
#[test]
fn a_phone_reads_the_temperature_and_hears_it_change() {
    let lab = Lab::new();
    lab.reading(2150, 4520);
    lab.run(async |central| {
        central.advertisement().await;
        central.connect().unwrap();
        let phone = Client::new(central);
        let temperature = phone
            .find(ENVIRONMENTAL_SENSING, TEMPERATURE)
            .await
            .unwrap();
        assert_eq!(
            temperature.properties,
            properties::READ | properties::NOTIFY
        );
        // 21.50 degrees: 2150 = 0x0866, least significant byte first.
        assert_eq!(
            phone.read(temperature.value_handle).await.unwrap(),
            [0x66, 0x08]
        );

        phone.subscribe(&temperature).await.unwrap();
        lab.reading(2155, 4520);
        let notification = phone.notification().await.unwrap();
        assert_eq!(notification.handle, temperature.value_handle);
        assert_eq!(notification.value, [0x6b, 0x08]);
        // The humidity did not change, and nobody subscribed to it: the next
        // notification is the next temperature.
        lab.reading(2160, 4530);
        let notification = phone.notification().await.unwrap();
        assert_eq!(notification.value, [0x70, 0x08]);
        // The new humidity was stored but not notified: a read returns it,
        // and the link carried two notifications in all.
        let humidity = phone.find(ENVIRONMENTAL_SENSING, HUMIDITY).await.unwrap();
        assert_eq!(
            phone.read(humidity.value_handle).await.unwrap(),
            [0xb2, 0x11]
        );
        let notifications = central
            .trace()
            .iter()
            .filter(|entry| {
                matches!(entry, Entry::Pdu { sender: Sender::Peripheral, bytes }
                    if bytes.first() == Some(&0x1b))
            })
            .count();
        assert_eq!(notifications, 2);
    });
}
// ANCHOR_END: read_notify
