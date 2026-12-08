// harness: emulate chips=s3 exit-on="ch14_rgb_panel: done" max-seconds=15 screen=ch14-rgb-panel args="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8"
//! Chapter 14: the Lab Monitor's screen on the Waveshare ESP32-S3-Touch-LCD-4B, with
//! bounce buffers and double buffering. The DMA reads two 16-line blocks in internal
//! RAM, and the GDMA's EOF interrupt refills each from the framebuffer in PSRAM as
//! soon as the DMA is done with it. Ten times a second the program samples Chapter
//! 6's simulated heater, draws the whole screen into the back framebuffer and
//! presents it; the interrupt swaps the framebuffers at the next frame's start.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch14-large-panels --bin ch14_rgb_panel -- --board
//! waveshare-lcd4b --flash-mb 16 --psram-mb 8 --tft-png rgb-panel.png`

#![no_std]
#![no_main]

use allocator_api2::vec::Vec;
use ch06_sensor_pipeline_logic::{
    Alarm, HEATER_PROFILE, MovingAverage, Reading, SimulatedSensor, Temperature,
    Threshold,
};
use ch11_spi_dma_display_logic::Values;
use ch14_large_panels::lcd4b_parts;
use ch14_large_panels::rgb::{
    self, BLOCK_BYTES, BOUNCE, BOUNCE_DESCRIPTORS, Block, FRAME_BYTES, Scanout,
};
use ch14_large_panels_logic::{ByteOrder, Framebuffer, LabScreen, RgbTiming};
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Ticker};
use embedded_graphics::prelude::*;
use esp_alloc::ExternalMemory;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::dma::DmaDescriptor;
use esp_hal::psram::{Psram, PsramConfig};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use static_cell::ConstStaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the screen updates before the program prints its counts.
const RUN_TIME: Duration = Duration::from_millis(4_500);

/// Chapter 6's alarm, sensor and sampling period.
const RAISE_ABOVE: Temperature = Temperature::from_centi(2800);
const CLEAR_BELOW: Temperature = Temperature::from_centi(2700);
const SENSOR_NOISE: i32 = 30;
const SENSOR_SEED: u32 = 6;
const PERIOD_MS: u32 = 100;

// ANCHOR: statics
/// Eight descriptors, four a block, and the two blocks: 30 KiB of internal RAM.
static DESCRIPTORS: ConstStaticCell<[DmaDescriptor; BOUNCE_DESCRIPTORS]> =
    ConstStaticCell::new([DmaDescriptor::EMPTY; BOUNCE_DESCRIPTORS]);
static BLOCKS: ConstStaticCell<[Block; 2]> =
    ConstStaticCell::new([Block([0; BLOCK_BYTES]), Block([0; BLOCK_BYTES])]);
// ANCHOR_END: statics

/// A framebuffer in PSRAM, for the program's whole run. The DMA never reads it, so
/// it needs no alignment: any PSRAM will do.
fn framebuffer() -> &'static mut [u8] {
    let mut frame: Vec<u8, _> = Vec::with_capacity_in(FRAME_BYTES, ExternalMemory);
    frame.resize(FRAME_BYTES, 0);
    frame.leak()
}

/// Draws the whole screen into `frame`.
fn draw(frame: &mut [u8], values: Values) {
    let size = Size::new(u32::from(rgb::WIDTH), u32::from(rgb::HEIGHT));
    if let Ok(mut target) = Framebuffer::packed(size, ByteOrder::Little, frame) {
        let Ok(()) = LabScreen { values }.draw(&mut target);
    }
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch14_rgb_panel: on the {}", esp_hal::chip!());

    let display = rgb::lcd4b(lcd4b_parts!(peripherals)).expect("the board's display");
    let (_i2c, commands) = rgb::panel_on(display.i2c).await.expect("the panel wakes");
    println!("panel: {commands} commands through the expander");

    let psram = Psram::new(peripherals.PSRAM, PsramConfig::default());
    esp_alloc::psram_allocator!(&psram);

    // ANCHOR: start
    let mut sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
    let mut average = MovingAverage::<4>::new();
    let mut threshold =
        Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
    let mut values = Values {
        reading: Reading {
            at_ms: 0,
            value: sensor.read(0),
        },
        highest: Temperature::from_centi(i32::MIN),
        alarm: false,
    };

    let front = framebuffer();
    draw(front, values);
    let scanout = Scanout::start(display.dpi, DESCRIPTORS.take(), BLOCKS.take(), front)
        .expect("LCD_CAM starts");
    let deadline_us = BOUNCE.deadline_ns(&RgbTiming::WAVESHARE_LCD4B) / 1000;
    println!(
        "scanout: {} blocks of {} lines, {deadline_us} us to refill each",
        BOUNCE.blocks, BOUNCE.lines
    );
    // ANCHOR_END: start

    // ANCHOR: loop
    let mut back = framebuffer();
    let mut longest_draw_us = 0;
    let mut presented = 0_u32;
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
    let deadline = Instant::now() + RUN_TIME;
    while Instant::now() < deadline {
        ticker.next().await;
        let at_ms = values.reading.at_ms + PERIOD_MS;
        let value = average.push(sensor.read(at_ms));
        let reading = Reading { at_ms, value };
        if let Some(transition) = threshold.update(value) {
            println!(
                "sampler: {}",
                Alarm {
                    transition,
                    reading
                }
            );
        }
        values = Values {
            reading,
            highest: values.highest.max(value),
            alarm: threshold.is_raised(),
        };

        // The back buffer holds the screen from two presents ago: draw all of it.
        let started = Instant::now();
        draw(back, values);
        longest_draw_us = longest_draw_us.max(started.elapsed().as_micros());
        back = scanout.present(back).await;
        presented += 1;
    }
    // ANCHOR_END: loop

    let stats = scanout.stats();
    println!("scanout: {}", stats.frames);
    println!(
        "scanout: {} refills, {} blocks missed, {} swaps",
        stats.refills, stats.missed, stats.swaps
    );
    println!("display: {presented} screens drawn, the longest in {longest_draw_us} us");
    println!(
        "display: showing {}, alarm {}",
        values.reading, values.alarm
    );
    println!("ch14_rgb_panel: done");
}
