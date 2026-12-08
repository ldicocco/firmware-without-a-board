//! A scanner's view of the Lab Monitor: its advertisement, and what the host
//! told the controller to get there.

mod common;

use ch20_ble_logic::Event;
use common::Lab;
use lab_central::opcode;

// ANCHOR: scan
#[test]
fn a_scanner_finds_the_lab_monitor() {
    let lab = Lab::new();
    lab.run(async |central| {
        let advertisement = central.advertisement().await;
        assert!(advertisement.random);
        assert_eq!(advertisement.to_string(), "E4:58:7C:12:1A:2B");
        assert_eq!(advertisement.name().as_deref(), Some("LabMonitor-1A2B"));
        assert_eq!(advertisement.services(), [0x181a]);
        // What the host told the controller, in order, before it advertised.
        assert_eq!(
            central.commands(),
            [
                opcode::RESET,
                opcode::LE_SET_RANDOM_ADDRESS,
                opcode::SET_EVENT_MASK,
                opcode::SET_EVENT_MASK_PAGE_2,
                opcode::LE_SET_EVENT_MASK,
                opcode::LE_READ_FILTER_ACCEPT_LIST_SIZE,
                opcode::LE_READ_BUFFER_SIZE,
                opcode::HOST_BUFFER_SIZE,
                opcode::READ_BD_ADDR,
                opcode::LE_SET_ADVERTISING_PARAMETERS,
                opcode::LE_SET_ADVERTISING_DATA,
                opcode::LE_SET_SCAN_RESPONSE_DATA,
                opcode::LE_SET_ADVERTISING_ENABLE,
            ]
        );
    });
    assert_eq!(lab.events(), [Event::Advertising]);
}
// ANCHOR_END: scan
