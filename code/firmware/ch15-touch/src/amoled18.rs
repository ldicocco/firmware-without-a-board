//! The Waveshare ESP32-S3-Touch-AMOLED-1.8 V2: Chapter 14's CO5300, and a CST820
//! on I2C0 (SCL 14, SDA 15) whose interrupt line, GPIO 21, is low while a finger is
//! down.

use ch14_large_panels::board::{AmoledParts, amoled};
use ch15_touch_logic::{Cst820, TouchController, Transform};
use esp_hal::Async;
use esp_hal::gpio::{Input, InputConfig, Pull};
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::peripherals::{GPIO14, GPIO15, GPIO21, I2C0};
use esp_hal::time::Rate;

use crate::sampler::{Sampler, Wake};
use crate::screen::AmoledScreen;
use crate::{About, Error};

/// The pins and peripherals the board's display and touch take.
pub struct Parts {
    pub display: AmoledParts,
    pub i2c: I2C0<'static>,
    pub sda: GPIO15<'static>,
    pub scl: GPIO14<'static>,
    pub interrupt: GPIO21<'static>,
}

/// Moves the board's display and touch peripherals out of esp-hal's `Peripherals`.
#[macro_export]
macro_rules! amoled18_board {
    ($peripherals:ident) => {
        $crate::amoled18::Parts {
            display: ch14_large_panels::board::AmoledParts {
                spi: $peripherals.SPI2,
                dma: $peripherals.DMA_CH0,
                sclk: $peripherals.GPIO11,
                cs: $peripherals.GPIO12,
                sio0: $peripherals.GPIO4,
                sio1: $peripherals.GPIO5,
                sio2: $peripherals.GPIO6,
                sio3: $peripherals.GPIO7,
                te: $peripherals.GPIO13,
            },
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO15,
            scl: $peripherals.GPIO14,
            interrupt: $peripherals.GPIO21,
        }
    };
}

/// The CST820 on esp-hal's async I²C driver.
pub type Touch = Sampler<Cst820<I2c<'static, Async>>>;

/// The board, started.
pub struct Board {
    pub screen: AmoledScreen,
    pub touch: Touch,
    pub about: About,
}

// ANCHOR: start
/// Starts the panel, then the CST820, which reports in the panel's pixels.
pub async fn start(parts: Parts) -> Result<Board, Error> {
    let screen = AmoledScreen::new(amoled(parts.display).await?);
    let size = screen.size();
    let resolution = (
        u16::try_from(size.width).map_err(|_| Error::Config)?,
        u16::try_from(size.height).map_err(|_| Error::Config)?,
    );
    let i2c = I2c::new(
        parts.i2c,
        Config::default().with_frequency(Rate::from_khz(400)),
    )
    .map_err(|_| Error::Config)?
    .with_sda(parts.sda)
    .with_scl(parts.scl)
    .into_async();
    let cst820 = Cst820::new(i2c, resolution).await?;
    let about = About {
        chip: "CST820",
        firmware: u32::from(cst820.firmware()),
        resolution: cst820.resolution(),
        wake: "interrupt on GPIO 21",
    };
    // The controller only pulls the line low: the pin's pull-up holds it high.
    let line = Input::new(parts.interrupt, InputConfig::default().with_pull(Pull::Up));
    let transform = Transform::new(cst820.resolution(), size);
    let touch = Sampler::new(cst820, Wake::Interrupt(line), transform);
    Ok(Board {
        screen,
        touch,
        about,
    })
}
// ANCHOR_END: start
