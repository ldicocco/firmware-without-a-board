//! The AMG8833 and TCS34725 drivers against a mock bus (Chapter 10's method):
//! each test lists the transactions the driver must make, byte for byte.

use ch06_sensor_pipeline_logic::Temperature;
use ch24_board_models_logic::Error;
use ch24_board_models_logic::amg8833::Amg8833;
use ch24_board_models_logic::tcs34725::{ADDRESS, Rgbc, Tcs34725};
use embassy_futures::block_on;
use embedded_hal_mock::eh1::delay::{CheckedDelay, Transaction as Delay};
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};

const AMG8833: u8 = 0x68;

#[test]
fn the_camera_starts_and_reads_a_frame() {
    // A uniform 30 °C scene (120 quarters, 0x0078) on a 24.5 °C board.
    let pixels: Vec<u8> = [0x78, 0x00].repeat(64);
    let expected = [
        Transaction::write(AMG8833, vec![0x00, 0x00]),
        Transaction::write(AMG8833, vec![0x01, 0x3f]),
        Transaction::write(AMG8833, vec![0x02, 0x00]),
        Transaction::write_read(AMG8833, vec![0x0e], vec![0x88, 0x01]),
        Transaction::write_read(AMG8833, vec![0x80], pixels),
    ];
    let mut camera = Amg8833::new(Mock::new(&expected), AMG8833);

    block_on(camera.start()).unwrap();
    let board = block_on(camera.thermistor()).unwrap();
    let frame = block_on(camera.frame()).unwrap();

    assert_eq!(board, Temperature::from_centi(2450));
    assert_eq!(frame.hottest(), Temperature::from_centi(3000));
    assert_eq!(frame.mean(), Temperature::from_centi(3000));
    camera.release().done();
}

#[test]
fn the_color_sensor_checks_its_id_and_waits_before_converting() {
    let expected = [
        Transaction::write_read(ADDRESS, vec![0x92], vec![0x44]),
        Transaction::write(ADDRESS, vec![0x81, 0xf6]),
        Transaction::write(ADDRESS, vec![0x8f, 0x00]),
        Transaction::write(ADDRESS, vec![0x80, 0x01]),
        Transaction::write(ADDRESS, vec![0x80, 0x03]),
        Transaction::write_read(ADDRESS, vec![0x93], vec![0x00]),
        Transaction::write_read(ADDRESS, vec![0x93], vec![0x01]),
        Transaction::write_read(
            ADDRESS,
            vec![0xb4],
            vec![0xe8, 0x03, 0x2c, 0x01, 0x90, 0x01, 0xc8, 0x00],
        ),
    ];
    let mut delay = CheckedDelay::new(&[Delay::async_delay_us(2_400)]);
    let mut sensor = Tcs34725::new(Mock::new(&expected));

    block_on(sensor.start(&mut delay)).unwrap();
    assert_eq!(block_on(sensor.rgbc()), Err(Error::NotReady));
    let light = block_on(sensor.rgbc()).unwrap();

    assert_eq!(
        light,
        Rgbc {
            clear: 1000,
            red: 300,
            green: 400,
            blue: 200
        }
    );
    assert_eq!(light.to_string(), "clear 1000 red 300 green 400 blue 200");
    sensor.release().done();
    delay.done();
}

#[test]
fn another_part_at_the_address_is_refused() {
    let expected = [Transaction::write_read(ADDRESS, vec![0x92], vec![0x60])];
    let mut delay = CheckedDelay::new(&[]);
    let mut sensor = Tcs34725::new(Mock::new(&expected));

    let refused = block_on(sensor.start(&mut delay));

    assert_eq!(refused, Err(Error::WrongPart { found: 0x60 }));
    sensor.release().done();
    delay.done();
}
