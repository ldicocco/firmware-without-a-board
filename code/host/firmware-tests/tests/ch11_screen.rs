//! Chapter 11's programs on the screen, on both chips: the emulated test reads the
//! panel's pixels and checks them against the layout and the colors the firmware
//! draws with, from `ch11-spi-dma-display-logic`.

use std::time::Duration;

use ch11_spi_dma_display_logic::{Layout, Tile, palette};
use embedded_graphics::pixelcolor::{IntoStorage, Rgb565};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use firmware_tests::SOON;
use sim_harness::{Board, Chip, Firmware, Frame, Sim, SimError, golden};

/// The board with each chip's panel: an ILI9341 on SPI2's default pins on the S3,
/// the Mosaico's CO5300 on the S31.
fn board(chip: Chip) -> Board {
    match chip {
        Chip::S3 => Board::custom(["12:11:10:9:ili9341"]),
        Chip::S31 => Board::Mosaico,
    }
}

/// The layout the firmware computed for this frame's panel.
fn layout(frame: &Frame) -> Layout {
    let size = Size::new(
        u32::try_from(frame.width).expect("a panel's width"),
        u32::try_from(frame.height).expect("a panel's height"),
    );
    Layout::new(size).expect("the column fits the panel")
}

/// The pixel at `point` of the frame, if it is on it.
fn pixel(frame: &Frame, point: Point) -> Option<Rgb565> {
    let x = usize::try_from(point.x).ok()?;
    let y = usize::try_from(point.y).ok()?;
    let raw = frame.pixel(x, y)?;
    Some(Rgb565::from(
        embedded_graphics::pixelcolor::raw::RawU16::new(raw),
    ))
}

/// A tile's color in the middle of its bottom edge, below its text.
fn tile_color(frame: &Frame, tile: Tile) -> Option<Rgb565> {
    let area = layout(frame).tile(tile);
    pixel(frame, area.top_left + Point::new(110, 64))
}

// ANCHOR: alarm
#[test]
fn the_alarm_tile_turns_red_when_the_alarm_is_raised() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware =
            Firmware::build(chip, "ch11-spi-dma-display", "ch11_first_screen")?;
        let mut sim = Sim::boot(&firmware, board(chip))?;
        sim.run_until_console("display: cleared, title drawn", SOON)?;
        sim.run_for(Duration::from_secs(2))?;

        let warming = sim.frame()?;
        let title = layout(&warming).title();
        assert_eq!(
            pixel(&warming, title.top_left + Point::new(5, 5)),
            Some(palette::TITLE),
            "{chip}: the title bar"
        );
        assert_eq!(
            tile_color(&warming, Tile::Alarm),
            Some(palette::OK),
            "{chip}"
        );

        sim.run_until_console("sampler: alarm raised", Duration::from_secs(3))?;
        // The display task redraws within one sampling period.
        sim.run_for(Duration::from_millis(100))?;
        let raised = sim.frame()?;
        assert_eq!(
            tile_color(&raised, Tile::Alarm),
            Some(palette::ALARM),
            "{chip}"
        );

        sim.run_until_console("ch11_first_screen: done", Duration::from_secs(2))?;
        golden::check(
            &golden::firmware_file("ch11-spi-dma-display", "ch11_first_screen", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: alarm

/// The pixels of `area`, row by row, as the frame shows them.
fn pixels(frame: &Frame, area: &Rectangle) -> Vec<u16> {
    area.points()
        .filter_map(|point| pixel(frame, point))
        .map(IntoStorage::into_storage)
        .collect()
}

// ANCHOR: same
#[test]
fn a_tile_drawn_directly_matches_one_drawn_through_a_canvas() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch11-spi-dma-display", "ch11_draw_cost")?;
    let mut sim = Sim::boot(&firmware, board(Chip::S3))?;
    sim.run_until_console("ch11_draw_cost: done", Duration::from_secs(5))?;

    let frame = sim.frame()?;
    let direct = pixels(&frame, &layout(&frame).tile(Tile::Temperature));
    let canvas = pixels(&frame, &layout(&frame).tile(Tile::Highest));
    assert_eq!(direct.len(), 220 * 70);
    assert!(direct == canvas, "the two copies of the tile differ");
    Ok(())
}
// ANCHOR_END: same
