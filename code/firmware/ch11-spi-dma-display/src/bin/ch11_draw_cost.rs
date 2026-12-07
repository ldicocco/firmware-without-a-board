// harness: emulate chips=s3 exit-on="ch11_draw_cost: done" max-seconds=10 screen=ch11-draw-cost args="--board custom --device 12:11:10:9:ili9341"
//! Chapter 11: what a tile costs on the bus. The same Temperature tile is drawn
//! twice: straight onto the panel through `mipidsi`, where every primitive and every
//! run of text pixels becomes a window of its own, and into a canvas that goes to the
//! panel in one window. The program counts the transactions and bytes of each.
//! The direct copy lands in the first tile's place, the canvas copy in the second's,
//! and Chapter 11's emulated test checks that their pixels match.
//!
//! From the repository's root, on the S3 (the `custom` board is the S3's only):
//! `tools/fw.py s3 run -p ch11-spi-dma-display --bin ch11_draw_cost -- --board
//! custom --device 12:11:10:9:ili9341`

#![no_std]
#![no_main]

use ch06_sensor_pipeline_logic::{Reading, Temperature};
use ch11_spi_dma_display::{Error, Panel, PanelParts};
use ch11_spi_dma_display_logic::{Layout, Tile, TileView, Traffic, Values, palette};
use embassy_executor::Spawner;
use embedded_graphics::prelude::*;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// The SPI clock, for the time the bytes alone would take on a real wire.
const SPI_MHZ: u32 = 40;

/// The values on the tile: what the first screen shows after 3 seconds.
const TILE: TileView = TileView {
    tile: Tile::Temperature,
    values: Values {
        reading: Reading {
            at_ms: 3000,
            value: Temperature::from_centi(2812),
        },
        highest: Temperature::from_centi(2812),
        alarm: false,
    },
};

fn report(how: &str, traffic: Traffic) {
    let wire_us = traffic.bytes * 8 / SPI_MHZ;
    println!("{how}: {traffic}, {wire_us} us of data at {SPI_MHZ} MHz");
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    let parts = PanelParts {
        spi: peripherals.SPI2,
        dma: peripherals.DMA_CH0,
        sclk: peripherals.GPIO12,
        mosi: peripherals.GPIO11,
        cs: peripherals.GPIO10,
        dc: peripherals.GPIO9,
    };
    let mut panel = Panel::new(parts).await.expect("the panel starts");
    report("init", panel.traffic());
    let before = panel.traffic();
    panel.clear(palette::BACKGROUND).await.expect("clear");
    report("clear", panel.traffic() - before);
    let layout = Layout::new(panel.size()).expect("the column fits the panel");

    // ANCHOR: direct
    let origin = layout.tile(Tile::Temperature).top_left;
    let before = panel.traffic();
    TILE.draw(&mut panel.direct().translated(origin))
        .map_err(Error::from)
        .expect("drawn directly");
    report("direct", panel.traffic() - before);
    // ANCHOR_END: direct

    // ANCHOR: canvas
    let area = layout.tile(Tile::Highest);
    let before = panel.traffic();
    panel
        .draw(area, &TILE)
        .await
        .expect("drawn through a canvas");
    report("canvas", panel.traffic() - before);
    // ANCHOR_END: canvas

    println!("ch11_draw_cost: done");
}
