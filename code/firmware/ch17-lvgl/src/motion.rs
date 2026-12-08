//! The board's motion sensors, read in the screen's frame: x to the right, y down
//! the screen, z into the case. The Mosaico has a BMI270 and a BMM150 that already
//! read in that frame; the AMOLED 1.8 has a QMI8658 that is turned a quarter turn
//! on its board, and no magnetometer.

use ch09_i2c_drivers::Error;
#[cfg(feature = "s31")]
use ch09_i2c_drivers::bmi270::{self, Bmi270};
#[cfg(feature = "s31")]
use ch09_i2c_drivers::bmm150::{self, Bmm150, MagneticField};
use ch17_lab_model::Attitude;
use embassy_embedded_hal::shared_bus::I2cDeviceError;
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
#[cfg(feature = "s31")]
use embassy_time::Delay;
use esp_hal::Async;
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::time::Rate;
use static_cell::StaticCell;

use crate::BusParts;
#[cfg(feature = "s3")]
use crate::qmi8658::Qmi8658;

// ANCHOR: bus
/// The board's I²C bus, shared by the sensors as in Chapter 9.
type Bus = Mutex<CriticalSectionRawMutex, I2c<'static, Async>>;
type Device = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;
/// What a sensor's read returns when it fails.
pub type SensorError = Error<I2cDeviceError<esp_hal::i2c::master::Error>>;

static BUS: StaticCell<Bus> = StaticCell::new();

/// Starts the bus at 400 kHz. Call it once: the bus is a static.
fn bus(parts: BusParts) -> &'static Bus {
    let config = Config::default().with_frequency(Rate::from_khz(400));
    let i2c = I2c::new(parts.i2c, config)
        .expect("400 kHz is a valid frequency")
        .with_sda(parts.sda)
        .with_scl(parts.scl)
        .into_async();
    BUS.init(Mutex::new(i2c))
}
// ANCHOR_END: bus

// ANCHOR: sensors
/// The accelerometer, and the magnetometer if the board has one.
pub struct Sensors {
    #[cfg(feature = "s31")]
    imu: Bmi270<Device>,
    #[cfg(feature = "s31")]
    compass: Bmm150<Device>,
    #[cfg(feature = "s3")]
    imu: Qmi8658<Device>,
}

impl Sensors {
    /// Starts the bus and the sensors on it.
    #[cfg(feature = "s31")]
    pub async fn new(parts: BusParts) -> Result<Self, SensorError> {
        let bus = bus(parts);
        let imu = Bmi270::new(I2cDevice::new(bus), bmi270::ADDRESS, &mut Delay).await?;
        let address = bmm150::MOSAICO_ADDRESSES[0];
        let compass = Bmm150::new(I2cDevice::new(bus), address, &mut Delay).await?;
        Ok(Self { imu, compass })
    }

    #[cfg(feature = "s3")]
    pub async fn new(parts: BusParts) -> Result<Self, SensorError> {
        let imu = Qmi8658::new(I2cDevice::new(bus(parts))).await?;
        Ok(Self { imu })
    }

    /// Reads the sensors once.
    #[cfg(feature = "s31")]
    pub async fn read(&mut self) -> Result<Attitude, SensorError> {
        let a = self.imu.acceleration().await?;
        let MagneticField { x, y, z } = self.compass.field().await?;
        Ok(Attitude {
            acceleration: [a.x, a.y, a.z],
            field: Some([x, y, z]),
        })
    }

    #[cfg(feature = "s3")]
    pub async fn read(&mut self) -> Result<Attitude, SensorError> {
        let a = self.imu.acceleration().await?;
        // The QMI8658's x runs up the screen and its y to the right.
        Ok(Attitude {
            acceleration: [a.y, -a.x, a.z],
            field: None,
        })
    }
}
// ANCHOR_END: sensors
