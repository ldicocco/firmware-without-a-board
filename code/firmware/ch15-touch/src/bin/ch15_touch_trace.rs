// harness: emulate exit-on="ch15_touch_trace: done" max-seconds=20 screen=ch15-touch-trace args-s3="--board waveshare-amoled18-v2 --flash-mb 16 --psram-mb 8 --script code/firmware/ch15-touch/scripts/trace-s3.txt" args-s31="--board mosaico --script code/firmware/ch15-touch/scripts/trace-s31.txt"
//! Chapter 15: an annotation pad. Every finger's path is drawn on the panel as it
//! moves, each stroke in a color of its own, and each finished stroke is printed.
//! The touch controller's interrupt line wakes the program when a finger lands;
//! while it is down, the program samples every 15 ms. The picture lives in a
//! canvas in PSRAM: each new piece of ink is drawn there, and only the area it
//! changed goes to the panel. After five seconds without a touch the program
//! prints what it saw and stops.
//!
//! On the S3, Waveshare's 1.8-inch AMOLED board and its CST820; on the S31, the
//! ESP-Mosaico and its CST9220. From the repository's root:
//! `tools/fw.py s3 run -p ch15-touch --bin ch15_touch_trace -- --board
//! waveshare-amoled18-v2 --flash-mb 16 --psram-mb 8 --script
//! code/firmware/ch15-touch/scripts/trace-s3.txt --tft-png trace.png`
//! or, to draw with the mouse in a browser, `--web 8080` instead of the script.

#![no_std]
#![no_main]

use allocator_api2::vec::Vec;
use ch11_spi_dma_display_logic::palette;
use ch14_large_panels::board::psram_config;
use ch14_large_panels_logic::{ByteOrder, Framebuffer};
use ch15_touch_logic::{Ink, Region, Tracer};
use embassy_executor::Spawner;
use embassy_time::{Duration, with_timeout};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use esp_alloc::ExternalMemory;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::psram::Psram;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

// ANCHOR: board
#[cfg(feature = "s3")]
use ch15_touch::{amoled18 as board, amoled18_board as board_parts};
#[cfg(feature = "s31")]
use ch15_touch::{mosaico as board, mosaico_board as board_parts};
// ANCHOR_END: board

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the pad waits for another stroke before it stops.
const IDLE_END: Duration = Duration::from_secs(5);
/// The ink's width in pixels.
const INK_WIDTH: u32 = 6;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch15_touch_trace: on the {}", esp_hal::chip!());

    let board::Board {
        mut screen,
        mut touch,
        about,
    } = board::start(board_parts!(peripherals))
        .await
        .expect("the board starts");
    println!("touch: {about}");
    let size = screen.size();
    let blank = Rectangle::new(Point::zero(), size)
        .into_styled(PrimitiveStyle::with_fill(palette::BACKGROUND));
    screen.show(&blank).await.expect("the panel is cleared");

    // ANCHOR: canvas
    // The canvas: the whole picture, in the panel's byte order, in PSRAM. The
    // panel cannot be read back, so the program keeps its own copy of what it shows.
    let psram = Psram::new(peripherals.PSRAM, psram_config());
    esp_alloc::psram_allocator!(&psram);
    let bytes = Framebuffer::bytes_for(size, Framebuffer::row_bytes(size));
    let mut memory: Vec<u8, _> = Vec::with_capacity_in(bytes, ExternalMemory);
    memory.resize(bytes, 0);
    let mut canvas = Framebuffer::packed(size, ByteOrder::Big, &mut memory)
        .expect("the canvas fits");
    let Ok(()) = blank.draw(&mut canvas);
    // ANCHOR_END: canvas
    println!("ready: draw on the panel");

    // ANCHOR: loop
    let mut tracer = Tracer::new();
    let (mut reports, mut errors) = (0_u32, 0_u32);
    loop {
        // Waiting is the only part that may be cut short: a read is never
        // interrupted halfway.
        if with_timeout(IDLE_END, touch.wait()).await.is_err() {
            if tracer.strokes() > 0 {
                break;
            }
            continue;
        }
        let report = match touch.read().await {
            Ok(report) => report,
            Err(error) => {
                errors += 1;
                println!("touch: {error}");
                continue;
            }
        };
        reports += 1;
        let update = tracer.update(&report.points);
        for segment in update.segments {
            let ink = Ink {
                segment,
                width: INK_WIDTH,
            };
            let Ok(()) = ink.draw(&mut canvas);
            if let Some(area) = ink.area(size) {
                let region = Region {
                    frame: &canvas,
                    area,
                };
                if let Err(error) = screen.draw_area(area, &region).await {
                    println!("display: {error}");
                }
            }
        }
        for stroke in update.ended {
            println!("{stroke}");
        }
    }
    // ANCHOR_END: loop
    println!(
        "trace: {} strokes from {reports} reports, {errors} errors",
        tracer.strokes()
    );
    println!("ch15_touch_trace: done");
}
