//! Chapter 23 on the emulated chips: updates served by a server inside the
//! test, installed and confirmed, rolled back when they crash on trial, refused
//! when damaged, and survived when the power goes off halfway; and on the S3,
//! a supervisor and the RTC watchdog recovering from three kinds of fault, and
//! a sensor node waking from deep sleep on its timer.

use std::fs;
use std::time::Duration;

use ch23_robust_logic::ImageCheck;
use sim_harness::{Air, Chip, Firmware, HttpFiles, Lan, Network, Sim, SimError};

/// 1 December 2026, 00:00:00 UTC: the network's clock at power-on.
const EPOCH: u64 = 1_796_083_200;

/// Where the update server keeps the image.
const PATH: &str = "/firmware/ch23-robust.bin";

/// Long enough for a download, a restart and a trial.
const PATIENCE: Duration = Duration::from_secs(30);

// ANCHOR: app_image
/// The application image inside a program's merged flash image: what a build
/// server would publish. It starts in `ota_0`, at 0x10000, and the image's
/// own layout says where it ends.
fn app_image(firmware: &Firmware) -> Vec<u8> {
    let merged = fs::read(&firmware.image).expect("fw.py wrote the image");
    let app = &merged[0x10000..];
    let checked = ImageCheck::check_prefix(app).expect("a whole image in ota_0");
    app[..checked.len as usize].to_vec()
}

/// The lab's network with an update server that serves `image`.
fn serving(image: &[u8]) -> (Air, HttpFiles) {
    let files = HttpFiles::new().file(PATH, "application/octet-stream", image);
    let server = files.clone();
    let lan = Lan::new().serve(8080, move || server.peer());
    let air = Air::new()
        .access_point("ssid=lab,psk=lab-pass-2026")
        .network(Network::Lan(lan))
        .epoch(EPOCH);
    (air, files)
}
// ANCHOR_END: app_image

/// Asserts that `lines` appear in the program's console in this order.
fn assert_in_order(sim: &Sim, lines: &[&str]) {
    let console = sim.program_lines();
    let mut rest = console.iter();
    for line in lines {
        assert!(
            rest.any(|printed| printed.starts_with(line)),
            "{}: {line:?} missing, or out of order, in\n{console:#?}",
            sim.chip()
        );
    }
}

// ANCHOR: confirmed
#[test]
fn an_update_is_installed_and_confirms_itself() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch23-robust", "ch23_ota")?;
        let update = app_image(&Firmware::build(chip, "ch23-robust", "ch23_ota_v2")?);
        let (air, files) = serving(&update);
        let mut sim = Sim::builder(&firmware).air(air.clone()).boot()?;
        sim.run_until_console("ota: done", PATIENCE)?;
        assert_in_order(
            &sim,
            &[
                "ota: ch23-robust 1.0.0 in Ota0: a confirmed image",
                "ota: ch23-robust 2.0.0 is newer: taking it",
                "ota: 2.0.0 written to Ota1",
                "ota: ch23-robust 2.0.0 in Ota1: a new image's first boot: on trial",
                "ota: self-test passed and online: 2.0.0 confirmed",
                "ota: no update: 2.0.0 is not newer",
            ],
        );
        assert_eq!(sim.reboots(), 1, "{chip}");
        let request = format!("GET {PATH} HTTP/1.1");
        assert_eq!(files.requests(), [request.clone(), request], "{chip}");

        // Confirmed for good: the next power-on starts 2.0.0 again.
        let flash = sim.power_off();
        let mut sim = Sim::builder(&firmware).flash(flash).air(air).boot()?;
        sim.run_until_console("ota: done", PATIENCE)?;
        assert_in_order(&sim, &["ota: ch23-robust 2.0.0 in Ota1: a confirmed image"]);
    }
    Ok(())
}
// ANCHOR_END: confirmed

// ANCHOR: rolled_back
#[test]
fn an_update_that_crashes_on_trial_is_rolled_back() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch23-robust", "ch23_ota")?;
        let broken =
            app_image(&Firmware::build(chip, "ch23-robust", "ch23_ota_broken")?);
        let (air, files) = serving(&broken);
        let mut sim = Sim::builder(&firmware).air(air).boot()?;
        sim.run_until_console("ota: done", PATIENCE)?;
        assert_in_order(
            &sim,
            &[
                "ota: 2.0.1 written to Ota1",
                "ota: ch23-robust 2.0.1 in Ota1: a new image's first boot: on trial",
                "panic: written down; restarting",
                "ota: ch23-robust 2.0.1 in Ota1: an image on trial did not confirm",
                "ota: ch23-robust 1.0.0 in Ota0: back on the previous image",
                "ota: 2.0.1 failed its trial; it will not be taken again",
                "ota: no update: 2.0.1 was installed before and rolled back",
            ],
        );
        // Installed, crashed, rolled back: three restarts.
        assert_eq!(sim.reboots(), 3, "{chip}");
        assert_eq!(files.requests().len(), 2, "{chip}");
    }
    Ok(())
}
// ANCHOR_END: rolled_back

// ANCHOR: refused
#[test]
fn damaged_and_foreign_images_are_refused() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch23-robust", "ch23_ota")?;
        let update = app_image(&Firmware::build(chip, "ch23-robust", "ch23_ota_v2")?);
        let other = match chip {
            Chip::S3 => Chip::S31,
            Chip::S31 => Chip::S3,
        };
        let foreign = app_image(&Firmware::build(other, "ch23-robust", "ch23_ota_v2")?);
        let mut flipped = update.clone();
        flipped[update.len() / 2] ^= 0x01;
        let short = update[..update.len() - 4096].to_vec();
        let cases = [
            (flipped, "ota: no update: refused: checksum"),
            (short, "ota: no update: refused: the image ended early"),
            (foreign, "ota: no update: it is for chip"),
        ];
        for (image, refusal) in cases {
            let (air, _) = serving(&image);
            let mut sim = Sim::builder(&firmware).air(air).boot()?;
            sim.run_until_console("ota: done", PATIENCE)?;
            assert_in_order(&sim, &[refusal]);
            assert_eq!(sim.reboots(), 0, "{chip}: {refusal}");
        }
    }
    Ok(())
}
// ANCHOR_END: refused

// ANCHOR: power_cut
#[test]
fn a_power_cut_during_the_download_keeps_the_old_firmware() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch23-robust", "ch23_ota")?;
        let update = app_image(&Firmware::build(chip, "ch23-robust", "ch23_ota_v2")?);
        let (air, _) = serving(&update);
        let mut sim = Sim::builder(&firmware).air(air.clone()).boot()?;
        sim.run_until_console("ota: 256 KiB written", PATIENCE)?;
        let flash = sim.power_off();

        // Half an image in ota_1, and the OTA data still selects ota_0.
        let mut sim = Sim::builder(&firmware).flash(flash).air(air).boot()?;
        sim.run_until_console("ota: done", PATIENCE)?;
        assert_in_order(
            &sim,
            &[
                "ota: ch23-robust 1.0.0 in Ota0: a confirmed image",
                "ota: 2.0.0 written to Ota1",
                "ota: self-test passed and online: 2.0.0 confirmed",
            ],
        );
    }
    Ok(())
}
// ANCHOR_END: power_cut

// ANCHOR: recovery
#[test]
fn the_watchdog_and_the_crash_record_lead_to_safe_mode() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch23-robust", "ch23_watchdog_recovery")?;
    let mut sim = Sim::builder(&firmware).boot()?;
    sim.run_until_console("recovery: done", PATIENCE)?;
    assert_in_order(
        &sim,
        &[
            "recovery: boot 1 after a PowerOn reset: the power came on",
            "supervisor: the sensors task has been silent",
            "recovery: boot 2 after a Watchdog reset: \
             the sensors task stopped reporting",
            "recovery: boot 3 after a Watchdog reset: the watchdog reset the chip; \
             the display task was the last to start a step",
            "recovery: boot 4 after a Software reset: the network task panicked",
            "recovery: 3 crashes in a row: safe mode",
        ],
    );
    assert_eq!(sim.reboots(), 3);
    Ok(())
}
// ANCHOR_END: recovery

// ANCHOR: deep_sleep
#[test]
fn deep_sleep_wakes_on_the_timer_once_a_minute() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch23-robust", "ch23_deep_sleep")?;
    let mut sim = Sim::builder(&firmware).boot()?;
    let wakes = [(1, "power-on"), (2, "timer"), (3, "timer")]
        .into_iter()
        .map(|(wake, by)| {
            let line = format!("sleep: wake {wake} ({by})");
            sim.run_until_console(&line, Duration::from_secs(70))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // A minute asleep between two wakes, plus the few milliseconds of a wake.
    for pair in wakes.windows(2) {
        let between = pair[1] - pair[0];
        assert!(
            (Duration::from_secs(60)..Duration::from_millis(60_100)).contains(&between),
            "{between:?} between two wakes"
        );
    }
    assert_eq!(sim.reboots(), 2);
    Ok(())
}
// ANCHOR_END: deep_sleep
