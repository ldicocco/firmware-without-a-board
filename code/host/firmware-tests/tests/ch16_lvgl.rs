//! Chapter 16's LVGL programs on Waveshare's 4-inch board and the ESP-Mosaico,
//! driven by touch scripts: taps on the first screen's button, and a drag and two
//! taps on the bench panel. The files that drive the programs from the command line
//! (`code/firmware/ch16-lvgl/scripts/`) are written from the same functions.
//!
//! `ch16-lab-ui` needs LVGL's C sources, which do not build for the host here, so
//! the panel's layout is repeated below: `Layout` in `ch16-lab-ui/src/bench.rs`.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::pixelcolor::raw::RawU16;
use embedded_graphics::prelude::*;
use sim_harness::{
    Board, Chip, Firmware, Frame, Sim, SimError, TouchScript, golden, paths,
};

fn seconds(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}

/// Both programs run on the 480 × 480 boards.
fn board(chip: Chip) -> Board {
    match chip {
        Chip::S3 => Board::WaveshareLcd4b,
        Chip::S31 => Board::Mosaico,
    }
}

/// The colors of LVGL's dark default theme, as the panel's RGB565 has them: the
/// screen (0x15171A), the primary blue (0x2196F3), and the dark blue of an empty
/// bar or slider. The alarm LED's red is the bench panel's own (0xB22222).
const SCREEN: Rgb565 = Rgb565::new(2, 5, 3);
const BLUE: Rgb565 = Rgb565::new(4, 37, 30);
const TRACK: Rgb565 = Rgb565::new(2, 11, 8);
const ALARM_RED: Rgb565 = Rgb565::new(22, 8, 4);

/// The middle of both panels.
const CENTER: (i32, i32) = (240, 240);

/// The bench panel's layout: offsets from the middle, the bar's and the slider's
/// width, and their range in whole degrees.
struct Layout;

impl Layout {
    const LED: (i32, i32) = (150, -85);
    const BAR: (i32, i32) = (0, -20);
    const SLIDER: (i32, i32) = (0, 90);
    const SWITCH: (i32, i32) = (-40, 160);
    const WIDTH: i32 = 280;
    const LOWEST: i32 = 20;
    const HIGHEST: i32 = 35;
}

/// The point at `offset` from the middle of the panel.
fn at((dx, dy): (i32, i32)) -> Point {
    Point::new(CENTER.0 + dx, CENTER.1 + dy)
}

/// Where a slider or bar across the middle shows `degrees`, at height `y`: the
/// nearest pixel.
fn along((_, y): (i32, i32), degrees: i32) -> Point {
    let span = Layout::HIGHEST - Layout::LOWEST;
    let left = CENTER.0 - Layout::WIDTH / 2;
    let x = left + ((degrees - Layout::LOWEST) * Layout::WIDTH + span / 2) / span;
    Point::new(x, CENTER.1 + y)
}

/// A point for a touch script.
fn touch(point: Point) -> (u16, u16) {
    let coordinate = |c: i32| u16::try_from(c).expect("on the panel");
    (coordinate(point.x), coordinate(point.y))
}

/// The pixel at `point` of the frame, if it is on it.
fn pixel(frame: &Frame, point: Point) -> Option<Rgb565> {
    let x = usize::try_from(point.x).ok()?;
    let y = usize::try_from(point.y).ok()?;
    Some(Rgb565::from(RawU16::new(frame.pixel(x, y)?)))
}

// ANCHOR: taps_script
/// Three taps on the first screen's button, half a second apart.
fn taps_script() -> TouchScript {
    let button = touch(at((0, 0)));
    let mut script = TouchScript::new();
    for start in [2.0, 2.5, 3.0] {
        script.press(seconds(start), button, Duration::from_millis(100));
    }
    script
}
// ANCHOR_END: taps_script

// ANCHOR: widgets_script
/// On the bench panel: the slider's knob dragged from 28 °C down to 25 °C, then
/// the switch tapped twice, to disarm the alarm and to arm it again.
fn widgets_script() -> TouchScript {
    let switch = touch(at(Layout::SWITCH));
    let tap = Duration::from_millis(100);
    let mut script = TouchScript::new();
    script
        .swipe(
            seconds(1.5),
            touch(along(Layout::SLIDER, 28)),
            touch(along(Layout::SLIDER, 25)),
            Duration::from_millis(200),
        )
        .press(seconds(3.0), switch, tap)
        .press(seconds(4.0), switch, tap);
    script
}
// ANCHOR_END: widgets_script

fn script_file(name: &str) -> PathBuf {
    paths::repo_root()
        .join("code/firmware/ch16-lvgl/scripts")
        .join(format!("{name}.txt"))
}

/// The script files are what the generator writes: `SIM_BLESS=1` rewrites them.
#[test]
fn the_script_files_match_the_generator() {
    for (name, script) in [("taps", taps_script()), ("widgets", widgets_script())] {
        let file = script_file(name);
        let text = format!(
            "# Chapter 16's {name} script, written by\n\
             # code/host/firmware-tests/tests/ch16_lvgl.rs (SIM_BLESS=1).\n{}",
            script.text()
        );
        if std::env::var_os(golden::BLESS_VAR).is_some() {
            fs::write(&file, &text).expect("the script file is written");
        }
        let committed = fs::read_to_string(&file).expect("the script file");
        assert_eq!(committed, text, "{} is stale", file.display());
    }
}

// ANCHOR: hello_test
#[test]
fn the_button_counts_taps_on_both_chips() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch16-lvgl", "ch16_lvgl_hello")?;
        let mut sim = Sim::builder(&firmware)
            .board(board(chip))
            .script(taps_script().text())
            .boot()?;
        sim.run_until_console("ch16_lvgl_hello: done", Duration::from_secs(10))?;

        let lines = sim.program_lines();
        assert!(lines.iter().any(|l| l == "ui: tap 3"), "{chip}: {lines:?}");
        // The button, in the theme's blue, on the theme's screen.
        let frame = sim.frame()?;
        assert_eq!(pixel(&frame, at((-50, 0))), Some(BLUE));
        assert_eq!(pixel(&frame, at((-120, 0))), Some(SCREEN));

        golden::check(
            &golden::firmware_file("ch16-lvgl", "ch16_lvgl_hello", chip),
            &lines,
        )?;
    }
    Ok(())
}
// ANCHOR_END: hello_test

// ANCHOR: widgets_test
#[test]
fn the_bench_panel_sends_its_settings_on_both_chips() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch16-lvgl", "ch16_widgets")?;
        let mut sim = Sim::builder(&firmware)
            .board(board(chip))
            .script(widgets_script().text())
            .boot()?;
        sim.run_until_console("ch16_widgets: done", Duration::from_secs(10))?;

        // The settings reached the sensor task in the order the user made them.
        let lines = sim.program_lines();
        let settings: Vec<&str> = lines
            .iter()
            .filter_map(|l| l.strip_prefix("sensor: "))
            .filter_map(|l| l.split(" at ").next())
            .filter(|l| !l.starts_with("alarm"))
            .collect();
        assert_eq!(settings, ["limit 25.00 °C", "disarmed", "armed"], "{chip}");

        // The alarm is raised and armed: the LED is lit, the switch is on. The
        // knob is at 25 °C, and the bar near 30 °C.
        let frame = sim.frame()?;
        assert_eq!(pixel(&frame, at(Layout::LED)), Some(ALARM_RED));
        assert_eq!(
            pixel(&frame, at(Layout::SWITCH) - Point::new(10, 0)),
            Some(BLUE)
        );
        assert_eq!(pixel(&frame, along(Layout::SLIDER, 25)), Some(BLUE));
        assert_eq!(pixel(&frame, along(Layout::SLIDER, 27)), Some(TRACK));
        assert_eq!(pixel(&frame, along(Layout::BAR, 29)), Some(BLUE));
        assert_eq!(pixel(&frame, along(Layout::BAR, 31)), Some(TRACK));

        golden::check(
            &golden::firmware_file("ch16-lvgl", "ch16_widgets", chip),
            &lines,
        )?;
    }
    Ok(())
}
// ANCHOR_END: widgets_test
