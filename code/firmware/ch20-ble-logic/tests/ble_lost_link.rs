//! A link that ends before the host takes it: a phone at the edge of range
//! connects and is gone at once.

mod common;

use ch20_ble_logic::Event;
use common::{ENVIRONMENTAL_SENSING, Lab, ROUND, TEMPERATURE};
use embassy_time::Instant;
use lab_central::Client;

// ANCHOR: lost_link
#[test]
fn a_link_lost_before_it_was_accepted_costs_one_round() {
    let lab = Lab::new();
    lab.run(async |central| {
        central.advertisement().await;
        // Connection Complete and Disconnection Complete reach the host
        // together: the application never sees this connection.
        central.connect().unwrap();
        central.disconnect();
        let lost = Instant::now();
        // The round ends, and the next one advertises again.
        central.advertisement().await;
        assert!(lost.elapsed() <= ROUND * 2);
        central.connect().unwrap();
        let phone = Client::new(central);
        phone
            .find(ENVIRONMENTAL_SENSING, TEMPERATURE)
            .await
            .unwrap();
    });
    assert_eq!(lab.events(), [Event::Advertising, Event::Connected]);
}
// ANCHOR_END: lost_link
