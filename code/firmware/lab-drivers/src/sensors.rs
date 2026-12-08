//! The sensor board: Chapter 24's five sensors as one value, over any bus
//! that speaks embedded-hal-async's `I2c`. The firmware hands it devices on
//! the carrier's shared bus; the host's tests hand it a fake one.

use core::fmt;

use ch24_board_models_logic::amg8833::{Amg8833, Frame};
use ch24_board_models_logic::tcs34725::Tcs34725;
use ch24_board_models_logic::wiring::{
    AHT20, AMG8833, BMP280, Device, INA226, SHUNT_MILLIOHMS, TCS34725,
};
use edrv_bme280::BME280;
use embedded_aht20::Aht20;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::i2c::I2c;
use ina226::INA226;
use lab_core::{Present, Sample, centi};

/// The largest current the INA226's calibration allows for.
const MAX_AMPS: f64 = 0.8;

// ANCHOR: board
/// The sensors that answered when the board started; a missing one is
/// `None`, and the board reads what is there.
pub struct SensorBoard<I2C: I2c, D> {
    aht20: Option<Aht20<I2C, D>>,
    bmp280: Option<BME280<I2C>>,
    ina226: Option<INA226<I2C>>,
    tcs34725: Option<Tcs34725<I2C>>,
    amg8833: Option<Amg8833<I2C>>,
    delay: D,
}

/// Whether one sensor answered at start-up, for the console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub device: Device,
    pub ready: bool,
}
// ANCHOR_END: board

impl fmt::Display for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Device { name, address } = self.device;
        let state = if self.ready { "ready" } else { "missing" };
        write!(f, "{name} at {address:#04x}: {state}")
    }
}

/// Keeps a sensor that started, and notes whether it did.
fn keep<T, E>(device: Device, started: Result<T, E>) -> (Option<T>, Found) {
    let ready = started.is_ok();
    (started.ok(), Found { device, ready })
}

impl<I2C, D> SensorBoard<I2C, D>
where
    I2C: I2c,
    D: DelayNs + Clone,
{
    // ANCHOR: start
    /// Starts every sensor at its address in the shared wiring, each on a
    /// device of its own that `device` makes (on a shared bus, a handle to
    /// it). A sensor that does not answer is left out.
    pub async fn start(
        mut device: impl FnMut() -> I2C,
        delay: D,
    ) -> (Self, [Found; 5]) {
        let aht20 = Aht20::new(device(), AHT20.address, delay.clone()).await;
        let mut bmp280 = BME280::new(device(), BMP280.address);
        let bmp280 = bmp280.init().await.map(|()| bmp280);
        let mut ina226 = INA226::new(device(), INA226.address);
        let shunt_ohms = f64::from(SHUNT_MILLIOHMS) / 1000.0;
        let ina226 = ina226
            .callibrate(shunt_ohms, MAX_AMPS)
            .await
            .map(|()| ina226);
        let mut tcs34725 = Tcs34725::new(device());
        let tcs34725 = tcs34725.start(&mut delay.clone()).await.map(|()| tcs34725);
        let mut amg8833 = Amg8833::new(device(), AMG8833.address);
        let amg8833 = amg8833.start().await.map(|()| amg8833);

        let (aht20, a) = keep(AHT20, aht20);
        let (bmp280, b) = keep(BMP280, bmp280);
        let (ina226, c) = keep(INA226, ina226);
        let (tcs34725, d) = keep(TCS34725, tcs34725);
        let (amg8833, e) = keep(AMG8833, amg8833);
        let board = Self {
            aht20,
            bmp280,
            ina226,
            tcs34725,
            amg8833,
            delay,
        };
        (board, [a, b, c, d, e])
    }
    // ANCHOR_END: start

    /// The alarms the sensors that answered can feed.
    pub fn present(&self) -> Present {
        Present {
            air: self.aht20.is_some(),
            supply: self.ina226.is_some(),
        }
    }

    /// Whether no sensor answered: the sensor board is not plugged in.
    pub fn is_empty(&self) -> bool {
        self.aht20.is_none()
            && self.bmp280.is_none()
            && self.ina226.is_none()
            && self.tcs34725.is_none()
            && self.amg8833.is_none()
    }

    // ANCHOR: sample
    /// Reads every sensor that is there: one sample, and the thermal camera's
    /// frame for the dashboard.
    pub async fn sample(&mut self) -> (Sample, Option<Frame>) {
        let mut sample = Sample::default();
        if let Some(aht20) = &mut self.aht20
            && let Ok(measured) = aht20.measure().await
        {
            sample.temperature = Some(centi(f64::from(measured.temperature.0)));
            sample.humidity =
                Some(centi(f64::from(measured.relative_humidity.value())));
        }
        if let Some(bmp280) = &mut self.bmp280
            && let Ok(measured) = bmp280.read_measurement(self.delay.clone()).await
        {
            // Pascals are hundredths of a hectopascal.
            sample.pressure = i32::try_from(measured.pressure_pa()).ok();
        }
        if let Some(ina226) = &mut self.ina226
            && let Ok(Some(amps)) = ina226.current_amps().await
        {
            // Hundredths of a milliamp.
            sample.current = Some(centi(amps * 1000.0));
        }
        if let Some(tcs34725) = &mut self.tcs34725
            && let Ok(light) = tcs34725.rgbc().await
        {
            sample.light = Some(light.clear);
        }
        let mut frame = None;
        if let Some(amg8833) = &mut self.amg8833
            && let Ok(image) = amg8833.frame().await
        {
            sample.surface = Some(image.hottest());
            frame = Some(image);
        }
        (sample, frame)
    }
    // ANCHOR_END: sample
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;

    use embassy_futures::block_on;
    use embedded_hal_async::i2c::{
        ErrorKind, ErrorType, NoAcknowledgeSource, Operation,
    };

    use super::*;

    /// A carrier with the sensor board unplugged: nothing answers.
    struct Nobody;

    impl ErrorType for Nobody {
        type Error = ErrorKind;
    }

    impl I2c for Nobody {
        async fn transaction(
            &mut self,
            _address: u8,
            _operations: &mut [Operation<'_>],
        ) -> Result<(), ErrorKind> {
            Err(ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address))
        }
    }

    #[derive(Clone)]
    struct NoWait;

    impl DelayNs for NoWait {
        async fn delay_ns(&mut self, _ns: u32) {}
    }

    #[test]
    fn an_unplugged_sensor_board_is_reported_and_read_as_empty() {
        let (mut board, found) = block_on(SensorBoard::start(|| Nobody, NoWait));
        let lines = found.map(|found| found.to_string());
        assert_eq!(
            lines,
            [
                "aht20 at 0x38: missing",
                "bmp280 at 0x76: missing",
                "ina226 at 0x41: missing",
                "tcs34725 at 0x29: missing",
                "amg8833 at 0x68: missing",
            ]
        );
        assert!(board.is_empty());
        assert_eq!(board.present(), Present::default());
        let (sample, frame) = block_on(board.sample());
        assert!(sample.is_empty());
        assert!(frame.is_none());
    }
}
