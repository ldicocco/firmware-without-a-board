//! The four touch drivers against a mock bus (Chapter 10's way): each test lists
//! the transactions a driver must make, byte for byte, and what the controller
//! answers. The answers are the bytes esp32sim's models give, so these tests and
//! the emulated runs agree on the wire format.

use ch15_touch_logic::{
    Cst92xx, Cst820, Error, Ft5x06, Gt911, TouchController, TouchPoint, cst92xx::Chip,
    gt911,
};
use embassy_futures::block_on;
use embedded_hal_async::i2c::{ErrorKind, NoAcknowledgeSource};
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};

fn point(id: u8, x: u16, y: u16) -> TouchPoint {
    TouchPoint { id, x, y }
}

const GT911: u8 = 0x14;

/// What the GT911's `new` reads: "911", firmware 0x1060, then 480 × 480.
fn gt911_identity() -> [Transaction; 2] {
    [
        Transaction::write_read(
            GT911,
            vec![0x81, 0x40],
            vec![b'9', b'1', b'1', 0, 0x60, 0x10],
        ),
        Transaction::write_read(GT911, vec![0x80, 0x48], vec![0xe0, 0x01, 0xe0, 0x01]),
    ]
}

// ANCHOR: gt911
#[test]
fn the_gt911_reads_a_point_and_clears_the_status() {
    let mut expected = gt911_identity().to_vec();
    expected.extend([
        // Ready, one point: track 0 at (0x0167, 0x01bf), size 20.
        Transaction::write_read(
            GT911,
            vec![0x81, 0x4e],
            vec![0x81, 0, 0x67, 0x01, 0xbf, 0x01, 20, 0, 0],
        ),
        // The host hands the buffer back.
        Transaction::write(GT911, vec![0x81, 0x4e, 0x00]),
        // Not ready: nothing new, and nothing to clear.
        Transaction::write_read(GT911, vec![0x81, 0x4e], vec![0x00; 9]),
    ]);
    let mut gt911 = block_on(Gt911::new(Mock::new(&expected), gt911::Address::IntHigh))
        .expect("a GT911");
    assert_eq!((gt911.resolution(), gt911.firmware()), ((480, 480), 0x1060));

    let first = block_on(gt911.read()).expect("a report");
    assert_eq!(first.as_slice(), [point(0, 0x167, 0x1bf)]);
    // The last report stands until a new one is ready.
    let second = block_on(gt911.read()).expect("no new report");
    assert_eq!(second, first);
    gt911.release().done();
}
// ANCHOR_END: gt911

#[test]
fn the_gt911_reads_further_points_only_when_there_are_some() {
    let mut expected = gt911_identity().to_vec();
    expected.extend([
        // Ready, two points; the first, track 3, at (10, 20).
        Transaction::write_read(
            GT911,
            vec![0x81, 0x4e],
            vec![0x82, 3, 10, 0, 20, 0, 9, 0, 0],
        ),
        // The second record starts at 0x8157.
        Transaction::write_read(
            GT911,
            vec![0x81, 0x57],
            vec![5, 0xe0, 0x01, 0x10, 0x00, 9, 0, 0],
        ),
        Transaction::write(GT911, vec![0x81, 0x4e, 0x00]),
    ]);
    let mut gt911 = block_on(Gt911::new(Mock::new(&expected), gt911::Address::IntHigh))
        .expect("a GT911");
    let touches = block_on(gt911.read()).expect("two points");
    assert_eq!(touches.as_slice(), [point(3, 10, 20), point(5, 480, 16)]);
    gt911.release().done();
}

#[test]
fn something_else_at_the_gt911_s_address_is_refused() {
    let expected = [Transaction::write_read(
        0x5d,
        vec![0x81, 0x40],
        vec![b'9', b'2', b'8', 0, 0, 0],
    )];
    let mut bus = Mock::new(&expected);
    let result = block_on(Gt911::new(&mut bus, gt911::Address::IntLow));
    assert!(matches!(
        result,
        Err(Error::WrongChip {
            expected: "GT911",
            ..
        })
    ));
    bus.done();
}

// ANCHOR: cst820
#[test]
fn the_cst820_reads_five_bytes_from_register_2() {
    let expected = [
        Transaction::write_read(0x15, vec![0xa7], vec![0xb7, 0x41, 0x02]),
        Transaction::write_read(0x15, vec![0x02], vec![1, 0x01, 0x67, 0x01, 0xbf]),
        Transaction::write_read(0x15, vec![0x02], vec![0, 0x01, 0x67, 0x01, 0xbf]),
    ];
    let mut cst820 =
        block_on(Cst820::new(Mock::new(&expected), (368, 448))).expect("a CST820");
    assert_eq!(cst820.firmware(), 2);
    let down = block_on(cst820.read()).expect("a finger");
    assert_eq!(down.as_slice(), [point(0, 0x167, 0x1bf)]);
    // No finger: the coordinates are stale and ignored.
    assert!(block_on(cst820.read()).expect("no finger").is_empty());
    cst820.release().done();
}
// ANCHOR_END: cst820

// ANCHOR: cst9220
#[test]
fn the_cst9220_reads_records_and_acknowledges_them() {
    let expected = [
        Transaction::write(0x5a, vec![0xd1, 0x01]),
        Transaction::write_read(
            0x5a,
            vec![0xd2, 0x04],
            vec![0x54, 0x68, 0x20, 0x92, 1, 0, 0, 0],
        ),
        Transaction::write_read(0x5a, vec![0xd1, 0xf8], vec![0xe0, 1, 0xe0, 1]),
        Transaction::write(0x5a, vec![0xd1, 0x09]),
        // (300, 123): x is 0x12c, y is 0x07b; their low nibbles share byte 3.
        Transaction::write_read(0x5a, vec![0xd0, 0x00], {
            let mut report = vec![0x06, 0x12, 0x07, 0xcb, 0, 1, 0xab];
            report.resize(27, 0);
            report
        }),
        Transaction::write(0x5a, vec![0xd0, 0x00, 0xab]),
        // A release record: one record, not pressed.
        Transaction::write_read(0x5a, vec![0xd0, 0x00], {
            let mut report = vec![0, 0, 0, 0, 0, 1, 0xab];
            report.resize(27, 0);
            report
        }),
        Transaction::write(0x5a, vec![0xd0, 0x00, 0xab]),
    ];
    let mut cst9220 = block_on(Cst92xx::new(Mock::new(&expected))).expect("a CST9220");
    assert_eq!(cst9220.chip(), Chip::Cst9220);
    assert_eq!(cst9220.resolution(), (480, 480));
    let down = block_on(cst9220.read()).expect("a finger");
    assert_eq!(down.as_slice(), [point(0, 300, 123)]);
    assert!(block_on(cst9220.read()).expect("a release").is_empty());
    cst9220.release().done();
}
// ANCHOR_END: cst9220

#[test]
fn a_cst9220_report_without_its_marker_is_refused() {
    let expected = [
        Transaction::write(0x5a, vec![0xd1, 0x01]),
        Transaction::write_read(
            0x5a,
            vec![0xd2, 0x04],
            vec![0x54, 0x68, 0x20, 0x92, 1, 0, 0, 0],
        ),
        Transaction::write_read(0x5a, vec![0xd1, 0xf8], vec![0xe0, 1, 0xe0, 1]),
        Transaction::write(0x5a, vec![0xd1, 0x09]),
        Transaction::write_read(0x5a, vec![0xd0, 0x00], vec![0; 27]),
        Transaction::write(0x5a, vec![0xd0, 0x00, 0xab]),
    ];
    let mut cst9220 = block_on(Cst92xx::new(Mock::new(&expected))).expect("a CST9220");
    assert_eq!(block_on(cst9220.read()), Err(Error::BadReport));
    cst9220.release().done();
}

// ANCHOR: cst9217
#[test]
fn the_cst9217_reports_two_contacts_by_their_numbers() {
    let expected = [
        Transaction::write(0x5a, vec![0xd1, 0x01]),
        Transaction::write_read(
            0x5a,
            vec![0xd2, 0x04],
            vec![0x54, 0x68, 0x17, 0x92, 1, 0, 0, 0],
        ),
        Transaction::write_read(0x5a, vec![0xd1, 0xf8], vec![0xd2, 1, 0xd2, 1]),
        Transaction::write(0x5a, vec![0xd1, 0x09]),
        // Contact 0 at (365, 165) first, then the count and the marker, then
        // contact 1 at (100, 300): its ID, 1, is in the high nibble of 0x16.
        Transaction::write_read(0x5a, vec![0xd0, 0x00], {
            let mut report = vec![0x06, 0x16, 0x0a, 0xd5, 0, 2, 0xab];
            report.extend([0x16, 0x06, 0x12, 0x4c, 0]);
            report.resize(27, 0);
            report
        }),
        Transaction::write(0x5a, vec![0xd0, 0x00, 0xab]),
    ];
    let mut cst9217 = block_on(Cst92xx::new(Mock::new(&expected))).expect("a CST9217");
    assert_eq!(cst9217.chip(), Chip::Cst9217);
    assert_eq!(cst9217.resolution(), (466, 466));
    let both = block_on(cst9217.read()).expect("two fingers");
    assert_eq!(both.as_slice(), [point(0, 365, 165), point(1, 100, 300)]);
    cst9217.release().done();
}
// ANCHOR_END: cst9217

#[test]
fn another_chip_id_is_refused() {
    let expected = [
        Transaction::write(0x5a, vec![0xd1, 0x01]),
        Transaction::write_read(
            0x5a,
            vec![0xd2, 0x04],
            vec![0x54, 0x68, 0x16, 0x98, 1, 0, 0, 0],
        ),
    ];
    let mut bus = Mock::new(&expected);
    let error = block_on(Cst92xx::new(bus.clone())).err();
    assert_eq!(
        error,
        Some(Error::WrongChip {
            expected: "CST9217 or CST9220",
            found: 0x9816
        })
    );
    bus.done();
}

// ANCHOR: ft5x06
#[test]
fn the_ft5x06_reads_two_fingers_in_one_transaction() {
    let mut records = vec![2];
    records.extend([0x81, 0x2c, 0x01, 0xd6, 0x40, 0x10]); // ID 0 at (300, 470)
    records.extend([0x80, 0x05, 0x10, 0x06, 0x40, 0x10]); // ID 1 at (5, 6)
    records.resize(31, 0xff);
    let expected = [
        Transaction::write_read(0x38, vec![0xa8], vec![0x11]),
        Transaction::write_read(0x38, vec![0xa3], vec![0x55]),
        Transaction::write_read(0x38, vec![0x02], records),
    ];
    let mut ft5x06 = block_on(Ft5x06::new(Mock::new(&expected), 0x38, (320, 480)))
        .expect("an FT5x06");
    assert_eq!(ft5x06.chip(), 0x55);
    let touches = block_on(ft5x06.read()).expect("two fingers");
    assert_eq!(touches.as_slice(), [point(0, 300, 470), point(1, 5, 6)]);
    ft5x06.release().done();
}
// ANCHOR_END: ft5x06

#[test]
fn a_missing_controller_is_a_bus_error() {
    let expected = [Transaction::write_read(0x38, vec![0xa8], vec![0])
        .with_error(ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address))];
    let mut bus = Mock::new(&expected);
    let result = block_on(Ft5x06::new(&mut bus, 0x38, (320, 480)));
    let Err(error) = result else {
        panic!("nothing answered, yet a driver was made");
    };
    assert_eq!(
        error.to_string(),
        "I²C bus: The device did not acknowledge its address"
    );
    bus.done();
}
