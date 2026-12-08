//! The sensor board: five of esp32sim's device models, shared between the bus
//! and whoever holds a [`Sensors`].

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use ch24_board_models_logic::wiring::{
    AHT20, AMG8833, BMP280, Device, INA226, SENSORS, SHUNT_MILLIOHMS, TCS34725,
};
use esp_periph::i2c::I2cDevice;
use esp_soc::devices::amg8833::Amg8833;
use esp_soc::devices::imu_motion::ImuMotion;
use esp_soc::devices::ina226::Ina226;
use esp_soc::devices::{Aht20, Bmp280, Tcs34725};
use sim_harness::SharedDevice;

use crate::Conditions;

// ANCHOR: sensors
/// The sensor board's parts, each a model of esp32sim's. A clone is a second
/// handle to the same models: the board hands the bus one, a test may keep
/// another, to read a model's state or to change what it measures. (Do not
/// hold a borrow while the chip runs; see `SharedDevice`.)
#[derive(Clone)]
pub struct Sensors {
    pub aht20: SharedDevice<Aht20>,
    pub bmp280: SharedDevice<Bmp280>,
    pub ina226: SharedDevice<Ina226>,
    pub tcs34725: SharedDevice<Tcs34725>,
    pub amg8833: SharedDevice<Amg8833>,
}
// ANCHOR_END: sensors

impl fmt::Debug for Sensors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sensors").finish_non_exhaustive()
    }
}

impl Sensors {
    // ANCHOR: new
    /// The five models. The INA226 and the AMG8833 convert on a schedule, so
    /// they read the time from `clock`, which counts at `clock_hz`; the board
    /// keeps it at the chip's time.
    pub(crate) fn new(clock: &Arc<ImuMotion>, clock_hz: u64) -> Self {
        Self {
            aht20: SharedDevice::new(Aht20::new()),
            bmp280: SharedDevice::new(Bmp280::new()),
            ina226: SharedDevice::new(Ina226::new(Arc::clone(clock), clock_hz)),
            tcs34725: SharedDevice::new(Tcs34725::new()),
            amg8833: SharedDevice::new(Amg8833::new(Arc::clone(clock), clock_hz)),
        }
    }
    // ANCHOR_END: new

    // ANCHOR: apply
    /// Makes every model measure `lab`, each through its own setter and in its
    /// own units. The BMP280's model takes raw counts, which [`bmp280_counts`]
    /// finds for the temperature and pressure.
    pub(crate) fn apply(&self, lab: &Conditions) {
        self.aht20
            .borrow_mut()
            .set_reading(lab.air as f32, lab.humidity as f32);
        let (adc_t, adc_p) = bmp280_counts(lab.air, lab.pressure);
        self.bmp280.borrow_mut().set_raw(adc_t, adc_p);
        let shunt_millivolts =
            lab.supply_milliamps * f64::from(SHUNT_MILLIOHMS) / 1000.0;
        self.ina226
            .borrow_mut()
            .set_input(lab.supply_volts, shunt_millivolts);
        let share = |percent: u32| {
            // At most 1,024 counts, so the share fits a `u16`.
            u16::try_from(u32::from(lab.light) * percent / 100).unwrap_or(u16::MAX)
        };
        self.tcs34725
            .borrow_mut()
            .set_rgbc(lab.light, share(40), share(35), share(25));
        self.amg8833
            .borrow_mut()
            .set_temperatures(lab.air, lab.surface);
    }
    // ANCHOR_END: apply

    // ANCHOR: on_bus
    /// The models as the bus takes them, each at its address on the wiring
    /// and counting the times the chip addresses it.
    pub(crate) fn on_bus(
        &self,
        traffic: &Traffic,
    ) -> Vec<(Device, Box<dyn I2cDevice>)> {
        let wire = |device: Device, model: Box<dyn I2cDevice>| {
            let counter = traffic.counter(device);
            (
                device,
                Box::new(Counted { model, counter }) as Box<dyn I2cDevice>,
            )
        };
        vec![
            wire(AHT20, Box::new(self.aht20.clone())),
            wire(BMP280, Box::new(self.bmp280.clone())),
            wire(INA226, Box::new(self.ina226.clone())),
            wire(TCS34725, Box::new(self.tcs34725.clone())),
            wire(AMG8833, Box::new(self.amg8833.clone())),
        ]
    }
    // ANCHOR_END: on_bus
}

/// How often the chip addressed each sensor, for the board's report.
#[derive(Debug, Default)]
pub(crate) struct Traffic(Vec<(Device, Rc<Cell<u64>>)>);

impl Traffic {
    /// The counter of `device`, one of the sensors `new` made a counter for
    /// (any other gets a counter of its own that the report never shows). It
    /// survives chip resets, after which the bus gets fresh boxes.
    fn counter(&self, device: Device) -> Rc<Cell<u64>> {
        self.0
            .iter()
            .find(|(known, _)| *known == device)
            .map(|(_, counter)| Rc::clone(counter))
            .unwrap_or_default()
    }

    pub(crate) fn new() -> Self {
        let counters = SENSORS
            .into_iter()
            .map(|device| (device, Rc::default()))
            .collect();
        Self(counters)
    }

    /// One line per sensor: its address and how often it was addressed.
    pub(crate) fn report(&self, carrier: &str) -> String {
        self.0
            .iter()
            .map(|(device, counter)| {
                format!(
                    "[lab] {carrier}: {} at {:#04x} addressed {} times",
                    device.name,
                    device.address,
                    counter.get()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// A model on the bus that counts the address phases it acknowledges.
struct Counted {
    model: Box<dyn I2cDevice>,
    counter: Rc<Cell<u64>>,
}

impl I2cDevice for Counted {
    fn address(&self, configured: u8) -> u8 {
        self.model.address(configured)
    }

    fn start_address(&mut self, configured: u8, address: u8, read: bool) -> bool {
        let acknowledged = self.model.start_address(configured, address, read);
        if acknowledged {
            self.counter.set(self.counter.get() + 1);
        }
        acknowledged
    }

    fn pins(&self) -> Option<(u8, u8)> {
        self.model.pins()
    }

    fn start(&mut self, read: bool) -> bool {
        self.model.start(read)
    }

    fn write(&mut self, byte: u8) -> bool {
        self.model.write(byte)
    }

    fn read(&mut self) -> u8 {
        self.model.read()
    }

    fn stop(&mut self) {
        self.model.stop();
    }
}

// ANCHOR: bmp280_counts
/// The raw counts the BMP280's model must report for `celsius` and
/// `hectopascals`. The model takes counts, as the sensor's converter makes
/// them, and the firmware's driver turns them back into a temperature and a
/// pressure with the calibration in the part. So the board asks the model
/// itself: it searches for the counts whose compensation gives the value,
/// temperature first, since the pressure's compensation depends on it.
pub(crate) fn bmp280_counts(celsius: f64, hectopascals: f64) -> (u32, u32) {
    let mut scratch = Bmp280::new();
    let mut compensate = |adc_t: u32, adc_p: u32| {
        scratch.set_raw(adc_t, adc_p);
        // Register 0xF4: one sample of each, forced mode, which publishes it.
        scratch.start(false);
        scratch.write(0xf4);
        scratch.write(0x25);
        scratch.compensate()
    };
    // Hundredths of a degree, and pascals in 1/256 (the datasheet's Q24.8).
    let centi = (celsius * 100.0).round() as i64;
    let q24_8 = (hectopascals * 100.0 * 256.0).round() as i64;
    // The temperature grows with its count, the pressure falls with its own.
    let adc_t = search(|adc_t| i64::from(compensate(adc_t, 0).0) >= centi);
    let adc_p = search(|adc_p| i64::from(compensate(adc_t, adc_p).1) <= q24_8);
    (adc_t, adc_p)
}

/// The smallest 20-bit count for which `reached` holds, if it holds from
/// there on (and the largest count if it never does).
fn search(mut reached: impl FnMut(u32) -> bool) -> u32 {
    let (mut low, mut high) = (0, 0x000f_ffff);
    while low < high {
        let middle = low + (high - low) / 2;
        if reached(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}
// ANCHOR_END: bmp280_counts

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bmp280_counts_compensate_back() {
        for (celsius, hpa) in [(25.08, 1006.53), (21.5, 1013.25), (35.0, 990.0)] {
            let (adc_t, adc_p) = bmp280_counts(celsius, hpa);
            let mut model = Bmp280::new();
            model.set_raw(adc_t, adc_p);
            model.start(false);
            model.write(0xf4);
            model.write(0x25);
            let (centi, q24_8) = model.compensate();
            assert!(
                (f64::from(centi) / 100.0 - celsius).abs() <= 0.01,
                "{centi}"
            );
            let pa = f64::from(q24_8) / 256.0;
            assert!((pa / 100.0 - hpa).abs() < 0.02, "{pa}");
        }
    }
}
