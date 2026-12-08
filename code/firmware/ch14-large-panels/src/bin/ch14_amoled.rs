// harness: emulate exit-on="ch14_amoled: done" max-seconds=15 screen=ch14-amoled args-s3="--board waveshare-amoled18-v2 --flash-mb 16 --psram-mb 8" args-s31="--board mosaico"
//! Chapter 14: one CO5300 driver on two chips. A round gauge sweeps from 0 to 100 %
//! twice: once sent as fast as the CPU draws, once in step with the panel's tearing
//! signal. Each frame is drawn once into a framebuffer in PSRAM, and the driver
//! sends the gauge's square in strips through one window. The program prints the
//! frame rate of each sweep, in emulated time, and what one frame would take on a
//! real 80 MHz bus.
//!
//! From the repository's root, on the S3 with Waveshare's 1.8-inch AMOLED board:
//! `tools/fw.py s3 run -p ch14-large-panels --bin ch14_amoled -- --board
//! waveshare-amoled18-v2 --flash-mb 16 --psram-mb 8 --tft-png amoled.png`
//! and on the S31 with the ESP-Mosaico:
//! `tools/fw.py s31 run -p ch14-large-panels --bin ch14_amoled -- --board mosaico
//! --tft-png amoled.png`

#![no_std]
#![no_main]

use allocator_api2::vec::Vec;
use ch11_spi_dma_display_logic::palette;
use ch14_large_panels::board::{AmoledParts, amoled, psram_config};
use ch14_large_panels::co5300::Pace;
use ch14_large_panels_logic::{
    ByteOrder, FrameClock, Framebuffer, Gauge, wire_time_us,
};
use embassy_executor::Spawner;
use embassy_time::Instant;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use esp_alloc::ExternalMemory;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::psram::Psram;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// The gauge's values in one sweep: 0 to 100 % in steps of 4, 26 frames.
const STEP: usize = 4;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // ANCHOR: parts
    #[cfg(feature = "s3")]
    let parts = AmoledParts {
        spi: peripherals.SPI2,
        dma: peripherals.DMA_CH0,
        sclk: peripherals.GPIO11,
        cs: peripherals.GPIO12,
        sio0: peripherals.GPIO4,
        sio1: peripherals.GPIO5,
        sio2: peripherals.GPIO6,
        sio3: peripherals.GPIO7,
        te: peripherals.GPIO13,
    };
    #[cfg(feature = "s31")]
    let parts = AmoledParts {
        spi: peripherals.SPI2,
        dma: peripherals.DMA_AXI_CH0,
        sclk: peripherals.GPIO42,
        cs: peripherals.GPIO50,
        sio0: peripherals.GPIO36,
        sio1: peripherals.GPIO51,
        sio2: peripherals.GPIO35,
        sio3: peripherals.GPIO9,
        te: peripherals.GPIO43,
        reset: peripherals.GPIO44,
        power: peripherals.GPIO60,
    };
    let mut amoled = amoled(parts).await.expect("the panel starts");
    let panel = &mut amoled.panel;
    // ANCHOR_END: parts
    let geometry = panel.geometry();
    println!(
        "ch14_amoled: on the {}, a {} × {} panel from column {}",
        esp_hal::chip!(),
        geometry.size.width,
        geometry.size.height,
        geometry.column_offset
    );

    // ANCHOR: sweeps
    let background = Rectangle::new(Point::zero(), geometry.size)
        .into_styled(PrimitiveStyle::with_fill(palette::BACKGROUND));
    panel
        .flush(panel.area(), &background, Pace::Te)
        .await
        .expect("the panel is cleared");

    // The gauge's square, in a framebuffer in PSRAM, in the panel's byte order.
    let psram = Psram::new(peripherals.PSRAM, psram_config());
    esp_alloc::psram_allocator!(&psram);
    let side = geometry.size.width.min(geometry.size.height) - 48;
    let square = Size::new_equal(side);
    let at =
        panel.area().center() - Point::new_equal(i32::try_from(side / 2).unwrap_or(0));
    let bytes = Framebuffer::bytes_for(square, Framebuffer::row_bytes(square));
    let mut memory: Vec<u8, _> = Vec::with_capacity_in(bytes, ExternalMemory);
    memory.resize(bytes, 0);
    let mut frame = Framebuffer::packed(square, ByteOrder::Big, &mut memory)
        .expect("the square fits");
    let gauge = |percent| Gauge {
        center: Rectangle::new(Point::zero(), square).center(),
        diameter: u16::try_from(side).unwrap_or(u16::MAX),
        percent,
    };

    for (pace, name) in [(Pace::Free, "free"), (Pace::Te, "with TE")] {
        let sent = panel.pixel_bytes();
        let mut clock = FrameClock::new();
        for percent in (0..=100).step_by(STEP) {
            let Ok(()) = gauge(percent).draw(&mut frame);
            match panel.show(at, &frame, pace).await {
                Ok(()) => clock.tick(Instant::now().as_micros()),
                Err(error) => println!("gauge: {percent} % not sent: {error}"),
            }
        }
        let bytes = (panel.pixel_bytes() - sent) / u64::from(clock.frames().max(1));
        println!("{name}: {clock}, {bytes} bytes a frame");
    }
    // ANCHOR_END: sweeps

    // ANCHOR: real_bus
    println!(
        "on a board: {} us a frame on four lines at 80 MHz",
        wire_time_us(frame.bytes().len(), 80_000_000, 4)
    );
    // ANCHOR_END: real_bus

    let Ok(()) = gauge(72).draw(&mut frame);
    panel
        .show(at, &frame, Pace::Te)
        .await
        .expect("the last frame");
    println!("ch14_amoled: done");
}
