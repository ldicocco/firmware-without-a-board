//! The ESP-Mosaico: Chapter 14's round CO5300, and a CST9220 on I2C0 (SDA 56,
//! SCL 3) whose interrupt line, GPIO 6, is low while a finger is down and for a
//! millisecond after it lifts.

use ch14_large_panels::board::{AmoledParts, amoled};
use ch15_touch_logic::{Cst92xx, Round, TouchController, Transform};
use esp_hal::Async;
use esp_hal::gpio::{Input, InputConfig, Pull};
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::peripherals::{GPIO3, GPIO6, GPIO56, I2C0};
use esp_hal::time::Rate;

use crate::sampler::{Sampler, Wake};
use crate::screen::AmoledScreen;
use crate::{About, Error};

/// The pins and peripherals the board's display and touch take.
pub struct Parts {
    pub display: AmoledParts,
    pub i2c: I2C0<'static>,
    pub sda: GPIO56<'static>,
    pub scl: GPIO3<'static>,
    pub interrupt: GPIO6<'static>,
}

/// Moves the board's display and touch peripherals out of esp-hal's `Peripherals`.
#[macro_export]
macro_rules! mosaico_board {
    ($peripherals:ident) => {
        $crate::mosaico::Parts {
            display: ch14_large_panels::board::AmoledParts {
                spi: $peripherals.SPI2,
                dma: $peripherals.DMA_AXI_CH0,
                sclk: $peripherals.GPIO42,
                cs: $peripherals.GPIO50,
                sio0: $peripherals.GPIO36,
                sio1: $peripherals.GPIO51,
                sio2: $peripherals.GPIO35,
                sio3: $peripherals.GPIO9,
                te: $peripherals.GPIO43,
                reset: $peripherals.GPIO44,
                power: $peripherals.GPIO60,
            },
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO56,
            scl: $peripherals.GPIO3,
            interrupt: $peripherals.GPIO6,
        }
    };
}

/// The CST9220 on esp-hal's async I²C driver.
pub type Touch = Sampler<Cst92xx<I2c<'static, Async>>>;

/// The board, started.
pub struct Board {
    pub screen: AmoledScreen,
    pub touch: Touch,
    pub about: About,
}

// ANCHOR: start
/// Powers and starts the panel, then the CST9220. The glass is round: points
/// outside the circle are dropped.
pub async fn start(parts: Parts) -> Result<Board, Error> {
    let screen = AmoledScreen::new(amoled(parts.display).await?);
    let size = screen.size();
    let i2c = I2c::new(
        parts.i2c,
        Config::default().with_frequency(Rate::from_khz(400)),
    )
    .map_err(|_| Error::Config)?
    .with_sda(parts.sda)
    .with_scl(parts.scl)
    .into_async();
    let cst9220 = Cst92xx::new(i2c).await?;
    let about = About {
        chip: cst9220.chip().name(),
        firmware: cst9220.firmware(),
        resolution: cst9220.resolution(),
        wake: "interrupt on GPIO 6",
    };
    let line = Input::new(parts.interrupt, InputConfig::default().with_pull(Pull::Up));
    let transform = Transform::new(cst9220.resolution(), size);
    let touch = Sampler::new(cst9220, Wake::Interrupt(line), transform)
        .on_round_glass(Round::inscribed(size));
    Ok(Board {
        screen,
        touch,
        about,
    })
}
// ANCHOR_END: start
