//! Chapter 14's large panels: the RGB panel of the Waveshare ESP32-S3-Touch-LCD-4B,
//! scanned straight from PSRAM and through bounce buffers, and the CO5300 AMOLEDs on
//! both chips. The tests read the panels' pixels and check them against what the
//! firmware draws, from `ch14-large-panels-logic`.

use std::time::Duration;

use ch11_spi_dma_display_logic::{Layout, Tile, palette};
use ch14_large_panels_logic::{Gauge, TestPattern};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::pixelcolor::raw::RawU16;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use sim_harness::{Board, Chip, Firmware, Frame, Sim, SimError, golden};

/// The pixel at `point` of the frame, if it is on it.
fn pixel(frame: &Frame, point: Point) -> Option<Rgb565> {
    let x = usize::try_from(point.x).ok()?;
    let y = usize::try_from(point.y).ok()?;
    Some(Rgb565::from(RawU16::new(frame.pixel(x, y)?)))
}

/// The frame's size, as embedded-graphics counts it.
fn size(frame: &Frame) -> Size {
    Size::new(
        u32::try_from(frame.width).expect("a panel's width"),
        u32::try_from(frame.height).expect("a panel's height"),
    )
}

// ANCHOR: pattern
#[test]
fn the_rgb_panel_shows_the_test_pattern_in_place() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch14-large-panels", "ch14_rgb_direct")?;
    let mut sim = Sim::boot(&firmware, Board::WaveshareLcd4b)?;
    sim.run_until_console("ch14_rgb_direct: done", Duration::from_secs(5))?;

    let frame = sim.frame()?;
    assert_eq!(size(&frame), Size::new(480, 480));
    // Red where red is drawn: the bytes and the data lines are in the right order.
    for (index, color) in (0..).zip(TestPattern::BARS) {
        assert_eq!(
            pixel(&frame, Point::new(30 + 60 * index, 200)),
            Some(color),
            "bar {index}"
        );
    }
    assert_eq!(
        pixel(&frame, Point::new(7, 400)),
        Some(TestPattern::gray(0))
    );
    assert_eq!(
        pixel(&frame, Point::new(470, 400)),
        Some(TestPattern::gray(31))
    );
    // The white edge on all four sides: no line lost at the top or the bottom.
    for corner in [Point::new(0, 0), Point::new(479, 0), Point::new(0, 479)] {
        assert_eq!(pixel(&frame, corner), Some(Rgb565::WHITE), "{corner:?}");
    }
    assert_eq!(pixel(&frame, Point::new(479, 479)), Some(Rgb565::WHITE));

    golden::check(
        &golden::firmware_file("ch14-large-panels", "ch14_rgb_direct", Chip::S3),
        &sim.program_lines(),
    )?;
    Ok(())
}
// ANCHOR_END: pattern

/// A tile's color in the middle of its bottom edge, below its text.
fn tile_color(frame: &Frame, tile: Tile) -> Option<Rgb565> {
    let layout = Layout::new(size(frame))?;
    pixel(frame, layout.tile(tile).top_left + Point::new(110, 64))
}

// ANCHOR: alarm
#[test]
fn the_double_buffered_screen_turns_the_alarm_tile_red() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch14-large-panels", "ch14_rgb_panel")?;
    let mut sim = Sim::boot(&firmware, Board::WaveshareLcd4b)?;
    sim.run_until_console("scanout: 2 blocks", Duration::from_secs(5))?;
    sim.run_for(Duration::from_secs(1))?;

    let warming = sim.frame()?;
    let layout = Layout::new(size(&warming)).expect("the column fits the panel");
    assert_eq!(
        pixel(&warming, layout.title().top_left + Point::new(5, 5)),
        Some(palette::TITLE)
    );
    assert_eq!(tile_color(&warming, Tile::Alarm), Some(palette::OK));

    sim.run_until_console("sampler: alarm raised", Duration::from_secs(4))?;
    // Drawn into the back buffer, presented, and swapped in at a frame's start:
    // within two sampling periods.
    sim.run_for(Duration::from_millis(200))?;
    let raised = sim.frame()?;
    assert_eq!(tile_color(&raised, Tile::Alarm), Some(palette::ALARM));

    // Stopping and resuming the emulator moves the interrupts by a few
    // microseconds, so the frame gaps differ from the program's golden file: check
    // that no refill came late, and the last screen.
    sim.run_until_console("ch14_rgb_panel: done", Duration::from_secs(3))?;
    let lines = sim.program_lines();
    let refills = lines
        .iter()
        .find(|line| line.ends_with(" swaps"))
        .expect("the scanout's counts");
    assert!(refills.contains(", 0 blocks missed,"), "{refills}");
    assert!(lines.iter().any(|line| line.ends_with("alarm true")));
    Ok(())
}
// ANCHOR_END: alarm

/// The gauge as `ch14_amoled` places it on a panel of `size`: the largest square
/// with 24 pixels to spare on each side, in the middle.
fn gauge(size: Size, percent: u8) -> Gauge {
    let side = size.width.min(size.height) - 48;
    let half = i32::try_from(side / 2).expect("a small panel");
    let at = Rectangle::new(Point::zero(), size).center() - Point::new_equal(half);
    Gauge {
        center: at + Rectangle::new(Point::zero(), Size::new_equal(side)).center(),
        diameter: u16::try_from(side).expect("a small panel"),
        percent,
    }
}

// ANCHOR: gauge
#[test]
fn one_driver_leaves_the_gauge_at_72_percent_on_both_chips() -> Result<(), SimError> {
    for (chip, board) in [
        (Chip::S3, Board::WaveshareAmoled18V2),
        (Chip::S31, Board::Mosaico),
    ] {
        let firmware = Firmware::build(chip, "ch14-large-panels", "ch14_amoled")?;
        let mut sim = Sim::boot(&firmware, board)?;
        sim.run_until_console("ch14_amoled: done", Duration::from_secs(5))?;
        // The last frame waits for the tearing signal and is sent after the line.
        sim.run_for(Duration::from_millis(50))?;

        let frame = sim.frame()?;
        let gauge = gauge(size(&frame), 72);
        let radius = gauge.track_radius();
        let amber = Gauge::color(72);
        assert_eq!(pixel(&frame, gauge.at(0.1, radius)), Some(amber), "{chip}");
        assert_eq!(pixel(&frame, gauge.at(0.7, radius)), Some(amber), "{chip}");
        assert_eq!(
            pixel(&frame, gauge.at(0.9, radius)),
            Some(palette::TILE),
            "{chip}"
        );
        assert_eq!(pixel(&frame, gauge.center), Some(palette::TEXT), "{chip}");
        assert_eq!(
            pixel(&frame, Point::zero()),
            Some(palette::BACKGROUND),
            "{chip}"
        );

        golden::check(
            &golden::firmware_file("ch14-large-panels", "ch14_amoled", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: gauge
