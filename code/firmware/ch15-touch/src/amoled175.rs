//! The Waveshare ESP32-S3-Touch-AMOLED-1.75's touch: a CST9217 on I2C0 (SCL 14,
//! SDA 15), with its reset on GPIO 40 and its interrupt line on GPIO 11, low while
//! a finger is down. Of esp32sim's preset boards, it is the only one whose
//! controller takes a second finger from a script. Its sensor sits half a turn from
//! the 466 × 466 panel, so the transform turns its points back.

use ch15_touch_logic::{Cst92xx, Rotation, Round, TouchController, Transform};
use embassy_time::Timer;
use embedded_graphics::prelude::Size;
use esp_hal::Async;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::peripherals::{GPIO11, GPIO14, GPIO15, GPIO40, I2C0};
use esp_hal::time::Rate;

use crate::sampler::{Sampler, Wake};
use crate::{About, Error};

/// The round panel the glass covers.
pub const PANEL: Size = Size::new(466, 466);

/// The pins and the controller the board's touch takes.
pub struct Parts {
    pub i2c: I2C0<'static>,
    pub sda: GPIO15<'static>,
    pub scl: GPIO14<'static>,
    pub interrupt: GPIO11<'static>,
    pub reset: GPIO40<'static>,
}

/// Moves the board's touch peripherals out of esp-hal's `Peripherals`.
#[macro_export]
macro_rules! amoled175_touch {
    ($peripherals:ident) => {
        $crate::amoled175::Parts {
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO15,
            scl: $peripherals.GPIO14,
            interrupt: $peripherals.GPIO11,
            reset: $peripherals.GPIO40,
        }
    };
}

/// The CST9217 on esp-hal's async I²C driver.
pub type Touch = Sampler<Cst92xx<I2c<'static, Async>>>;

/// The board's touch, started.
pub struct Board {
    pub touch: Touch,
    pub about: About,
    /// Held high for as long as the board lives: low would reset the controller.
    _reset: Output<'static>,
}

// ANCHOR: start
/// Releases the CST9217 from reset, starts it, and points its reports at the
/// panel: half a turn, and only inside the round glass.
pub async fn start(parts: Parts) -> Result<Board, Error> {
    // Reset is active low; the controller needs a moment after it is released.
    let mut reset = Output::new(parts.reset, Level::Low, OutputConfig::default());
    Timer::after_millis(10).await;
    reset.set_high();
    Timer::after_millis(50).await;
    let i2c = I2c::new(
        parts.i2c,
        Config::default().with_frequency(Rate::from_khz(400)),
    )
    .map_err(|_| Error::Config)?
    .with_sda(parts.sda)
    .with_scl(parts.scl)
    .into_async();
    let cst9217 = Cst92xx::new(i2c).await?;
    let about = About {
        chip: cst9217.chip().name(),
        firmware: cst9217.firmware(),
        resolution: cst9217.resolution(),
        wake: "interrupt on GPIO 11",
    };
    let line = Input::new(parts.interrupt, InputConfig::default().with_pull(Pull::Up));
    let transform = Transform::rotated(cst9217.resolution(), PANEL, Rotation::Deg180);
    let touch = Sampler::new(cst9217, Wake::Interrupt(line), transform)
        .on_round_glass(Round::inscribed(PANEL));
    Ok(Board {
        touch,
        about,
        _reset: reset,
    })
}
// ANCHOR_END: start
