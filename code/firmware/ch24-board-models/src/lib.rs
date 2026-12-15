//! Chapter 24's firmware: the Lab Monitor's sensor board on each chip's carrier
//! (`waveshare-lcd4b` for the S3, `mosaico` for the S31), taken from the wiring
//! that `code/host/lab-board` reads too.
//!
//! The sensor bus is the only thing that differs between the chips here, and it
//! is in this file: the pins as esp-hal's types, which the wiring's numbers are
//! checked against when the bus starts. The heater rig, on the S3's socket
//! board, and the thermocouple, on a bare module, take the same pins on
//! either chip.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::fmt;

use ch24_board_models_logic::max31855::Max31855;
use ch24_board_models_logic::wiring::{
    HEATER_RIG, HeaterRig, MAX31855, PinMismatch, TERMINAL_BAUD,
};
use embassy_time::Delay;
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_hal::dma::DmaBufError;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pin, Pull};
use esp_hal::i2c::master::I2c;
use esp_hal::peripherals::{
    GPIO5, GPIO6, GPIO10, GPIO12, GPIO13, GPIO17, GPIO18, GPIO21, I2C0, SPI2, UART1,
};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Spi, SpiDma};
use esp_hal::time::Rate;
use esp_hal::uart::Uart;
use esp_hal::{Async, i2c, spi, uart};
use heapless::Vec;

// ANCHOR: carrier
/// The board the sensors plug into, and its connector's pins as esp-hal names
/// them.
#[cfg(feature = "s3")]
mod pins {
    pub use ch24_board_models_logic::wiring::LCD4B as CARRIER;
    pub use esp_hal::peripherals::{GPIO47 as Sda, GPIO48 as Scl};
}
#[cfg(feature = "s31")]
mod pins {
    pub use ch24_board_models_logic::wiring::MOSAICO as CARRIER;
    pub use esp_hal::peripherals::{GPIO3 as Scl, GPIO56 as Sda};
}
pub use pins::CARRIER;

/// The sensor connector: an I²C controller and two pins.
pub struct SensorBus {
    pub i2c: I2C0<'static>,
    pub sda: pins::Sda<'static>,
    pub scl: pins::Scl<'static>,
}

/// Moves the sensor connector's controller and pins out of esp-hal's
/// `Peripherals`.
#[cfg(feature = "s3")]
#[macro_export]
macro_rules! sensor_bus {
    ($peripherals:ident) => {
        $crate::SensorBus {
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO47,
            scl: $peripherals.GPIO48,
        }
    };
}
#[cfg(feature = "s31")]
#[macro_export]
macro_rules! sensor_bus {
    ($peripherals:ident) => {
        $crate::SensorBus {
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO56,
            scl: $peripherals.GPIO3,
        }
    };
}
// ANCHOR_END: carrier

/// Why a bus did not start: the sensors' I²C, the thermocouple's SPI, or the
/// heater rig's serial line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StartError {
    Pins(PinMismatch),
    I2c(i2c::master::ConfigError),
    Spi(spi::master::ConfigError),
    Dma(DmaBufError),
    Uart(uart::ConfigError),
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pins(mismatch) => mismatch.fmt(f),
            Self::I2c(error) => write!(f, "I²C configuration: {error}"),
            Self::Spi(error) => write!(f, "SPI configuration: {error}"),
            Self::Dma(error) => write!(f, "DMA buffer: {error:?}"),
            Self::Uart(error) => write!(f, "UART configuration: {error}"),
        }
    }
}

impl core::error::Error for StartError {}

impl From<PinMismatch> for StartError {
    fn from(mismatch: PinMismatch) -> Self {
        Self::Pins(mismatch)
    }
}

impl From<i2c::master::ConfigError> for StartError {
    fn from(error: i2c::master::ConfigError) -> Self {
        Self::I2c(error)
    }
}

impl From<spi::master::ConfigError> for StartError {
    fn from(error: spi::master::ConfigError) -> Self {
        Self::Spi(error)
    }
}

impl From<DmaBufError> for StartError {
    fn from(error: DmaBufError) -> Self {
        Self::Dma(error)
    }
}

impl From<uart::ConfigError> for StartError {
    fn from(error: uart::ConfigError) -> Self {
        Self::Uart(error)
    }
}

// ANCHOR: start
/// Starts the sensor bus at 400 kHz, once the pins have been checked against
/// the wiring.
pub fn start(bus: SensorBus) -> Result<I2c<'static, Async>, StartError> {
    CARRIER.check_pins(bus.sda.number(), bus.scl.number())?;
    let config = i2c::master::Config::default().with_frequency(Rate::from_khz(400));
    Ok(I2c::new(bus.i2c, config)?
        .with_sda(bus.sda)
        .with_scl(bus.scl)
        .into_async())
}
// ANCHOR_END: start

// ANCHOR: scan
/// The addresses that acknowledge a one-byte read, lowest first: what is on
/// the bus, whoever modeled it.
pub async fn scan(i2c: &mut I2c<'_, Async>) -> Vec<u8, 16> {
    let mut found = Vec::new();
    for address in 0x08..=0x77 {
        let mut byte = [0];
        if i2c.read_async(address, &mut byte).await.is_ok() {
            // More than sixteen parts would not fit a board this size.
            let _ = found.push(address);
        }
    }
    found
}
// ANCHOR_END: scan

// ANCHOR: rig
/// The heater rig's pins and its serial line's UART (the same on both chips).
pub struct RigParts {
    pub probe: GPIO18<'static>,
    pub heater: GPIO5<'static>,
    pub cutout: GPIO6<'static>,
    pub uart: UART1<'static>,
    pub terminal_tx: GPIO17<'static>,
    pub terminal_rx: GPIO21<'static>,
}

/// Moves the heater rig's pins and UART out of esp-hal's `Peripherals`.
#[macro_export]
macro_rules! heater_rig {
    ($peripherals:ident) => {
        $crate::RigParts {
            probe: $peripherals.GPIO18,
            heater: $peripherals.GPIO5,
            cutout: $peripherals.GPIO6,
            uart: $peripherals.UART1,
            terminal_tx: $peripherals.GPIO17,
            terminal_rx: $peripherals.GPIO21,
        }
    };
}

/// The heater rig, started: the probe's line, the heater (off), the cutout's
/// line with the chip's pull-up, and the serial line to the bench computer.
pub struct Rig {
    pub probe: Input<'static>,
    pub heater: Output<'static>,
    pub cutout: Input<'static>,
    pub terminal: Uart<'static, Async>,
}

/// Starts the heater rig, once its pins have been checked against the wiring.
pub fn start_rig(parts: RigParts) -> Result<Rig, StartError> {
    HEATER_RIG.check_pins(&HeaterRig {
        probe: parts.probe.number(),
        heater: parts.heater.number(),
        cutout: parts.cutout.number(),
        terminal_tx: parts.terminal_tx.number(),
        terminal_rx: parts.terminal_rx.number(),
    })?;
    // 115,200 baud, eight data bits, no parity, one stop bit.
    let config = uart::Config::default().with_baudrate(TERMINAL_BAUD);
    let terminal = Uart::new(parts.uart, config)?
        .with_tx(parts.terminal_tx)
        .with_rx(parts.terminal_rx)
        .into_async();
    Ok(Rig {
        probe: Input::new(parts.probe, InputConfig::default()),
        heater: Output::new(parts.heater, Level::Low, OutputConfig::default()),
        cutout: Input::new(parts.cutout, InputConfig::default().with_pull(Pull::Up)),
        terminal,
    })
}
// ANCHOR_END: rig

// ANCHOR: thermocouple_parts
/// The DMA channel SPI2 takes: one of the S3's GDMA channels, or of the S31's
/// AXI-GDMA, the one its SPI controllers use.
#[cfg(feature = "s3")]
pub type SpiDmaChannel = esp_hal::peripherals::DMA_CH0<'static>;
#[cfg(feature = "s31")]
pub type SpiDmaChannel = esp_hal::peripherals::DMA_AXI_CH0<'static>;

/// The thermocouple board's parts: SPI2, a DMA channel, and the converter's
/// three pins (the same on both chips).
pub struct ThermocoupleParts {
    pub spi: SPI2<'static>,
    pub dma: SpiDmaChannel,
    pub sclk: GPIO12<'static>,
    pub miso: GPIO13<'static>,
    pub cs: GPIO10<'static>,
}

/// Moves the thermocouple's controller, DMA channel and pins out of esp-hal's
/// `Peripherals`.
#[cfg(feature = "s3")]
#[macro_export]
macro_rules! thermocouple {
    ($peripherals:ident) => {
        $crate::ThermocoupleParts {
            spi: $peripherals.SPI2,
            dma: $peripherals.DMA_CH0,
            sclk: $peripherals.GPIO12,
            miso: $peripherals.GPIO13,
            cs: $peripherals.GPIO10,
        }
    };
}
#[cfg(feature = "s31")]
#[macro_export]
macro_rules! thermocouple {
    ($peripherals:ident) => {
        $crate::ThermocoupleParts {
            spi: $peripherals.SPI2,
            dma: $peripherals.DMA_AXI_CH0,
            sclk: $peripherals.GPIO12,
            miso: $peripherals.GPIO13,
            cs: $peripherals.GPIO10,
        }
    };
}
// ANCHOR_END: thermocouple_parts

// ANCHOR: thermocouple
/// The converter on its own chip select, over SPI2 with DMA.
pub type Thermocouple =
    Max31855<ExclusiveDevice<SpiDma<'static, Async>, Output<'static>, Delay>>;

/// Starts SPI2 with DMA for the MAX31855, once the pins have been checked
/// against the wiring. The part clocks out at up to 5 MHz and is read in
/// mode 0; it has no MOSI.
pub fn start_thermocouple(
    parts: ThermocoupleParts,
) -> Result<Thermocouple, StartError> {
    MAX31855.check_pins(parts.sclk.number(), parts.miso.number(), parts.cs.number())?;
    let config = spi::master::Config::default()
        .with_frequency(Rate::from_mhz(4))
        .with_mode(Mode::_0);
    // MISO with its pull-up, so that a missing converter reads as all ones. A
    // frozen signal keeps it: `with_miso` would set the pin up without a pull.
    let miso = Input::new(parts.miso, InputConfig::default().with_pull(Pull::Up));
    let bus = Spi::new(parts.spi, config)?
        .with_sck(parts.sclk)
        .with_miso(miso.peripheral_input())
        .with_dma(parts.dma)
        // A frame is four bytes; the buffers hold the DMA's copies.
        .with_buffers(esp_hal::dma_rx_buffer!(32)?, esp_hal::dma_tx_buffer!(32)?)
        .into_async();
    let cs = Output::new(parts.cs, Level::High, OutputConfig::default());
    // Setting a GPIO cannot fail: the device's error is `Infallible`.
    let Ok(device) = ExclusiveDevice::new(bus, cs, Delay);
    Ok(Max31855::new(device))
}
// ANCHOR_END: thermocouple
