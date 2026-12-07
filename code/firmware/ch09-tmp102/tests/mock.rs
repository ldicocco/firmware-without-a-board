//! The TMP102 driver against a mock bus (Chapter 10). Each test lists the
//! transactions the driver must make, byte for byte, and what the "device"
//! answers; the mock fails the test on any other transaction, and `done()` fails
//! it if an expected one never came. These are integration tests: they see the
//! driver's public API only, as a program using the crate does.

use ch09_tmp102::{Address, Configuration, Error, POWER_UP, Temperature, Tmp102};
use embassy_futures::block_on;
use embedded_hal_async::i2c::{ErrorKind, NoAcknowledgeSource};
use embedded_hal_mock::eh1::delay::{CheckedDelay, Transaction as Delay};
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};

// ANCHOR: first
/// The TMP102 with ADD0 to ground.
const TMP102: u8 = 0x48;

#[test]
fn reads_the_temperature_with_one_write_read() {
    // Pointer 0 (the temperature register), then two bytes: 0x1900 is 25 °C.
    let expected = [Transaction::write_read(
        TMP102,
        vec![0x00],
        vec![0x19, 0x00],
    )];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);

    let temperature = block_on(tmp102.temperature());

    assert_eq!(temperature, Ok(Temperature::from_celsius(25)));
    tmp102.release().done();
}
// ANCHOR_END: first

#[test]
fn negative_temperatures_keep_their_sign() {
    let expected = [Transaction::write_read(
        TMP102,
        vec![0x00],
        vec![0xe7, 0x00],
    )];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);
    assert_eq!(
        block_on(tmp102.temperature()),
        Ok(Temperature::from_celsius(-25))
    );
    tmp102.release().done();
}

#[test]
fn every_address_is_on_the_wire() {
    for (address, byte) in [
        (Address::Ground, 0x48),
        (Address::Supply, 0x49),
        (Address::Sda, 0x4a),
        (Address::Scl, 0x4b),
    ] {
        let expected = [Transaction::write_read(byte, vec![0x00], vec![0, 0])];
        let mut tmp102 = Tmp102::new(Mock::new(&expected), address);
        assert_eq!(block_on(tmp102.temperature()), Ok(Temperature::default()));
        tmp102.release().done();
    }
}

// ANCHOR: limits
#[test]
fn writes_limits_low_then_high() {
    // 26 °C is 416 sixteenths, 0x1A00 in the 12-bit format; 30 °C is 0x1E00.
    let expected = [
        Transaction::write(TMP102, vec![0x02, 0x1a, 0x00]),
        Transaction::write(TMP102, vec![0x03, 0x1e, 0x00]),
    ];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);
    let (low, high) = (Temperature::from_celsius(26), Temperature::from_celsius(30));

    assert_eq!(block_on(tmp102.set_limits(low, high)), Ok(()));
    tmp102.release().done();
}

#[test]
fn a_limit_out_of_range_never_reaches_the_bus() {
    // No transactions expected: any write at all fails the test.
    let mut tmp102 = Tmp102::new(Mock::new(&[]), Address::Ground);
    let hot = Temperature::from_sixteenths(200 * 16);

    let result = block_on(tmp102.set_limits(Temperature::from_celsius(20), hot));

    assert_eq!(result, Err(Error::OutOfRange(hot)));
    tmp102.release().done();
}
// ANCHOR_END: limits

#[test]
fn reading_the_extended_format_changes_how_limits_decode() {
    // The configuration with EM set; then limits of 20 °C and 200 °C, which only the
    // 13-bit format holds: shifted left by three, not four.
    let extended = POWER_UP | 1 << 4;
    let expected = [
        Transaction::write_read(TMP102, vec![0x01], extended.to_be_bytes().to_vec()),
        Transaction::write_read(TMP102, vec![0x02], vec![0x0a, 0x00]),
        Transaction::write_read(TMP102, vec![0x03], vec![0x64, 0x00]),
    ];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);

    let config = block_on(tmp102.configuration()).expect("the mock answers");
    let limits = block_on(tmp102.limits());

    assert!(config.extended);
    assert_eq!(
        limits,
        Ok((
            Temperature::from_celsius(20),
            Temperature::from_sixteenths(200 * 16)
        ))
    );
    tmp102.release().done();
}

// ANCHOR: one_shot
#[test]
fn a_one_shot_shuts_down_converts_and_waits() {
    let shutdown = POWER_UP | 1 << 8;
    let one_shot = shutdown | 1 << 15;
    let expected = [
        // Read the configuration, then write it back twice: shutdown, then OS.
        Transaction::write_read(TMP102, vec![0x01], POWER_UP.to_be_bytes().to_vec()),
        Transaction::write(TMP102, vec![0x01, 0x61, 0xa0]),
        Transaction::write(TMP102, vec![0x01, 0xe1, 0xa0]),
        // After the wait: OS reads 1, the conversion is done; then the result.
        Transaction::write_read(TMP102, vec![0x01], one_shot.to_be_bytes().to_vec()),
        Transaction::write_read(TMP102, vec![0x00], vec![0x19, 0x00]),
    ];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);
    // The driver must wait the datasheet's worst case, 35 ms, asynchronously.
    let mut delay = CheckedDelay::new(&[Delay::async_delay_ms(35)]);

    let temperature = block_on(tmp102.one_shot(&mut delay));

    assert_eq!(temperature, Ok(Temperature::from_celsius(25)));
    tmp102.release().done();
    delay.done();
}
// ANCHOR_END: one_shot

#[test]
fn a_one_shot_that_never_finishes_times_out() {
    let shutdown = POWER_UP | 1 << 8;
    let expected = [
        Transaction::write_read(TMP102, vec![0x01], POWER_UP.to_be_bytes().to_vec()),
        Transaction::write(TMP102, vec![0x01, 0x61, 0xa0]),
        Transaction::write(TMP102, vec![0x01, 0xe1, 0xa0]),
        // OS still reads 0: no temperature read follows.
        Transaction::write_read(TMP102, vec![0x01], shutdown.to_be_bytes().to_vec()),
    ];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);
    let mut delay = CheckedDelay::new(&[Delay::async_delay_ms(35)]);

    assert_eq!(block_on(tmp102.one_shot(&mut delay)), Err(Error::Timeout));
    tmp102.release().done();
    delay.done();
}

// ANCHOR: bus_error
#[test]
fn a_missing_device_is_a_bus_error() {
    let nack = ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address);
    let expected =
        [Transaction::write_read(TMP102, vec![0x00], vec![0, 0]).with_error(nack)];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);

    let error = block_on(tmp102.temperature()).expect_err("nobody answered");

    assert_eq!(error, Error::Bus(nack));
    assert_eq!(
        error.to_string(),
        "I²C bus: The device did not acknowledge its address"
    );
    tmp102.release().done();
}
// ANCHOR_END: bus_error

#[test]
fn a_configuration_is_written_as_it_reads() {
    let config = Configuration {
        shutdown: true,
        ..Configuration::default()
    };
    let expected = [Transaction::write(TMP102, vec![0x01, 0x61, 0xa0])];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);
    assert_eq!(block_on(tmp102.set_configuration(config)), Ok(()));
    tmp102.release().done();
}
