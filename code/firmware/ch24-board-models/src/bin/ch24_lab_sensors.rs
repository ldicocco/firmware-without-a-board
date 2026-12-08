// harness: emulate exit-on="ch24_lab_sensors: done" max-seconds=10 args-s3="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8" args-s31="--board mosaico"
//! Chapter 24: the Lab Monitor's five sensors on the board each chip sits on,
//! at the addresses of the shared wiring. The program scans the bus, starts the
//! sensors that answer, then samples them once a second, a lab minute each as
//! in Chapter 17, and checks Chapter 17's alarms. Run on esp32sim's own boards,
//! where nobody has plugged the sensor board in, it says so and stops; Chapter
//! 24's tests run it on `lab-board`, which has the sensors.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch24-board-models --bin ch24_lab_sensors -- --board
//! waveshare-lcd4b --flash-mb 16 --psram-mb 8 --max-seconds 10`
//! `tools/fw.py s31 run -p ch24-board-models --bin ch24_lab_sensors -- --board
//! mosaico --max-seconds 10`

#![no_std]
#![no_main]

use core::fmt::Write as _;

use ch06_sensor_pipeline_logic::{Temperature, Threshold};
use ch17_lab_model::{Alarms, Limit, Minute, Quantity, Readings};
use ch24_board_models::{CARRIER, scan, sensor_bus};
use ch24_board_models_logic::amg8833::Amg8833;
use ch24_board_models_logic::tcs34725::Tcs34725;
use ch24_board_models_logic::wiring::{
    AHT20, AMG8833, BMP280, INA226, SHUNT_MILLIOHMS, TCS34725,
};
use edrv_bme280::BME280;
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Duration, Ticker, Timer};
use embedded_aht20::Aht20;
use esp_backtrace as _;
use esp_hal::Async;
use esp_hal::clock::CpuClock;
use esp_hal::i2c::master::I2c;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use heapless::String;
use ina226::INA226;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

type Bus = Mutex<CriticalSectionRawMutex, I2c<'static, Async>>;
type Device = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;

static BUS: StaticCell<Bus> = StaticCell::new();

/// Twelve samples, a second apart: twelve minutes of the lab's clock.
const SAMPLES: u32 = 12;
const PERIOD: Duration = Duration::from_secs(1);

/// The largest current the INA226's calibration allows for.
const MAX_AMPS: f64 = 0.8;

/// Too warm above 28 °C, cleared below 27 °C; a supply drawing more than
/// 500 mA, cleared below 450 mA. In hundredths, as Chapter 17 keeps values.
const TOO_WARM: Limit = Limit {
    above: 2800,
    margin: 100,
};
const TOO_MUCH_CURRENT: Limit = Limit {
    above: 50_000,
    margin: 5_000,
};

// ANCHOR: sensors
/// The sensors that answered when the program started. A missing one is
/// `None`: the program reads what is there instead of stopping.
struct Sensors {
    aht20: Option<Aht20<Device, Delay>>,
    bmp280: Option<BME280<Device>>,
    ina226: Option<INA226<Device>>,
    tcs34725: Option<Tcs34725<Device>>,
    amg8833: Option<Amg8833<Device>>,
}

/// Says whether the part at `address` answered, and keeps it if it did.
fn found<T, E>(name: &str, address: u8, started: Result<T, E>) -> Option<T> {
    let state = if started.is_ok() { "ready" } else { "missing" };
    println!("{name} at {address:#04x}: {state}");
    started.ok()
}

async fn start_sensors(bus: &'static Bus) -> Sensors {
    let device = || I2cDevice::new(bus);
    let aht20 = Aht20::new(device(), AHT20.address, Delay).await;
    let mut bmp280 = BME280::new(device(), BMP280.address);
    let bmp280 = bmp280.init().await.map(|()| bmp280);
    let mut ina226 = INA226::new(device(), INA226.address);
    let shunt_ohms = f64::from(SHUNT_MILLIOHMS) / 1000.0;
    let ina226 = ina226
        .callibrate(shunt_ohms, MAX_AMPS)
        .await
        .map(|()| ina226);
    let mut tcs34725 = Tcs34725::new(device());
    let tcs34725 = tcs34725.start(&mut Delay).await.map(|()| tcs34725);
    let mut amg8833 = Amg8833::new(device(), AMG8833.address);
    let amg8833 = amg8833.start().await.map(|()| amg8833);
    Sensors {
        aht20: found(AHT20.name, AHT20.address, aht20),
        bmp280: found(BMP280.name, BMP280.address, bmp280),
        ina226: found(INA226.name, INA226.address, ina226),
        tcs34725: found(TCS34725.name, TCS34725.address, tcs34725),
        amg8833: found(AMG8833.name, AMG8833.address, amg8833),
    }
}
// ANCHOR_END: sensors

impl Sensors {
    fn none(&self) -> bool {
        self.aht20.is_none()
            && self.bmp280.is_none()
            && self.ina226.is_none()
            && self.tcs34725.is_none()
            && self.amg8833.is_none()
    }
}

/// A value in hundredths, rounded: 21.456 becomes 2146.
fn centi(value: f64) -> i32 {
    // Rounded first, so the conversion only drops the zero fraction.
    libm::round(value * 100.0) as i32
}

// ANCHOR: sample
/// Reads every sensor that is there, prints the sample on one line, and
/// returns Chapter 17's readings (zero where a sensor is missing; its alarm
/// has no limit) and the hottest pixel the camera sees.
async fn sample(
    sensors: &mut Sensors,
    minute: Minute,
) -> (Readings, Option<Temperature>) {
    let mut readings = Readings::new(minute, [0; 4]);
    let mut hottest = None;
    let mut line: String<160> = String::new();
    let _ = write!(line, "{minute}");
    if let Some(aht20) = &mut sensors.aht20
        && let Ok(measured) = aht20.measure().await
    {
        readings[Quantity::Temperature] = centi(f64::from(measured.temperature.0));
        readings[Quantity::Humidity] =
            centi(f64::from(measured.relative_humidity.value()));
        for quantity in [Quantity::Temperature, Quantity::Humidity] {
            let _ = write!(line, " {}", quantity.show(readings[quantity]));
        }
    }
    if let Some(bmp280) = &mut sensors.bmp280
        && let Ok(measured) = bmp280.read_measurement(Delay).await
    {
        // Pascals are hundredths of a hectopascal.
        readings[Quantity::Pressure] =
            i32::try_from(measured.pressure_pa()).unwrap_or(0);
        let _ = write!(
            line,
            " {}",
            Quantity::Pressure.show(readings[Quantity::Pressure])
        );
    }
    if let Some(ina226) = &mut sensors.ina226
        && let Ok(Some(amps)) = ina226.current_amps().await
    {
        // Hundredths of a milliamp.
        readings[Quantity::Current] = centi(amps * 1000.0);
        let _ = write!(
            line,
            " {}",
            Quantity::Current.show(readings[Quantity::Current])
        );
    }
    if let Some(tcs34725) = &mut sensors.tcs34725
        && let Ok(light) = tcs34725.rgbc().await
    {
        let _ = write!(line, ", light {}", light.clear);
    }
    if let Some(amg8833) = &mut sensors.amg8833
        && let Ok(frame) = amg8833.frame().await
    {
        hottest = Some(frame.hottest());
        let _ = write!(line, ", surface {}", frame.hottest());
    }
    println!("{line}");
    (readings, hottest)
}
// ANCHOR_END: sample

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!(
        "ch24_lab_sensors: on the {} on {}",
        esp_hal::chip!(),
        CARRIER.name
    );

    // ANCHOR: main
    let mut i2c = match ch24_board_models::start(sensor_bus!(peripherals)) {
        Ok(i2c) => i2c,
        Err(error) => panic!("sensor bus: {error}"),
    };
    // The board's own parts come out of reset first.
    Timer::after_millis(20).await;
    for address in scan(&mut i2c).await {
        let name = CARRIER.name_of(address).unwrap_or("unknown");
        println!("bus: {address:#04x} {name}");
    }
    let bus: &'static Bus = BUS.init(Mutex::new(i2c));
    let mut sensors = start_sensors(bus).await;
    if sensors.none() {
        println!("no sensors: is the sensor board plugged in?");
        println!("ch24_lab_sensors: done");
        return;
    }
    // ANCHOR_END: main

    // ANCHOR: alarms
    let mut alarms: Alarms<8> = Alarms::new(
        [
            sensors.aht20.is_some().then_some(TOO_WARM),
            None,
            None,
            sensors.ina226.is_some().then_some(TOO_MUCH_CURRENT),
        ],
        true,
    );
    // Chapter 6's threshold: a surface above 60 °C, cleared below 50 °C.
    let mut hot_surface =
        Threshold::new(Temperature::from_centi(6000), Temperature::from_centi(5000))
            .expect("the limits are in order");
    let mut ticker = Ticker::every(PERIOD);
    let mut minute = Minute::default();
    for _ in 0..SAMPLES {
        ticker.next().await;
        let (readings, hottest) = sample(&mut sensors, minute).await;
        for event in alarms.check(&readings) {
            println!("{event}");
        }
        if let Some(transition) = hottest.and_then(|t| hot_surface.update(t)) {
            println!("hot surface {transition}");
        }
        minute = minute.next();
    }
    // ANCHOR_END: alarms
    println!("ch24_lab_sensors: done, {} alarms", alarms.log().len());
}
