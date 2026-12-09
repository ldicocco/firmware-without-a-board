//! Chapter 15's touch programs, driven by touch scripts: the annotation pad on the
//! two AMOLED boards, the gesture pages on Waveshare's 4-inch board and the
//! Mosaico, two fingers on the 1.75-inch AMOLED board, and three fingers on an
//! FT5x06 on the `custom` board. The scripts come from `sim_harness::touch`, and
//! the files that drive the programs from the command line
//! (`code/firmware/ch15-touch/scripts/`) are written from the same functions.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use ch11_spi_dma_display_logic::palette;
use ch15_touch_logic::{Page, Pages, PagesView, STROKE_COLORS};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::pixelcolor::raw::RawU16;
use embedded_graphics::prelude::*;
use sim_harness::touch::{circle, line, polyline};
use sim_harness::{
    Board, Chip, Contact, Firmware, Frame, Sim, SimError, TouchScript, golden, paths,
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

/// Each chip's board for a program: the trace runs on the AMOLED boards, the
/// gestures on the 4-inch RGB board and the Mosaico.
fn trace_board(chip: Chip) -> Board {
    match chip {
        Chip::S3 => Board::WaveshareAmoled18V2,
        Chip::S31 => Board::Mosaico,
    }
}

fn gestures_board(chip: Chip) -> Board {
    match chip {
        Chip::S3 => Board::WaveshareLcd4b,
        Chip::S31 => Board::Mosaico,
    }
}

/// The middle of each board's panel: 368 × 448 on the S3's AMOLED board, 480 ×
/// 480 on the others.
fn trace_center(chip: Chip) -> (u16, u16) {
    match chip {
        Chip::S3 => (184, 224),
        Chip::S31 => (240, 240),
    }
}

/// `(dx, dy)` from `center`.
fn at(center: (u16, u16), dx: i32, dy: i32) -> (u16, u16) {
    let shift = |c: u16, d: i32| u16::try_from(i32::from(c) + d).expect("on the panel");
    (shift(center.0, dx), shift(center.1, dy))
}

/// When the scripts start: well after each program prints "ready" (the tests
/// check that), the same on both chips.
const TRACE_START: f64 = 2.0;
const GESTURES_START: f64 = 3.0;
const TWO_FINGERS_START: f64 = 1.5;
const THREE_FINGERS_START: f64 = 1.5;

// ANCHOR: trace_script
/// An annotation: a circle round a spot, an arrow pointing at it, and a dot on
/// the spot, one stroke a second.
fn trace_script(chip: Chip) -> TouchScript {
    let c = trace_center(chip);
    let spot = at(c, 40, -40);
    let mut script = TouchScript::new();
    script
        .stroke(seconds(TRACE_START), &circle(spot, 50, 40))
        .stroke(
            seconds(TRACE_START + 1.0),
            &line(at(c, -100, 100), at(c, -10, 10), 20),
        )
        .stroke(
            seconds(TRACE_START + 2.0),
            &polyline(&[at(c, -40, 10), at(c, -10, 10), at(c, -10, 40)], 8),
        )
        .press(seconds(TRACE_START + 3.0), spot, Duration::from_millis(60));
    script
}
// ANCHOR_END: trace_script

// ANCHOR: gestures_script
/// Swipes through the pages and past the last, back one, a long press that locks
/// the pages, a swipe that the lock stops, a long press that unlocks them, a tap,
/// and a slow drag that is no gesture.
fn gestures_script() -> TouchScript {
    let (left, right) = ((360, 240), (120, 240));
    let quick = Duration::from_millis(200);
    let hold = Duration::from_millis(900);
    let t = |offset: f64| seconds(GESTURES_START + offset);
    let mut script = TouchScript::new();
    script
        .swipe(t(0.0), left, right, quick)
        .swipe(t(1.0), left, right, quick)
        .swipe(t(2.0), left, right, quick)
        .swipe(t(3.0), right, left, quick)
        .press(t(4.0), (240, 330), hold)
        .swipe(t(5.5), left, right, quick)
        .press(t(6.5), (240, 330), hold)
        .press(t(8.0), (330, 150), Duration::from_millis(80))
        .swipe(t(9.0), (100, 400), (380, 400), Duration::from_millis(1200));
    script
}
// ANCHOR_END: gestures_script

// ANCHOR: two_fingers_script
/// Two fingers land on either side of the round panel's center and spread apart,
/// the second faster; it lifts first, and the first lifts a tenth of a second
/// later.
fn two_fingers_script() -> TouchScript {
    let at = seconds(TWO_FINGERS_START);
    let mut script = TouchScript::new();
    script
        .stroke_with(Contact(0), at, &line((213, 233), (113, 233), 30))
        .stroke_with(Contact(1), at, &line((253, 233), (353, 233), 20));
    script
}
// ANCHOR_END: two_fingers_script

// ANCHOR: three_fingers_script
/// Three fingers land in a row across the top of a 320 × 480 panel and slide
/// down together, the middle one farthest: the right one lifts first, then the
/// left, then the middle.
fn three_fingers_script() -> TouchScript {
    let at = seconds(THREE_FINGERS_START);
    let mut script = TouchScript::new();
    script
        .stroke_with(Contact(0), at, &line((80, 120), (80, 320), 20))
        .stroke_with(Contact(1), at, &line((160, 120), (160, 360), 24))
        .stroke_with(Contact(2), at, &line((240, 120), (240, 280), 16));
    script
}
// ANCHOR_END: three_fingers_script

fn script_file(name: &str) -> PathBuf {
    paths::repo_root()
        .join("code/firmware/ch15-touch/scripts")
        .join(format!("{name}.txt"))
}

/// The script files are what the generator writes: `SIM_BLESS=1` rewrites them.
/// The trace has one a chip, since the panels differ; the gestures share one.
#[test]
fn the_script_files_match_the_generator() {
    let scripts = Chip::ALL
        .map(|chip| (format!("trace-{chip}"), trace_script(chip)))
        .into_iter()
        .chain([
            ("gestures".to_owned(), gestures_script()),
            ("two-fingers".to_owned(), two_fingers_script()),
            ("three-fingers".to_owned(), three_fingers_script()),
        ]);
    for (name, script) in scripts {
        let file = script_file(&name);
        let text = format!(
            "# Chapter 15's {name} script, written by\n\
             # code/host/firmware-tests/tests/ch15_touch.rs (SIM_BLESS=1).\n{}",
            script.text()
        );
        if std::env::var_os(golden::BLESS_VAR).is_some() {
            fs::write(&file, &text).expect("the script file is written");
        }
        let committed = fs::read_to_string(&file).expect("the script file");
        assert_eq!(committed, text, "{} is stale", file.display());
    }
}

// ANCHOR: trace_test
#[test]
fn the_pad_draws_the_annotation_on_both_chips() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch15-touch", "ch15_touch_trace")?;
        let mut sim = Sim::builder(&firmware)
            .board(trace_board(chip))
            .script(trace_script(chip).text())
            .boot()?;
        let ready = sim.run_until_console("ready: draw", Duration::from_secs(5))?;
        assert!(
            ready < seconds(TRACE_START - 0.5),
            "{chip}: ready at {ready:?}"
        );
        sim.run_until_console("ch15_touch_trace: done", Duration::from_secs(15))?;

        let frame = sim.frame()?;
        let c = trace_center(chip);
        let p = |(x, y): (u16, u16)| Point::new(x.into(), y.into());
        // The circle's top, the arrow's tail, the head's corner, the dot: each in
        // its stroke's color.
        assert_eq!(pixel(&frame, p(at(c, 40, -90))), Some(STROKE_COLORS[0]));
        assert_eq!(pixel(&frame, p(at(c, -100, 100))), Some(STROKE_COLORS[1]));
        assert_eq!(pixel(&frame, p(at(c, -40, 10))), Some(STROKE_COLORS[2]));
        assert_eq!(pixel(&frame, p(at(c, 40, -40))), Some(STROKE_COLORS[3]));
        // Inside the circle, away from the dot: nothing drawn.
        assert_eq!(pixel(&frame, p(at(c, 70, -40))), Some(palette::BACKGROUND));

        golden::check(
            &golden::firmware_file("ch15-touch", "ch15_touch_trace", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: trace_test

// ANCHOR: gestures_test
#[test]
fn gestures_turn_and_lock_the_pages_on_both_chips() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch15-touch", "ch15_gestures")?;
        let mut sim = Sim::builder(&firmware)
            .board(gestures_board(chip))
            .script(gestures_script().text())
            .boot()?;
        let ready = sim.run_until_console("ready: Climate", Duration::from_secs(5))?;
        assert!(
            ready < seconds(GESTURES_START - 0.5),
            "{chip}: ready at {ready:?}"
        );
        sim.run_until_console("ch15_gestures: done", Duration::from_secs(20))?;

        let lines = sim.program_lines();
        assert!(
            lines
                .iter()
                .any(|l| l == "gestures: 8, showing Bench supply")
        );
        // The slow drag at the end was no gesture.
        assert!(
            !lines
                .iter()
                .any(|l| l.starts_with("gesture: swipe right from (100"))
        );

        // The second page's dot is filled, the pages are not locked, and the tap
        // left its ring.
        let frame = sim.frame()?;
        let view: PagesView = Pages::new().view(Size::new(480, 480));
        assert_eq!(pixel(&frame, view.dot(1)), Some(palette::TEXT));
        assert_ne!(pixel(&frame, view.dot(0)), Some(palette::TEXT));
        let ring = Point::new(330, 150 - 19);
        assert_eq!(pixel(&frame, ring), Some(palette::OK));
        assert_eq!(Page::ALL[1], Page::Bench);

        golden::check(
            &golden::firmware_file("ch15-touch", "ch15_gestures", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: gestures_test

// ANCHOR: two_fingers_test
#[test]
fn two_fingers_from_a_script_keep_their_numbers() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch15-touch", "ch15_two_fingers")?;
    let mut sim = Sim::builder(&firmware)
        .board(Board::WaveshareAmoled175)
        .script(two_fingers_script().text())
        .boot()?;
    let ready = sim.run_until_console("ready", Duration::from_secs(5))?;
    assert!(
        ready < seconds(TWO_FINGERS_START - 0.5),
        "ready at {ready:?}"
    );
    sim.run_until_console("ch15_two_fingers: done", Duration::from_secs(10))?;

    // The second finger's stroke ends first and keeps its number.
    let lines = sim.program_lines();
    let wanted = [
        "fingers: #0 (213, 233), #1 (253, 233)",
        "fingers: #0",
        "stroke 2:",
        "fingers: none",
        "stroke 1:",
    ];
    let starts = |line: &String, start: &str| line.starts_with(start);
    let mut rest = lines.iter();
    for start in wanted {
        assert!(
            rest.any(|line| starts(line, start)),
            "{start:?} in {lines:#?}"
        );
    }
    golden::check(
        &golden::firmware_file("ch15-touch", "ch15_two_fingers", Chip::S3),
        &lines,
    )?;
    Ok(())
}
// ANCHOR_END: two_fingers_test

// ANCHOR: multitouch_test
#[test]
fn three_fingers_on_the_ft5x06_keep_their_numbers() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch15-touch", "ch15_multitouch")?;
    let mut sim = Sim::builder(&firmware)
        .board(Board::custom(["0:0x38:ft5x06"]))
        .script(three_fingers_script().text())
        .boot()?;
    let ready = sim.run_until_console("ready", Duration::from_secs(5))?;
    assert!(
        ready < seconds(THREE_FINGERS_START - 0.5),
        "ready at {ready:?}"
    );
    sim.run_until_console("ch15_multitouch: done", Duration::from_secs(10))?;

    // The right finger lifts first, then the left, then the middle, and each
    // stroke keeps the number its finger landed with.
    let lines = sim.program_lines();
    let wanted = [
        "fingers: #0 (80, 120), #1 (160, 120), #2 (240, 120)",
        "stroke 3: 11 points from (240, 120) to (240, 280)",
        "stroke 1: 13 points from (80, 120) to (80, 309)",
        "fingers: none",
        "stroke 2: 16 points from (160, 120) to (160, 360)",
    ];
    assert_eq!(golden::first_missing(&lines, wanted), None, "{lines:#?}");
    golden::check(
        &golden::firmware_file("ch15-touch", "ch15_multitouch", Chip::S3),
        &lines,
    )?;
    Ok(())
}
// ANCHOR_END: multitouch_test
