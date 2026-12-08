// harness: emulate chips=s3 exit-on="ch14_rgb_direct: done" max-seconds=10 screen=ch14-rgb-direct args="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8"
//! Chapter 14: the Waveshare ESP32-S3-Touch-LCD-4B's 480 × 480 RGB panel, scanned
//! straight from a framebuffer in PSRAM. The program wakes the ST7701S through the
//! I/O expander, draws a test pattern into the framebuffer, starts LCD_CAM on a ring
//! of DMA descriptors over it, and counts frames for a second while the CPU does
//! nothing at all.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch14-large-panels --bin ch14_rgb_direct -- --board
//! waveshare-lcd4b --flash-mb 16 --psram-mb 8 --tft-png rgb-direct.png`

#![no_std]
#![no_main]

use allocator_api2::vec::Vec;
use ch14_large_panels::lcd4b_parts;
use ch14_large_panels::rgb::{self, Direct, FRAME_BYTES, FRAME_DESCRIPTORS};
use ch14_large_panels_logic::{ByteOrder, Framebuffer, RgbTiming, TestPattern};
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use embedded_graphics::prelude::*;
use esp_alloc::DmaCompatibleExternalMemory;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::dma::DmaDescriptor;
use esp_hal::psram::{Psram, PsramConfig};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use static_cell::ConstStaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

/// The ring of descriptors over the framebuffer: 115 of them, 1,380 bytes, in
/// internal RAM, where the DMA reads descriptors.
static DESCRIPTORS: ConstStaticCell<[DmaDescriptor; FRAME_DESCRIPTORS]> =
    ConstStaticCell::new([DmaDescriptor::EMPTY; FRAME_DESCRIPTORS]);

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch14_rgb_direct: on the {}", esp_hal::chip!());

    // ANCHOR: wake
    let display = rgb::lcd4b(lcd4b_parts!(peripherals)).expect("the board's display");
    let started = Instant::now();
    let (_i2c, commands) = rgb::panel_on(display.i2c).await.expect("the panel wakes");
    println!(
        "panel: {commands} commands through the expander in {} ms",
        started.elapsed().as_millis()
    );
    // ANCHOR_END: wake

    // ANCHOR: framebuffer
    // The framebuffer is 450 KiB: PSRAM, from esp-alloc's DMA-compatible
    // allocator, which aligns it for the DMA's bursts. It lives for the whole
    // program, so the vector is leaked into a `&'static mut [u8]`.
    let psram = Psram::new(peripherals.PSRAM, PsramConfig::default());
    esp_alloc::psram_allocator!(&psram);
    let mut frame: Vec<u8, _> =
        Vec::with_capacity_in(FRAME_BYTES, DmaCompatibleExternalMemory);
    frame.resize(FRAME_BYTES, 0);
    let frame = frame.leak();
    println!("framebuffer: {} bytes at {:p}", frame.len(), frame.as_ptr());

    let size = Size::new(u32::from(rgb::WIDTH), u32::from(rgb::HEIGHT));
    let mut target = Framebuffer::packed(size, ByteOrder::Little, &mut *frame)
        .expect("the frame fits the buffer");
    let Ok(()) = TestPattern.draw(&mut target);
    // ANCHOR_END: framebuffer

    // ANCHOR: start
    let direct =
        Direct::start(display.dpi, DESCRIPTORS.take(), frame).expect("LCD_CAM starts");
    println!(
        "scanout: started, {} expected",
        RgbTiming::WAVESHARE_LCD4B.refresh()
    );
    Timer::after(Duration::from_secs(1)).await;
    println!("scanout: {}", direct.frames());
    // ANCHOR_END: start
    println!("ch14_rgb_direct: done");
}
