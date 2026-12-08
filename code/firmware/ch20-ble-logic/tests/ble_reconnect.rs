//! The phone leaves, and the Lab Monitor advertises for the next one.

mod common;

use ch20_ble_logic::Event;
use common::{ENVIRONMENTAL_SENSING, Lab, TEMPERATURE};
use lab_central::{Client, Disconnected};

// ANCHOR: reconnect
#[test]
fn the_monitor_advertises_again_when_the_phone_leaves() {
    let lab = Lab::new();
    lab.run(async |central| {
        for _ in 0..2 {
            central.advertisement().await;
            central.connect().unwrap();
            let phone = Client::new(central);
            phone
                .find(ENVIRONMENTAL_SENSING, TEMPERATURE)
                .await
                .unwrap();
            central.disconnect();
            assert_eq!(central.disconnected(), Some(Disconnected::ByCentral));
        }
        central.advertisement().await;
    });
    let visit = [
        Event::Advertising,
        Event::Connected,
        // 0x13: Remote User Terminated Connection.
        Event::Disconnected { reason: 0x13 },
    ];
    assert_eq!(
        lab.events(),
        [&visit[..], &visit[..], &[Event::Advertising]].concat()
    );
}
// ANCHOR_END: reconnect
