//! Chapter 17's glue for the round instrument, and the QMI8658's driver.
//!
//! The dashboard uses Chapter 16's glue as it is. The instrument takes no touch, so
//! its glue is Chapter 16's without the touch task: LVGL's strips go to the CO5300,
//! and the board's I²C bus is free for the motion sensors.
//!
//! - On the S3, the Waveshare ESP32-S3-Touch-AMOLED-1.8: 368 × 448, a QMI8658.
//! - On the S31, the ESP-Mosaico: 480 × 480, round, a BMI270 and two BMM150s.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

pub mod motion;
pub mod qmi8658;

use ch14_large_panels::board::{AmoledParts, amoled};
use ch15_touch::screen::AmoledScreen;
use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;
use esp_hal::interrupt::Priority;
use esp_hal::peripherals::FROM_CPU_INTR2;
use esp_rtos::embassy::InterruptExecutor;
use oxivgl::display::{Buffers, COLOR_BUF_LINES, LvglBuffers};
use oxivgl::flush_pipeline::{
    DisplayOutput, SemaphoreFlushSync, UiError, flush_frame_buffer, set_flush_sync,
};
use oxivgl::view::Ui;
use static_cell::{ConstStaticCell, StaticCell};

// ANCHOR: parts
/// The panel's pins, and the I²C bus the motion sensors are on.
pub struct Parts {
    pub display: AmoledParts,
    pub bus: BusParts,
}

/// The board's I²C bus: the controller and its two pins.
pub struct BusParts {
    pub i2c: esp_hal::peripherals::I2C0<'static>,
    #[cfg(feature = "s3")]
    pub sda: esp_hal::peripherals::GPIO15<'static>,
    #[cfg(feature = "s3")]
    pub scl: esp_hal::peripherals::GPIO14<'static>,
    #[cfg(feature = "s31")]
    pub sda: esp_hal::peripherals::GPIO56<'static>,
    #[cfg(feature = "s31")]
    pub scl: esp_hal::peripherals::GPIO3<'static>,
}

/// Moves the panel's and the bus's peripherals out of esp-hal's `Peripherals`:
/// Chapter 15's board macro, whose touch pins this program leaves alone.
#[cfg(feature = "s3")]
#[macro_export]
macro_rules! instrument_parts {
    ($peripherals:ident) => {{
        let board = ch15_touch::amoled18_board!($peripherals);
        $crate::Parts {
            display: board.display,
            bus: $crate::BusParts {
                i2c: board.i2c,
                sda: board.sda,
                scl: board.scl,
            },
        }
    }};
}

#[cfg(feature = "s31")]
#[macro_export]
macro_rules! instrument_parts {
    ($peripherals:ident) => {{
        let board = ch15_touch::mosaico_board!($peripherals);
        $crate::Parts {
            display: board.display,
            bus: $crate::BusParts {
                i2c: board.i2c,
                sda: board.sda,
                scl: board.scl,
            },
        }
    }};
}
// ANCHOR_END: parts

// ANCHOR: size
/// The panel: the AMOLED 1.8's portrait rectangle, or the Mosaico's circle.
#[cfg(feature = "s3")]
pub const SIZE: (u16, u16) = (368, 448);
#[cfg(feature = "s31")]
pub const SIZE: (u16, u16) = (480, 480);
/// Whether the board has a magnetometer for a compass.
pub const COMPASS: bool = cfg!(feature = "s31");
/// The chip's name, for the face's last line.
#[cfg(feature = "s3")]
pub const CHIP: &str = "ESP32-S3";
#[cfg(feature = "s31")]
pub const CHIP: &str = "ESP32-S31";

/// One draw buffer: 40 rows of the panel, two bytes a pixel. (`as` widens here:
/// `usize::from` cannot be called in a `const`.)
const BUFFER_BYTES: usize = SIZE.0 as usize * COLOR_BUF_LINES * 2;
static BUFFERS: ConstStaticCell<LvglBuffers<BUFFER_BYTES>> =
    ConstStaticCell::new(LvglBuffers::new());
// ANCHOR_END: size

// ANCHOR: panel
/// The CO5300, as oxivgl's flush task sees it: strips go out as LVGL rendered
/// them, high byte first.
struct Panel(AmoledScreen);

impl DisplayOutput for Panel {
    async fn show_raw_data(
        &mut self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        data: &[u8],
    ) -> Result<(), UiError> {
        let area = Rectangle::new(
            Point::new(x.into(), y.into()),
            Size::new(w.into(), h.into()),
        );
        self.0.write(area, data).await.map_err(|_| UiError::Display)
    }
}

/// Starts the panel on the interrupt executor and sends it LVGL's strips.
#[embassy_executor::task]
async fn display(parts: AmoledParts) {
    let panel = amoled(parts).await.expect("the panel starts");
    flush_frame_buffer(Panel(AmoledScreen::new(panel))).await;
}
// ANCHOR_END: panel

// ANCHOR: start
static DEVICES: StaticCell<InterruptExecutor<2>> = StaticCell::new();

/// Starts the panel on an interrupt executor at priority 2, then LVGL on this
/// task. Call it once: its buffers are static.
pub fn start(display_parts: AmoledParts, interrupt: FROM_CPU_INTR2<'static>) -> Ui {
    let executor = DEVICES
        .init(InterruptExecutor::new(interrupt))
        .start(Priority::Priority2);
    set_flush_sync(SemaphoreFlushSync::leak_isr());
    executor.spawn(display(display_parts).expect("one display task"));
    let buffers = Buffers::partial(BUFFERS.take());
    Ui::init(i32::from(SIZE.0), i32::from(SIZE.1), buffers)
}
// ANCHOR_END: start
