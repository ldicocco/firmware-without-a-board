//! The Lab Monitor's board support for Espressif's ESP-Mosaico (Chapter 25):
//! what the S31's firmware has that the S3's does not.
//!
//! - The round 480 × 480 CO5300 over quad SPI (Chapter 14), which takes
//!   LVGL's strips as windows of its own frame memory (Chapter 16).
//! - The CST9220 and the sensor board on one I²C bus, I2C0 on GPIO 56 and 3,
//!   shared through a mutex inside the board's one task; the touch wakes on
//!   its interrupt line, GPIO 6, and drops points outside the round glass.
//!
//! The product adds nothing else on this board: no tone (the book has not
//! yet tried esp-hal's S31 I²S driver against esp32sim's model), no LED ring
//! and no tilt sensor, so the task leaves the links for them alone (Chapter
//! 25's review).
//!
//! `start` runs all of it on an interrupt executor of the core that calls it,
//! and returns LVGL, ready for the Lab Monitor's view. `bsp-lcd4b` has the
//! same items for the Waveshare board; the firmware picks one with its
//! feature.

#![no_std]

#[cfg(not(feature = "s31"))]
compile_error!("bsp-mosaico is the ESP32-S31's board: enable its feature `s31`");

use ch14_large_panels::board::{AmoledParts, amoled};
use ch15_touch::sampler::{Sampler, Wake};
use ch15_touch::screen::AmoledScreen;
use ch15_touch_logic::{Cst92xx, Round, TouchController, Transform};
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_futures::join::join3;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Duration, Ticker};
use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;
use esp_hal::Async;
use esp_hal::gpio::{Input, InputConfig, Pull};
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::interrupt::Priority;
use esp_hal::peripherals::{FROM_CPU_INTR2, GPIO3, GPIO6, GPIO56, I2C0};
use esp_hal::time::Rate;
use esp_println::println;
use esp_rtos::embassy::InterruptExecutor;
use lab_core::wiring::MOSAICO;
use lab_core::{BoardInfo, Extras, Shape, thermal};
use lab_drivers::SensorBoard;
use lab_ui::BoardLinks;
use oxivgl::display::{Buffers, COLOR_BUF_LINES, LvglBuffers};
use oxivgl::flush_pipeline::{
    DisplayOutput, SemaphoreFlushSync, UiError, flush_frame_buffer, set_flush_sync,
};
use oxivgl::indev::{PointerIndev, PointerState};
use oxivgl::view::Ui;
use oxivgl::widgets::WidgetError;
use static_cell::{ConstStaticCell, StaticCell};

#[doc(hidden)]
pub use ch14_large_panels;

// ANCHOR: board
/// What this board has, for the parts of the firmware that do not care which
/// board it is. No Bluetooth LE: esp-radio has it for the S31, but esp32sim
/// does not model it (Chapter 20).
pub const BOARD: BoardInfo = BoardInfo {
    name: "mosaico",
    chip: "esp32s31",
    shape: Shape::Round,
    ble: false,
    carrier: MOSAICO,
    extras: Extras::NONE,
};

/// The panel, in pixels.
pub const SIZE: (i32, i32) = (480, 480);
// ANCHOR_END: board

// ANCHOR: heap
/// The heap in internal RAM, in bytes: the 64 KiB the second-stage
/// bootloader used, and 16 KiB of the main RAM, of which the S31 has more
/// than the S3.
pub const RECLAIMED_HEAP: usize = 64 * 1024;
pub const DRAM_HEAP: usize = 16 * 1024;
// ANCHOR_END: heap

// ANCHOR: parts
/// The peripherals and pins the board's task takes: the panel's, and the
/// touch controller's bus and interrupt line (Chapter 15's).
pub struct Parts {
    pub display: AmoledParts,
    pub i2c: I2C0<'static>,
    pub sda: GPIO56<'static>,
    pub scl: GPIO3<'static>,
    pub interrupt: GPIO6<'static>,
}

/// Moves the board's peripherals out of esp-hal's `Peripherals`.
#[macro_export]
macro_rules! board_parts {
    ($peripherals:ident) => {
        $crate::Parts {
            display: $crate::ch14_large_panels::board::AmoledParts {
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
// ANCHOR_END: parts

/// LVGL, ready to run a view, and its pointer device, which LVGL forgets
/// when it is dropped.
pub struct Lvgl {
    pub ui: Ui,
    pub pointer: PointerIndev,
}

/// One sample a second, a minute of the lab's clock.
const SAMPLE_PERIOD: Duration = Duration::from_secs(1);

type Bus = Mutex<CriticalSectionRawMutex, I2c<'static, Async>>;
type Device = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;

static BUS: StaticCell<Bus> = StaticCell::new();

/// LVGL's two draw buffers, 40 rows each, in internal RAM.
const BUFFER_BYTES: usize = 480 * COLOR_BUF_LINES * 2;
static BUFFERS: ConstStaticCell<LvglBuffers<BUFFER_BYTES>> =
    ConstStaticCell::new(LvglBuffers::new());
static POINTER: PointerState = PointerState::new();
static DEVICES: StaticCell<InterruptExecutor<2>> = StaticCell::new();

// ANCHOR: start
/// Starts the board's task on an interrupt executor at priority 2, on the
/// core that calls this, then LVGL on the calling task, which from then on
/// is the only one that may call it. Call it once: its buffers are static.
pub fn start(
    parts: Parts,
    interrupt: FROM_CPU_INTR2<'static>,
    links: BoardLinks,
) -> Result<Lvgl, WidgetError> {
    let executor = DEVICES
        .init(InterruptExecutor::new(interrupt))
        .start(Priority::Priority2);
    set_flush_sync(SemaphoreFlushSync::leak_isr());
    executor.spawn(board(parts, links).expect("one board task"));
    let ui = Ui::init(SIZE.0, SIZE.1, Buffers::partial(BUFFERS.take()));
    let pointer = PointerIndev::new(&POINTER)?;
    Ok(Lvgl { ui, pointer })
}
// ANCHOR_END: start

// ANCHOR: board_task
/// The board: the panel, then the bus with the touch and the sensors on it;
/// then LVGL's strips, the touch and the sensors, all at once, forever.
#[embassy_executor::task]
async fn board(parts: Parts, links: BoardLinks) {
    let screen = match amoled(parts.display).await {
        Ok(amoled) => AmoledScreen::new(amoled),
        Err(error) => {
            println!("board: panel: {error}");
            return;
        }
    };
    let size = screen.size();
    let config = Config::default().with_frequency(Rate::from_khz(400));
    let i2c = match I2c::new(parts.i2c, config) {
        Ok(i2c) => i2c.with_sda(parts.sda).with_scl(parts.scl).into_async(),
        Err(error) => {
            println!("board: I2C0: {error:?}");
            return;
        }
    };
    let bus: &'static Bus = BUS.init(Mutex::new(i2c));

    let touch = match Cst92xx::new(I2cDevice::new(bus)).await {
        Ok(cst9220) => {
            println!(
                "board: touch {}, firmware {:#x}",
                cst9220.chip(),
                cst9220.firmware()
            );
            let line =
                Input::new(parts.interrupt, InputConfig::default().with_pull(Pull::Up));
            let transform = Transform::new(cst9220.resolution(), size);
            let sampler = Sampler::new(cst9220, Wake::Interrupt(line), transform);
            Some(sampler.on_round_glass(Round::inscribed(size)))
        }
        Err(error) => {
            println!("board: touch: {error}");
            None
        }
    };
    join3(
        flush_frame_buffer(Panel(screen)),
        feed_pointer(touch),
        sense(bus, &links),
    )
    .await;
}
// ANCHOR_END: board_task

/// The panel as oxivgl's flush task sees it: the CO5300 takes each strip
/// high byte first, as LVGL rendered it.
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

/// Reports each touch's first finger to LVGL, and its lifting.
async fn feed_pointer(touch: Option<Sampler<Cst92xx<Device>>>) {
    let Some(mut touch) = touch else {
        return;
    };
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

/// Starts the sensor board on the shared bus and samples it once a second:
/// each sample to the lab task, each thermal frame to the view.
async fn sense(bus: &'static Bus, links: &BoardLinks) {
    if !links.sense {
        println!("sensors: off in safe mode");
        return;
    }
    let (mut sensors, found) = SensorBoard::start(|| I2cDevice::new(bus), Delay).await;
    for found in &found {
        println!("{found}");
    }
    links.present.signal(sensors.present());
    if sensors.is_empty() {
        println!("no sensors: is the sensor board plugged in?");
        return;
    }
    let mut ticker = Ticker::every(SAMPLE_PERIOD);
    loop {
        ticker.next().await;
        let (sample, frame) = sensors.sample().await;
        if let Some(frame) = frame {
            links.thermal.signal(thermal(&frame));
        }
        // A full channel drops the newest: the lab task is behind.
        let _ = links.samples.try_send(sample);
    }
}
