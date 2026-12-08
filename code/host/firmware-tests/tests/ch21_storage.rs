//! Chapter 21's storage on the emulated chips: settings that survive the power
//! going off, during a save too, an event log cut off while it fills, and a CSV
//! file on the S3's SD card that the computer reads back.

use std::time::Duration;

use ch21_storage_logic::csv;
use sim_harness::{Board, Chip, Firmware, SdCard, Sim, SimError};

/// What the configuration page leaves: the alarm raised to 35 C, the slider at 40 %.
const SAVED: &str = "settings: found Version(2): alarm 10.00 to 35.00 C, report every 10 s, brightness 40 %";
/// What a first boot finds: nothing stored, the defaults.
const NOTHING: &str = "settings: found Nothing: alarm 10.00 to 30.00 C, report every 10 s, brightness 80 %";

// ANCHOR: power_cycle
#[test]
fn settings_survive_the_power_going_off() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch21-storage", "ch21_settings")?;
        let mut sim = Sim::boot(&firmware, Board::None)?;
        sim.run_until_console("settings: saved", Duration::from_secs(5))?;
        let flash = sim.power_off();

        let mut sim = Sim::builder(&firmware).flash(flash).boot()?;
        sim.run_until_console("settings: done", Duration::from_secs(5))?;
        let console = sim.program_lines();
        assert!(
            console.contains(&"settings: boot 2, after PowerOn".to_owned()),
            "{chip}: the boot counter survived: {console:?}"
        );
        assert!(
            console.contains(&SAVED.to_owned()),
            "{chip}: the settings survived: {console:?}"
        );
    }
    Ok(())
}
// ANCHOR_END: power_cycle

// ANCHOR: cut_during_save
/// The power goes off at moments around the save, 4 microseconds apart, from the
/// reset that follows it back to before it began (a save takes 20 to 30 us in
/// esp32sim). Each time, the next boot finds the settings from before the save
/// or from after it, and nothing to repair.
#[test]
fn a_power_cut_during_a_save_keeps_the_old_settings_or_the_new() -> Result<(), SimError>
{
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch21-storage", "ch21_settings")?;
        let mut sim = Sim::boot(&firmware, Board::None)?;
        let reset =
            sim.run_until_console("settings: resetting", Duration::from_secs(5))?;

        let (mut old, mut new) = (0, 0);
        for step in 0..18 {
            let cut = reset - Duration::from_micros(4 * step);
            let mut sim = Sim::boot(&firmware, Board::None)?;
            sim.run_for(cut)?;
            let flash = sim.power_off();

            let mut sim = Sim::builder(&firmware).flash(flash).boot()?;
            sim.run_until_console("settings: done", Duration::from_secs(5))?;
            let console = sim.program_lines();
            match console.get(1).map(String::as_str) {
                Some(SAVED) => new += 1,
                Some(NOTHING) => old += 1,
                other => panic!("{chip}: cut at {cut:?}, found {other:?}"),
            }
            assert!(
                !console.iter().any(|line| line.contains("out of range")),
                "{chip}: cut at {cut:?}, nothing to repair: {console:?}"
            );
        }
        // Some cuts fell before the save was done, some after.
        assert!(old > 0 && new > 0, "{chip}: {old} old, {new} new");
    }
    Ok(())
}
// ANCHOR_END: cut_during_save

// ANCHOR: cut_log
/// The power goes off while the second boot fills the log. The third boot reads
/// every event that was written, in order, and none of them is damaged.
#[test]
fn a_power_cut_while_the_log_fills_damages_no_event() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch21-storage", "ch21_event_log")?;
        for fill_ms in [50, 333] {
            let mut sim = Sim::boot(&firmware, Board::None)?;
            let filling =
                sim.run_until_console("log: 6 events", Duration::from_secs(5))?;
            sim.run_for(filling + Duration::from_millis(fill_ms) - sim.now())?;
            let flash = sim.power_off();

            let mut sim = Sim::builder(&firmware).flash(flash).boot()?;
            sim.run_until_console("unreadable", Duration::from_secs(10))?;
            let console = sim.program_lines();
            let count = console
                .iter()
                .rev()
                .find(|line| line.ends_with("unreadable"))
                .map_or("", String::as_str);
            assert!(
                count.ends_with(", 0 unreadable"),
                "{chip}: cut {fill_ms} ms into the fill: {count}"
            );
            let events: Vec<_> = console
                .iter()
                .filter(|line| line.starts_with("log: boot "))
                .collect();
            assert!(events.len() > 7, "{chip}: some of the fill was kept");
            assert_eq!(
                events.last().map(|line| line.as_str()),
                Some("log: boot 3 at 0.00 s: boot (PowerOn)"),
                "{chip}: the third boot is the newest event"
            );
            let uptimes: Vec<f64> = events
                .iter()
                .filter(|line| line.starts_with("log: boot 2 "))
                .filter_map(|line| line.split(' ').nth(4))
                .filter_map(|seconds| seconds.parse().ok())
                .collect();
            assert!(
                uptimes.windows(2).all(|pair| pair[0] <= pair[1]),
                "{chip}: the second boot's events are in order"
            );
        }
    }
    Ok(())
}
// ANCHOR_END: cut_log

// ANCHOR: sd
#[test]
fn readings_on_the_sd_card_can_be_read_on_a_computer() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch21-storage", "ch21_sd_log")?;
    let blank = lab_card::format(32).map_err(|e| SimError::Setup(e.to_string()))?;
    let card = SdCard::new(blank);
    let mut sim = Sim::builder(&firmware).sd_card(&card).boot()?;
    sim.run_until_console("sd: done", Duration::from_secs(15))?;

    let file = lab_card::read(&card.image(), "READINGS.CSV")
        .map_err(|e| SimError::Setup(e.to_string()))?;
    let text = String::from_utf8(file).expect("the file is text");
    let mut lines = text.lines();
    assert_eq!(lines.next(), csv::HEADER.lines().next());
    let rows: Vec<Vec<&str>> = lines.map(|line| line.split(',').collect()).collect();
    assert_eq!(rows.len(), 10, "ten readings: {text}");
    for (n, row) in rows.iter().enumerate() {
        let n = u16::try_from(n).unwrap();
        let celsius = f64::from(2150 + 5 * n) / 100.0;
        let humidity = f64::from(4520 - 20 * n) / 100.0;
        assert_eq!(row[1], format!("{celsius:.2}"));
        assert_eq!(row[2], format!("{humidity:.2}"));
    }
    Ok(())
}
// ANCHOR_END: sd
