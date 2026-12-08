//! Chapter 13's programs on the S3's `atech14` board: the supply logger with voltages
//! a test sets, the alarm tone checked in the samples the amplifier received, and the
//! sound-level meter fed by a microphone the test plays into.

use std::time::Duration;

use ch13_adc_i2s_logic::{Level, Oscillator};
use firmware_tests::SOON;
use sim_harness::{Board, Chip, Firmware, Sim, SimError};

/// The frequency of a clean tone: whole periods between its first and last rising
/// zero crossing, over the time between them.
fn frequency(samples: &[i16], rate_hz: u32) -> u32 {
    let rising: Vec<usize> = samples
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0 && pair[1] >= 0)
        .map(|(i, _)| i)
        .collect();
    let (Some(first), Some(last)) = (rising.first(), rising.last()) else {
        return 0;
    };
    let periods = u64::try_from(rising.len() - 1).expect("a short tone");
    let span = u64::try_from(last - first).expect("a short tone").max(1);
    u32::try_from((periods * u64::from(rate_hz) + span / 2) / span).expect("audible")
}

// ANCHOR: supply
#[test]
fn the_logger_follows_the_voltage_a_test_sets() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch13-adc-i2s", "ch13_adc_logger")?;
    let mut sim = Sim::boot(&firmware, Board::Atech14)?;
    // 2 V on the pad is 12 V at the divider's top.
    sim.set_voltage(3, 2.0)?;
    sim.run_until_console("ch13_adc_logger: on the esp32s3", SOON)?;
    sim.run_until_console("ms: supply 12.0", SOON)?;

    // The supply sags to 10.8 V: the average follows within a report or two.
    sim.set_voltage(3, 1.8)?;
    sim.run_until_console("ms: supply low", SOON)?;
    sim.run_until_console("ms: supply 10.8", SOON)?;
    Ok(())
}
// ANCHOR_END: supply

// ANCHOR: tone
#[test]
fn the_alarm_sounds_a_falling_pair_and_silence_comes_before_it() -> Result<(), SimError>
{
    let firmware = Firmware::build(Chip::S3, "ch13-adc-i2s", "ch13_alarm_tone")?;
    let mut sim = Sim::boot(&firmware, Board::Atech14)?;
    sim.run_until_console("ch13_alarm_tone: done", Duration::from_secs(10))?;
    let audio = sim.audio();
    assert_eq!(audio.rate_hz, 16_000);

    // Silence until the alarm, which the heater raises at 3.4 s.
    let before = audio.between(Duration::ZERO, Duration::from_millis(3_400));
    assert!(before.iter().all(|&sample| sample == 0), "silence first");

    // The first tone starts once the stream's queue has drained into the amplifier.
    let start = audio.samples.iter().position(|&s| s != 0).expect("a chime");
    let start = Duration::from_micros(
        u64::try_from(start).expect("a short run") * 1_000_000 / 16_000,
    );
    let high = audio.between(start, Duration::from_millis(150));
    let low = audio.between(
        start + Duration::from_millis(200),
        Duration::from_millis(150),
    );
    assert!(frequency(high, 16_000).abs_diff(880) <= 2, "the high note");
    assert!(frequency(low, 16_000).abs_diff(660) <= 2, "the low note");
    let peak = Level::of(high).map(|level| level.peak);
    assert!(peak.is_some_and(|p| (8100..=8192).contains(&p)), "{peak:?}");
    Ok(())
}
// ANCHOR_END: tone

// ANCHOR: meter
#[test]
fn the_meter_reports_six_decibels_more_for_twice_the_amplitude() -> Result<(), SimError>
{
    let firmware = Firmware::build(Chip::S3, "ch13-adc-i2s", "ch13_sound_level")?;
    let mut sim = Sim::boot(&firmware, Board::Atech14)?;
    // 600 ms of a 1 kHz tone at a quarter of full scale, then 600 ms at half. The
    // microphone queue waits for the receiver to start.
    let tone = |amplitude: i32| {
        Oscillator::new(1000, 16_000)
            .expect("a valid tone")
            .take(9_600)
            .map(move |s| {
                let s =
                    i16::try_from(i32::from(s) * amplitude / 32767).expect("in range");
                [s, s]
            })
    };
    let frames: Vec<[i16; 2]> = tone(8192).chain(tone(16384)).collect();
    assert_eq!(sim.push_microphone(1, &frames)?, frames.len());

    sim.run_until_console("ch13_sound_level: done", Duration::from_secs(3))?;
    let lines = sim.program_lines();
    let levels: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.split_once("ms: "))
        .map(|(_, level)| level)
        .collect();
    assert_eq!(levels.len(), 12);
    assert!(
        levels[..6].iter().all(|l| l.starts_with("-15.1 dBFS")),
        "{levels:?}"
    );
    assert!(
        levels[6..].iter().all(|l| l.starts_with("-9.0 dBFS")),
        "{levels:?}"
    );
    Ok(())
}
// ANCHOR_END: meter
