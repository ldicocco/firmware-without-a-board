//! A phone writes the alarm limits; the firmware checks them.

mod common;

use ch20_ble_logic::Event;
use ch20_ble_logic::limits::{self, Refused};
use ch21_storage_logic::Settings;
use common::{ALARM_LIMITS, LAB_SERVICE, Lab};
use lab_central::{Client, Uuid};

// ANCHOR: limits
#[test]
fn a_phone_sets_the_alarm_limits_and_bad_ones_are_refused() {
    let lab = Lab::new();
    lab.run(async |central| {
        central.advertisement().await;
        central.connect().unwrap();
        let phone = Client::new(central);
        let limits = phone.find(LAB_SERVICE, ALARM_LIMITS).await.unwrap();
        let handle = limits.value_handle;
        let defaults = limits::encode(&Settings::default());
        assert_eq!(phone.read(handle).await.unwrap(), defaults);
        // Its user description, for a generic app to show.
        let descriptors = phone.descriptors(&limits).await.unwrap();
        assert_eq!(descriptors, [(handle + 1, Uuid::Short(0x2901))]);
        let description = phone.read(handle + 1).await.unwrap();
        assert_eq!(description, b"Alarm limits, 0.01 C");

        // 15.00 to 28.00 degrees.
        let wanted = [0xdc, 0x05, 0xf0, 0x0a];
        phone.write(handle, &wanted).await.unwrap();
        assert_eq!(phone.read(handle).await.unwrap(), wanted);

        // Two bytes, then a low limit above the high one.
        let short = phone.write(handle, &[0xdc, 0x05]).await.unwrap_err();
        assert_eq!(short.code(), Some(0x0d));
        let swapped = phone
            .write(handle, &[0xf0, 0x0a, 0xdc, 0x05])
            .await
            .unwrap_err();
        assert_eq!(swapped.code(), Some(0x13));
        assert_eq!(phone.read(handle).await.unwrap(), wanted);
    });
    let settings = lab.settings.try_get().unwrap();
    assert_eq!((settings.alarm_low, settings.alarm_high), (1500, 2800));
    assert_eq!(
        lab.events(),
        [
            Event::Advertising,
            Event::Connected,
            Event::LimitsChanged {
                low: 1500,
                high: 2800
            },
            Event::LimitsRefused(Refused::Length),
            Event::LimitsRefused(Refused::NotAllowed),
        ]
    );
}
// ANCHOR_END: limits
