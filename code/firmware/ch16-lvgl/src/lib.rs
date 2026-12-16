//! Chapter 16's glue between LVGL and Chapter 15's boards.
//!
//! LVGL runs in one task, the program's main task, on the thread executor. The
//! board's drivers run on an interrupt executor: oxivgl's flush task sends each
//! strip LVGL renders to the panel, and the touch sampler feeds LVGL's pointer.
//! `start` sets both up and returns LVGL, ready to run a view.
//!
//! - On the S3, the Waveshare ESP32-S3-Touch-LCD-4B: strips are copied into the
//!   framebuffer that Chapter 14's bounce scanout sends to the RGB panel.
//! - On the S31, the ESP-Mosaico: strips go to the CO5300 over quad SPI, as
//!   windows of its own frame memory.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::sync::atomic::{AtomicU32, Ordering};

#[cfg(feature = "s3")]
pub use ch15_touch::lcd4b as board;
#[cfg(feature = "s31")]
pub use ch15_touch::mosaico as board;
use embassy_futures::join::join;
use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;
use esp_hal::interrupt::Priority;
use esp_hal::peripherals::FROM_CPU_INTR2;
use esp_println::println;
use esp_rtos::embassy::InterruptExecutor;
use oxivgl::display::{Buffers, COLOR_BUF_LINES, LvglBuffers};
use oxivgl::flush_pipeline::{
    DisplayOutput, SemaphoreFlushSync, UiError, flush_frame_buffer, set_flush_sync,
};
use oxivgl::indev::{PointerIndev, PointerState};
use oxivgl::view::Ui;
use oxivgl::widgets::WidgetError;
use static_cell::{ConstStaticCell, StaticCell};

// ANCHOR: board_parts
/// Moves the board's display and touch peripherals out of esp-hal's `Peripherals`:
/// the Waveshare ESP32-S3-Touch-LCD-4B's on the S3, the ESP-Mosaico's on the S31.
#[cfg(feature = "s3")]
#[macro_export]
macro_rules! board_parts {
    ($peripherals:ident) => {
        ch15_touch::lcd4b_board!($peripherals)
    };
}

#[cfg(feature = "s31")]
#[macro_export]
macro_rules! board_parts {
    ($peripherals:ident) => {
        ch15_touch::mosaico_board!($peripherals)
    };
}
// ANCHOR_END: board_parts

// ANCHOR: buffers
/// Both boards' panels: 480 × 480.
pub const WIDTH: u16 = 480;
pub const HEIGHT: u16 = 480;

/// One draw buffer: 40 rows of the panel, two bytes a pixel, 37.5 KiB.
/// (`as` widens here: `usize::from` cannot be called in a `const`.)
const BUFFER_BYTES: usize = WIDTH as usize * COLOR_BUF_LINES * 2;

/// LVGL's two draw buffers, in internal RAM: LVGL renders into one while the other
/// goes to the panel.
static BUFFERS: ConstStaticCell<LvglBuffers<BUFFER_BYTES>> =
    ConstStaticCell::new(LvglBuffers::new());
// ANCHOR_END: buffers

// ANCHOR: panel
/// Strips sent to the panel, and their bytes, for the programs to report.
static STRIPS: AtomicU32 = AtomicU32::new(0);
static STRIP_BYTES: AtomicU32 = AtomicU32::new(0);

/// Each board's screen, from Chapter 15.
#[cfg(feature = "s3")]
type Screen = board::RgbScreen;
#[cfg(feature = "s31")]
type Screen = ch15_touch::screen::AmoledScreen;

/// The board's screen, as oxivgl's flush task sees it.
struct Panel(Screen);

impl DisplayOutput for Panel {
    /// Puts one strip that LVGL rendered on the panel. Its pixels are RGB565 with
    /// the high byte first, as oxivgl tells LVGL to render for a panel on a bus.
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
        STRIPS.fetch_add(1, Ordering::Relaxed);
        let bytes = u32::try_from(data.len()).unwrap_or(u32::MAX);
        STRIP_BYTES.fetch_add(bytes, Ordering::Relaxed);
        self.write_strip(area, data)
            .await
            .map_err(|_| UiError::Display)
    }
}
// ANCHOR_END: panel

// ANCHOR: write_strip
impl Panel {
    /// The RGB panel's framebuffer is low byte first, as LCD_CAM sends it: the
    /// copy swaps each pixel's two bytes.
    #[cfg(feature = "s3")]
    async fn write_strip(
        &mut self,
        area: Rectangle,
        data: &[u8],
    ) -> Result<(), ch15_touch::Error> {
        self.0
            .write(area, data, ch14_large_panels_logic::ByteOrder::Big)
    }

    /// The CO5300 takes the high byte first, as LVGL rendered it: the strip goes
    /// out as it is.
    #[cfg(feature = "s31")]
    async fn write_strip(
        &mut self,
        area: Rectangle,
        data: &[u8],
    ) -> Result<(), ch15_touch::Error> {
        self.0.write(area, data).await
    }
}
// ANCHOR_END: write_strip

/// How many strips went to the panel so far, and how many bytes they held.
pub fn strips() -> (u32, u32) {
    (
        STRIPS.load(Ordering::Relaxed),
        STRIP_BYTES.load(Ordering::Relaxed),
    )
}

// ANCHOR: devices
/// LVGL's pointer: the touch task writes it, LVGL's input driver reads it.
static POINTER: PointerState = PointerState::new();

/// Starts the board on the interrupt executor, where its drivers then run:
/// esp-hal's async drivers stay on the executor that made them. Then sends LVGL's
/// strips to the panel and feeds its pointer, both at once, forever.
#[embassy_executor::task]
async fn devices(parts: board::Parts) {
    let board = board::start(parts).await.expect("the board starts");
    println!("touch: {}", board.about);
    join(
        flush_frame_buffer(Panel(board.screen)),
        feed_pointer(board.touch),
    )
    .await;
}

/// Reports each touch's first finger to LVGL, and its lifting.
async fn feed_pointer(mut touch: board::Touch) {
    loop {
        match touch.next().await {
            Ok(report) => match report.points.first() {
                Some(&(_, point)) => {
                    let x = u16::try_from(point.x).unwrap_or(0);
                    let y = u16::try_from(point.y).unwrap_or(0);
                    POINTER.touch(x, y);
                }
                None => POINTER.release(),
            },
            Err(error) => println!("touch: {error}"),
        }
    }
}
// ANCHOR_END: devices

// ANCHOR: start
/// The interrupt executor the board's drivers run on.
static DEVICES: StaticCell<InterruptExecutor<2>> = StaticCell::new();

/// LVGL, ready to run a view, and its pointer device: LVGL forgets the pointer
/// when it is dropped.
pub struct Lvgl {
    pub ui: Ui,
    pub pointer: PointerIndev,
}

/// Starts the board's drivers on an interrupt executor at priority 2, then
/// LVGL on this task, which from now on is the only one that may call it.
/// Call it once: its buffers are static.
pub fn start(
    parts: board::Parts,
    interrupt: FROM_CPU_INTR2<'static>,
) -> Result<Lvgl, WidgetError> {
    let executor = DEVICES
        .init(InterruptExecutor::new(interrupt))
        .start(Priority::Priority2);
    // The flush task signals from interrupt context, so the semaphore must know.
    set_flush_sync(SemaphoreFlushSync::leak_isr());
    executor.spawn(devices(parts).expect("one devices task"));

    let buffers = Buffers::partial(BUFFERS.take());
    let ui = Ui::init(i32::from(WIDTH), i32::from(HEIGHT), buffers);
    let pointer = PointerIndev::new(&POINTER)?;
    Ok(Lvgl { ui, pointer })
}
// ANCHOR_END: start
