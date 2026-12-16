//! Chapter 12's programs: the status ring on the S3's `atech14` board, turned by the
//! knob and colored by the heater, and the haptic alarm on the S31's Mosaico. The
//! tests read the LEDs the boards decode and compare them with the logic crate's.

use std::iter;
use std::time::Duration;

use ch12_leds_pwm_encoders_logic::{Lightness, Page, RING_LEDS, Rgb, Status, ring};
use firmware_tests::SOON;
use sim_harness::{Board, Chip, Firmware, Sim, SimError, golden};

/// The ring as the board reports it, counter-clockwise from 12 o'clock, for colors
/// given clockwise, as the logic crate gives them.
fn as_board_reports(clockwise: &[Rgb; RING_LEDS]) -> Vec<[u8; 3]> {
    // 12 o'clock first, then the others the other way round.
    let [top, rest @ ..] = clockwise;
    iter::once(top)
        .chain(rest.iter().rev())
        .map(|led| [led.r, led.g, led.b])
        .collect()
}

// ANCHOR: ring
#[test]
fn the_knob_moves_the_lit_quarter_and_the_alarm_turns_it_red() -> Result<(), SimError> {
    let firmware =
        Firmware::build(Chip::S3, "ch12-leds-pwm-encoders", "ch12_status_ring")?;
    let mut sim = Sim::boot(&firmware, Board::Atech14)?;
    sim.run_until_console("ch12_status_ring: on the esp32s3", SOON)?;
    sim.run_for(Duration::from_millis(500))?;
    let first = ring(Page::Readings, Status::Normal, Lightness::FULL);
    assert_eq!(sim.leds()?, as_board_reports(&first));

    sim.turn_knob(2)?;
    sim.run_until_console("knob: +1 to network", SOON)?;
    sim.run_for(Duration::from_millis(50))?;
    let network = ring(Page::Network, Status::Normal, Lightness::FULL);
    assert_eq!(sim.leds()?, as_board_reports(&network));

    sim.run_until_console("status: alarm", Duration::from_secs(4))?;
    sim.run_for(Duration::from_millis(50))?;
    let alarm = ring(Page::Network, Status::Alarm, Lightness::FULL);
    assert_eq!(sim.leds()?, as_board_reports(&alarm));
    Ok(())
}
// ANCHOR_END: ring

// ANCHOR: script
#[test]
fn the_scripted_run_matches_its_golden_file() -> Result<(), SimError> {
    let firmware =
        Firmware::build(Chip::S3, "ch12-leds-pwm-encoders", "ch12_status_ring")?;
    let script = include_str!(
        "../../../firmware/ch12-leds-pwm-encoders/scripts/status_ring.txt"
    );
    let mut sim = Sim::builder(&firmware)
        .board(Board::Atech14)
        .script(script)
        .boot()?;
    sim.run_until_console("ch12_status_ring: done", Duration::from_secs(10))?;
    golden::check(
        &golden::firmware_file("ch12-leds-pwm-encoders", "ch12_status_ring", Chip::S3),
        &sim.program_lines(),
    )?;
    // Dimmed at 4 s and brightened at 6.5 s: the ring ends at full lightness.
    let last = ring(Page::Readings, Status::Normal, Lightness::FULL);
    assert_eq!(sim.leds()?, as_board_reports(&last));
    Ok(())
}
// ANCHOR_END: script

// ANCHOR: motor
#[test]
fn the_motor_runs_while_a_pattern_plays() -> Result<(), SimError> {
    let firmware =
        Firmware::build(Chip::S31, "ch12-leds-pwm-encoders", "ch12_haptics")?;
    let mut sim = Sim::boot(&firmware, Board::Mosaico)?;
    sim.run_until_console("ch12_haptics: on the esp32s31", SOON)?;
    // The board shows the motor as one indicator LED, dark while it is off.
    let off = vec![[0, 0, 0]];
    assert_eq!(sim.leds()?, off);

    sim.run_until_console("sampler: alarm raised", Duration::from_secs(5))?;
    // Three pulses of 400 ms, 200 ms apart: on at 100 ms, off at 500 ms.
    sim.run_for(Duration::from_millis(100))?;
    assert_ne!(sim.leds()?, off, "the first pulse");
    sim.run_for(Duration::from_millis(400))?;
    assert_eq!(sim.leds()?, off, "the first pause");
    sim.run_until_console("motor: AlarmRaised played in 1600 ms", SOON)?;
    assert_eq!(sim.leds()?, off, "after the pattern");
    Ok(())
}
// ANCHOR_END: motor
