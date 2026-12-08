//! Chapter 17's programs: the Lab Monitor's dashboard on Waveshare's 4-inch board,
//! driven through its five tabs by a touch script, and the round instrument on
//! both chips' round AMOLEDs, held still and then swung by esp32sim's motion
//! script. The instrument is also compared, pixel by pixel, with esp32sim's own
//! C demo for the Mosaico, which draws the same face with LVGL from C.
//!
//! `ch17-lab-ui` needs LVGL's C sources, which do not build for the host here, so
//! the dashboard's layout is repeated below; the instrument's arithmetic comes
//! from `ch17-lab-model` itself.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use ch17_lab_model::{Attitude, Face};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::pixelcolor::raw::RawU16;
use embedded_graphics::prelude::*;
use sim_harness::{
    Board, Chip, Firmware, Frame, Sim, SimError, TouchScript, golden, paths,
};

fn seconds(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}

/// The pixel at `point` of the frame, if it is on it.
fn pixel(frame: &Frame, point: Point) -> Option<Rgb565> {
    let x = usize::try_from(point.x).ok()?;
    let y = usize::try_from(point.y).ok()?;
    Some(Rgb565::from(RawU16::new(frame.pixel(x, y)?)))
}

/// With `SIM_BLESS=1`, the frame becomes the book's screen `name` for `chip`.
fn bless_screen(frame: &Frame, name: &str, chip: Chip) -> Result<(), SimError> {
    if std::env::var_os(golden::BLESS_VAR).is_some() {
        let file = paths::repo_root()
            .join("book/images/screens")
            .join(format!("{name}-{chip}.png"));
        frame.save_png(file)?;
    }
    Ok(())
}

// ANCHOR: layout
/// The dashboard's layout, from `ch17-lab-ui`: the five tabs along the bottom,
/// 96 pixels wide each, and on the pages above them (from y = 0) the alarm list's
/// first row, the settings' keypad and switch, and an empty stretch to swipe on.
struct Layout;

impl Layout {
    const TAB_Y: u16 = 452;
    const TAB_WIDTH: u16 = 96;
    const FIRST_ALARM: (u16, u16) = (200, 28);
    const SWITCH: (u16, u16) = (362, 31);
    const KEY_2: (u16, u16) = (148, 225);
    const KEY_6: (u16, u16) = (241, 278);
    const KEY_READY: (u16, u16) = (378, 278);
    const SWIPE: [(u16, u16); 2] = [(80, 140), (400, 140)];
}

/// The tabs, in the order of the tab bar.
#[derive(Clone, Copy, Debug)]
enum Tab {
    Overview,
    History,
    Thermal,
    Alarms,
    Settings,
}

impl Tab {
    const ALL: [Tab; 5] = [
        Tab::Overview,
        Tab::History,
        Tab::Thermal,
        Tab::Alarms,
        Tab::Settings,
    ];

    /// The middle of the tab's button.
    fn button(self) -> (u16, u16) {
        let index = self as u16;
        (
            Layout::TAB_WIDTH / 2 + Layout::TAB_WIDTH * index,
            Layout::TAB_Y,
        )
    }

    fn screen(self) -> String {
        format!("ch17-tab-{self:?}").to_lowercase()
    }
}
// ANCHOR_END: layout

// ANCHOR: dashboard_script
/// When each tab is shown, from the reset, and what the user does there: the
/// lab raises its first alarm at 09:03, about three seconds in.
fn dashboard_script() -> TouchScript {
    let tap = Duration::from_millis(100);
    let mut script = TouchScript::new();
    script
        .press(seconds(1.5), Tab::History.button(), tap)
        .press(seconds(3.0), Tab::Thermal.button(), tap)
        .press(seconds(4.5), Tab::Alarms.button(), tap)
        // The newest alarm is the first row: the current's, at 09:03.
        .press(seconds(5.0), Layout::FIRST_ALARM, tap)
        .press(seconds(9.0), Tab::Settings.button(), tap)
        // A new limit on the keypad, 26 °C, then the alarms disarmed.
        .press(seconds(9.6), Layout::KEY_2, tap)
        .press(seconds(10.0), Layout::KEY_6, tap)
        .press(seconds(10.4), Layout::KEY_READY, tap)
        .press(seconds(11.5), Layout::SWITCH, tap)
        // A swipe to the right turns back one page, to the alarms.
        .swipe(
            seconds(12.5),
            Layout::SWIPE[0],
            Layout::SWIPE[1],
            seconds(0.3),
        )
        .press(seconds(14.0), Tab::Overview.button(), tap);
    script
}

/// When each tab's screen is taken: just before the user leaves it, and on the
/// settings page just before the switch.
fn shown_until(tab: Tab) -> f64 {
    match tab {
        Tab::Overview => 1.4,
        Tab::History => 2.9,
        Tab::Thermal => 4.4,
        Tab::Alarms => 8.9,
        Tab::Settings => 11.4,
    }
}
// ANCHOR_END: dashboard_script

fn script_file(name: &str) -> PathBuf {
    paths::repo_root()
        .join("code/firmware/ch17-lvgl/scripts")
        .join(format!("{name}.txt"))
}

/// The script file is what the generator writes: `SIM_BLESS=1` rewrites it.
#[test]
fn the_script_file_matches_the_generator() {
    let file = script_file("dashboard");
    let text = format!(
        "# Chapter 17's dashboard script, written by\n\
         # code/host/firmware-tests/tests/ch17_lvgl.rs (SIM_BLESS=1).\n{}",
        dashboard_script().text()
    );
    if std::env::var_os(golden::BLESS_VAR).is_some() {
        fs::write(&file, &text).expect("the script file is written");
    }
    let committed = fs::read_to_string(&file).expect("the script file");
    assert_eq!(committed, text, "{} is stale", file.display());
}

/// The dashboard's colors, as the panel's RGB565 has them: a tile, a tile in
/// alarm, and the theme's blue, which underlines the tab that is showing.
const TILE: Rgb565 = Rgb565::new(4, 9, 5);
const ALARM_RED: Rgb565 = Rgb565::new(22, 8, 4);
const BLUE: Rgb565 = Rgb565::new(4, 37, 30);

/// A point on the underline of `tab`'s button.
fn underline(tab: Tab) -> Point {
    let (x, _) = tab.button();
    Point::new(i32::from(x), 477)
}

// ANCHOR: dashboard_test
#[test]
fn the_dashboard_follows_the_lab_and_the_user() -> Result<(), SimError> {
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "ch17-lvgl", "ch17_dashboard")?;
    let mut sim = Sim::builder(&firmware)
        .board(Board::WaveshareLcd4b)
        .script(dashboard_script().text())
        .boot()?;
    // Each tab as the user saw it, before moving on.
    let mut tabs = Vec::new();
    for tab in Tab::ALL {
        sim.run_for(seconds(shown_until(tab)) - sim.now())?;
        tabs.push((tab, sim.frame()?));
    }
    // The swipe on the settings page turned back one page, to the alarms.
    sim.run_for(seconds(13.5) - sim.now())?;
    let swiped = sim.frame()?;
    assert_eq!(pixel(&swiped, underline(Tab::Alarms)), Some(BLUE));
    assert_ne!(pixel(&swiped, underline(Tab::Settings)), Some(BLUE));
    sim.run_until_console("ch17_dashboard: done", Duration::from_secs(20))?;

    // The user's commands reached the lab in the order they were made.
    let lines = sim.program_lines();
    let commands: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.strip_prefix("lab: "))
        .filter(|l| !l.starts_with("alarm"))
        .collect();
    assert_eq!(
        commands,
        ["acknowledge alarm 1", "limit 26.00 °C", "disarmed"]
    );

    // Back on the overview: the temperature's tile is red, for alarm 2, and the
    // humidity's is not; the badge on the alarms tab counts that one alarm.
    let frame = sim.frame()?;
    assert_eq!(pixel(&frame, Point::new(20, 200)), Some(ALARM_RED));
    assert_eq!(pixel(&frame, Point::new(20, 380)), Some(TILE));
    golden::check(
        &golden::firmware_file("ch17-lvgl", "ch17_dashboard", chip),
        &lines,
    )?;
    for (tab, frame) in &tabs {
        bless_screen(frame, &tab.screen(), chip)?;
    }
    Ok(())
}
// ANCHOR_END: dashboard_test

/// The round boards, with their motion sensors.
fn round_board(chip: Chip) -> Board {
    match chip {
        Chip::S3 => Board::WaveshareAmoled18V2,
        Chip::S31 => Board::Mosaico,
    }
}

// ANCHOR: instrument_test
#[test]
fn the_instrument_follows_the_board_on_both_chips() -> Result<(), SimError> {
    // At rest, esp32sim's script holds the board upright: the bubble at the
    // bottom of its ring, and the Mosaico's top edge facing west.
    let upright = Face::new(&Attitude {
        acceleration: [0.0, -1.0, 0.0],
        field: Some([20.2, 0.0, -40.2]),
    });
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch17-lvgl", "ch17_round_instrument")?;
        let mut sim = Sim::builder(&firmware)
            .board(round_board(chip))
            .imu_motion(1)
            .boot()?;
        sim.run_until_console("ch17_round_instrument: done", Duration::from_secs(20))?;

        let lines = sim.program_lines();
        let (x, y) = upright.bubble;
        let rest = format!("2 s: bubble ({x:+}, {y:+})");
        assert!(
            lines.iter().any(|l| l.starts_with(&rest)),
            "{chip}: {lines:?}"
        );
        if chip == Chip::S31 {
            assert!(
                lines
                    .iter()
                    .any(|l| l == "2 s: bubble (+0, +50), heading 270° W")
            );
        }
        golden::check(
            &golden::firmware_file("ch17-lvgl", "ch17_round_instrument", chip),
            &lines,
        )?;
    }
    Ok(())
}
// ANCHOR_END: instrument_test

// ANCHOR: regions
/// The parts of the Mosaico's face, as bands of rows of the 480 × 480 panel,
/// top to bottom: the ring's ticks run through all of them.
const REGIONS: [(&str, std::ops::Range<usize>); 7] = [
    ("ring, top", 0..74),
    ("heading", 74..116),
    ("level and needle", 116..356),
    ("title", 356..392),
    ("hint", 392..420),
    ("uptime", 420..456),
    ("ring, bottom", 456..480),
];

/// How many pixels differ between two frames of the same size, in each region.
fn differences(a: &Frame, b: &Frame) -> Vec<(&'static str, usize)> {
    REGIONS
        .iter()
        .map(|(name, rows)| {
            let differ = a
                .rows()
                .zip(b.rows())
                .skip(rows.start)
                .take(rows.len())
                .map(|(a, b)| a.iter().zip(b).filter(|(p, q)| p != q).count())
                .sum();
            (*name, differ)
        })
        .collect()
}
// ANCHOR_END: regions

// ANCHOR: compare_test
#[test]
fn the_instrument_draws_the_c_demos_face() -> Result<(), SimError> {
    let chip = Chip::S31;
    let at_rest = seconds(2.5);
    let mut frames = Vec::new();
    for (screen, firmware) in [
        (
            "ch17-face-c",
            Firmware::esp32sim_demo(chip, "s31-mosaico-demo")?,
        ),
        (
            "ch17-face-rust",
            Firmware::build(chip, "ch17-lvgl", "ch17_round_instrument")?,
        ),
    ] {
        let mut sim = Sim::builder(&firmware)
            .board(Board::Mosaico)
            .imu_motion(1)
            .boot()?;
        sim.run_for(at_rest)?;
        let frame = sim.frame()?;
        bless_screen(&frame, screen, chip)?;
        frames.push(frame);
    }
    let lines: Vec<String> = differences(&frames[0], &frames[1])
        .into_iter()
        .map(|(region, count)| format!("{region}: {count} pixels differ"))
        .collect();
    for line in &lines {
        println!("{line}");
    }
    golden::check(
        &golden::firmware_file("ch17-lvgl", "ch17_face_vs_c_demo", chip),
        &lines,
    )
}
// ANCHOR_END: compare_test
