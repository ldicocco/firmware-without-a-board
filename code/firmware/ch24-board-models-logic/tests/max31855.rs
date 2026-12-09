//! The MAX31855's frame against the datasheet's examples, both ways, and the
//! driver against a mock SPI device: one transaction, one 32-bit read.

use ch06_sensor_pipeline_logic::Temperature;
use ch24_board_models_logic::max31855::{Error, Fault, Max31855, NoReading, Reading};
use embassy_futures::block_on;
use embedded_hal_mock::eh1::spi::{Mock, Transaction};

fn celsius(centi: i32) -> Temperature {
    Temperature::from_centi(centi)
}

// ANCHOR: datasheet
/// The datasheet's probe examples: hundredths of a degree, and the 14 bits of
/// D31..D18 that stand for them.
const PROBE: [(i32, u32); 8] = [
    (160_000, 0b01_1001_0000_0000),
    (100_000, 0b00_1111_1010_0000),
    (10_075, 0b00_0001_1001_0011),
    (2500, 0b00_0000_0110_0100),
    (0, 0),
    (-25, 0b11_1111_1111_1111),
    (-100, 0b11_1111_1111_1100),
    (-25_000, 0b11_1100_0001_1000),
];

/// The cold junction's: the 12 bits of D15..D4. A sixteenth of a degree is
/// finer than a hundredth, so 100.5625 °C is 100.56, and -0.0625 is -0.06.
const JUNCTION: [(i32, u32); 8] = [
    (12_700, 0b0111_1111_0000),
    (10_056, 0b0110_0100_1001),
    (2500, 0b0001_1001_0000),
    (0, 0),
    (-6, 0b1111_1111_1111),
    (-100, 0b1111_1111_0000),
    (-2000, 0b1110_1100_0000),
    (-5500, 0b1100_1001_0000),
];

#[test]
fn the_datasheets_examples_decode_and_encode() {
    for (centi, bits) in PROBE {
        let frame = (bits << 18).to_be_bytes();
        let reading = Reading::try_from(frame).unwrap();
        assert_eq!(reading.probe(), celsius(centi), "{bits:#016b}");
        assert_eq!(
            Reading::nearest(celsius(centi), celsius(0)).frame(None),
            frame
        );
    }
    for (centi, bits) in JUNCTION {
        let frame = (bits << 4).to_be_bytes();
        let reading = Reading::try_from(frame).unwrap();
        assert_eq!(reading.junction(), celsius(centi), "{bits:#014b}");
        assert_eq!(
            Reading::nearest(celsius(0), celsius(centi)).frame(None),
            frame
        );
    }
}
// ANCHOR_END: datasheet

// ANCHOR: no_reading
#[test]
fn a_line_nobody_drives_is_no_converter() {
    // MISO with its pull-up and nothing on it: every bit high, the reserved
    // ones too.
    assert_eq!(Reading::try_from([0xff; 4]), Err(NoReading::NoConverter));
    // The fault bit alone names no fault: not a frame the part sends.
    assert_eq!(
        Reading::try_from((1_u32 << 16).to_be_bytes()),
        Err(NoReading::NoConverter)
    );
    // A line held low reads as 0 °C at both ends, which the frame cannot tell
    // from a real 0 °C.
    assert_eq!(
        Reading::try_from([0; 4]),
        Ok(Reading::nearest(celsius(0), celsius(0)))
    );
}

#[test]
fn each_fault_comes_back_with_its_bit() {
    let cold_junction = Reading::nearest(celsius(0), celsius(2450));
    for fault in [Fault::Open, Fault::ShortToGround, Fault::ShortToSupply] {
        let frame = cold_junction.frame(Some(fault));
        assert_eq!(Reading::try_from(frame), Err(NoReading::Fault(fault)));
    }
}
// ANCHOR_END: no_reading

#[test]
fn temperatures_round_to_the_nearest_step_and_stop_at_the_ends() {
    let reading = Reading::nearest(celsius(41_238), celsius(2459));
    assert_eq!(reading.probe(), celsius(41_250));
    assert_eq!(reading.junction(), celsius(2456));
    // 14 bits hold 2047.75 °C at most; 12 bits hold 127.9375 °C.
    let hot = Reading::nearest(celsius(500_000), celsius(50_000));
    assert_eq!(hot.probe(), celsius(204_775));
    assert_eq!(hot.junction(), celsius(12_793));
    let cold = Reading::nearest(celsius(-500_000), celsius(-50_000));
    assert_eq!(cold.probe(), celsius(-204_800));
    assert_eq!(cold.junction(), celsius(-12_800));
}

// ANCHOR: driver_test
#[test]
fn the_driver_reads_one_frame_in_one_transaction() {
    let hot = Reading::nearest(celsius(41_225), celsius(2456));
    let open = hot.frame(Some(Fault::Open));
    let expected = [
        Transaction::transaction_start(),
        Transaction::read_vec(hot.frame(None).to_vec()),
        Transaction::transaction_end(),
        Transaction::transaction_start(),
        Transaction::read_vec(open.to_vec()),
        Transaction::transaction_end(),
    ];
    let mut converter = Max31855::new(Mock::new(&expected));

    let reading = block_on(converter.read()).unwrap();
    assert_eq!(
        reading.to_string(),
        "probe 412.25 °C, cold junction 24.56 °C"
    );
    assert_eq!(
        block_on(converter.read()),
        Err(Error::NoReading(NoReading::Fault(Fault::Open)))
    );
    converter.release().done();
}
// ANCHOR_END: driver_test
