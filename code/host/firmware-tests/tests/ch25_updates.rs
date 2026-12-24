//! Chapter 25's updates on both chips: a new version installed, put on trial
//! and confirmed; a broken one rolled back; and the power cut at moments all
//! around the activation, after which every boot starts the old version or
//! the new one on trial, thanks to the marker.

use std::error::Error;
use std::fs;
use std::time::Duration;

use ch23_robust_logic::ImageCheck;
use firmware_tests::assert_in_order;
use lab_board::{Conditions, Environment, LabBoard};
use lab_core::Extras;
use sim_harness::{
    Air, Broker, Chip, Firmware, FlashImage, HttpFiles, Lan, Network, Sim,
};

/// 1 December 2026, 00:00:00 UTC: the network's clock at power-on.
const EPOCH: u64 = 1_796_083_200;

/// Where the update server keeps the image (`lab-monitor`'s settings).
const PATH: &str = "/firmware/lab-monitor.bin";

fn seconds(s: u64) -> Duration {
    Duration::from_secs(s)
}

/// The application image inside a program's merged flash image, as Chapter
/// 23's tests take it: what a build server would publish.
fn app_image(firmware: &Firmware) -> Vec<u8> {
    let merged = fs::read(&firmware.image).expect("fw.py wrote the image");
    let app = &merged[0x10000..];
    let checked = ImageCheck::check_prefix(app).expect("a whole image in ota_0");
    let len = usize::try_from(checked.len).expect("a 32-bit length");
    app[..len].to_vec()
}

/// The lab's network with an update server that serves `image`, and a broker.
fn serving(image: &[u8]) -> (Air, HttpFiles) {
    let files = HttpFiles::new().file(PATH, "application/octet-stream", image);
    let server = files.clone();
    let broker = Broker::new();
    let lan = Lan::new()
        .serve(8080, move || server.peer())
        .serve(1883, move || Box::new(broker.connect()));
    let air = Air::new()
        .access_point("ssid=lab,psk=lab-pass-2026")
        .network(Network::Lan(lan))
        .epoch(EPOCH);
    (air, files)
}

/// The product's board on `chip`, in a quiet lab.
fn lab_board(chip: Chip) -> Result<LabBoard, Box<dyn Error>> {
    let board = LabBoard::new(chip)?
        .with_environment(Environment::steady(Conditions::default()));
    Ok(match chip {
        Chip::S3 => board.with_extras(Extras::LCD4B)?,
        Chip::S31 => board,
    })
}

/// Boots `firmware` on the lab board, from `flash` if given.
fn boot(
    firmware: &Firmware,
    air: &Air,
    flash: Option<FlashImage>,
) -> Result<Sim, Box<dyn Error>> {
    let board = lab_board(firmware.chip)?;
    let builder = Sim::builder(firmware)
        .board(board.base())
        .board_model(board)
        .air(air.clone());
    Ok(match flash {
        Some(flash) => builder.flash(flash),
        None => builder,
    }
    .boot()?)
}

// ANCHOR: update
#[test]
fn an_update_is_confirmed_and_a_broken_one_rolled_back() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let v2 = app_image(&Firmware::build(chip, "lab-monitor", "lab_monitor_v2")?);
        let broken =
            app_image(&Firmware::build(chip, "lab-monitor", "lab_monitor_broken")?);

        // 1.1.0 arrives, restarts the device, goes on trial and confirms
        // itself once it is online and its sensors have started.
        let (air, _) = serving(&v2);
        let mut sim = boot(&firmware, &air, None)?;
        sim.run_until_console("ota: online, sensors started", seconds(40))?;
        sim.run_until_console("is not newer", seconds(10))?;
        assert_in_order(
            &sim,
            &[
                "ota: lab-monitor 1.0.0 in Ota0: a confirmed image",
                "ota: lab-monitor 1.1.0 is newer: taking it",
                "ota: 1.1.0 written to Ota1",
                "ota: Ota1 selected; restarting",
                "ota: lab-monitor 1.1.0 in Ota1: a new image's first boot: on trial",
                "ota: online, sensors started: 1.1.0 confirmed",
                "ota: no update: 1.1.0 is not newer",
            ],
        );
        assert_eq!(sim.reboots(), 1, "{chip}");

        // 1.1.1 fails its self-test: the device goes back to 1.1.0 and
        // refuses 1.1.1 from then on.
        let (air, files) = serving(&broken);
        let mut sim = boot(&firmware, &air, Some(sim.power_off()))?;
        sim.run_until_console("was installed before and rolled back", seconds(40))?;
        assert_in_order(
            &sim,
            &[
                "ota: lab-monitor 1.1.0 in Ota1: a confirmed image",
                "ota: 1.1.1 written to Ota0",
                "ota: Ota0 selected; restarting",
                "ota: lab-monitor 1.1.1 in Ota0: a new image's first boot: on trial",
                "panicked at lab-monitor/src/bin/lab_monitor_broken.rs",
                "index out of bounds: the len is 3 but the index is 3",
                "panic: written down; restarting",
                "ota: lab-monitor 1.1.1 in Ota0: an image on trial did not confirm",
                "ota: lab-monitor 1.1.0 in Ota1: back on the previous image",
                "ota: 1.1.1 failed its trial; it will not be taken again",
                "ota: no update: 1.1.1 was installed before and rolled back",
            ],
        );
        assert_eq!(files.requests().len(), 2, "{chip}");
        // The S3 keeps its crash record through the reset; the emulated S31
        // clears its RTC memory (Trial T8).
        if chip == Chip::S3 {
            assert_in_order(&sim, &["start: 3 after a Software reset: a panic"]);
        }
    }
    Ok(())
}
// ANCHOR_END: update

// ANCHOR: moment
/// Where the update's two partitions are in the flash: the marker's sector,
/// and the second entry of the OTA data, which the first update writes.
const MARKER: usize = 0x62_0000;
const SECOND_ENTRY: usize = 0xe000;
/// An entry's sequence number, then its state 24 bytes on; `New` is 0.
const SELECTED_SEQ: u32 = 2;
const NEW: u32 = 0;

/// How far the update had got when the power went off, read from the flash
/// the cut left behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Moment {
    /// No marker yet: the image is still being checked.
    Before,
    /// The marker is written; the OTA data still selects the old slot: the
    /// new slot's entry is not written yet, or is erased for a moment to be
    /// written again.
    Marked,
    /// The OTA data selects the new slot, whose state is not written yet:
    /// the window the marker closes.
    Window,
    /// The new slot is selected, and `New`.
    Activated,
}

impl Moment {
    const ALL: [Self; 4] = [Self::Before, Self::Marked, Self::Window, Self::Activated];

    fn of(flash: &FlashImage) -> Self {
        let word = |at: usize| {
            flash
                .get(at..at + 4)
                .and_then(|bytes| bytes.try_into().ok())
                .map_or(u32::MAX, u32::from_le_bytes)
        };
        let marked = flash.get(MARKER..MARKER + 4) == Some(b"LMup".as_slice());
        match (marked, word(SECOND_ENTRY), word(SECOND_ENTRY + 24)) {
            (false, ..) => Self::Before,
            (true, SELECTED_SEQ, NEW) => Self::Activated,
            (true, SELECTED_SEQ, _) => Self::Window,
            (true, ..) => Self::Marked,
        }
    }

    /// The first line of the next boot about the slots: the old version as
    /// it was, or the new one on trial.
    fn next_boot(self) -> &'static str {
        match self {
            Self::Before | Self::Marked => {
                "ota: lab-monitor 1.0.0 in Ota0: a confirmed image"
            }
            Self::Window | Self::Activated => {
                "ota: lab-monitor 1.1.0 in Ota1: a new image's first boot: on trial"
            }
        }
    }
}
// ANCHOR_END: moment

/// The flash as a cut `at` this long after power-on leaves it.
fn cut(
    firmware: &Firmware,
    air: &Air,
    at: Duration,
) -> Result<FlashImage, Box<dyn Error>> {
    let mut sim = boot(firmware, air, None)?;
    sim.run_for(at)?;
    Ok(sim.power_off())
}

/// The first cut between `early` and `late`, to the microsecond, whose flash
/// `has` what is looked for: a bisection, since each probe is a run from
/// power-on. It needs a span in which the answer changes once, from no to yes.
fn first_cut(
    firmware: &Firmware,
    air: &Air,
    (mut early, mut late): (Duration, Duration),
    has: impl Fn(Moment) -> bool,
) -> Result<Duration, Box<dyn Error>> {
    while late - early > Duration::from_micros(1) {
        let middle = early + (late - early) / 2;
        if has(Moment::of(&cut(firmware, air, middle)?)) {
            late = middle;
        } else {
            early = middle;
        }
    }
    Ok(late)
}

// ANCHOR: power_cut
#[test]
fn a_power_cut_around_the_activation_starts_the_old_version_or_the_new_on_trial()
-> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let v2 = app_image(&Firmware::build(chip, "lab-monitor", "lab_monitor_v2")?);
        let (air, _) = serving(&v2);
        // After a cut, a server with nothing newer than 1.0.0: each boot shows
        // what the cut left, and installs nothing over it.
        let (quiet, _) = serving(&app_image(&firmware));

        // One run finds the activation: around the line that says the image
        // was read back, which reaches the console just before or just after
        // the marker is written, and before the restart.
        let mut sim = boot(&firmware, &air, None)?;
        let read_back = sim.run_until_console("read back", seconds(60))?;
        let restart = sim.run_until_console("selected; restarting", seconds(5))?;
        let before = read_back - Duration::from_millis(10);
        let untouched = Moment::of(&cut(&firmware, &air, before)?);
        assert_eq!(untouched, Moment::Before, "{chip}");

        // The marker and the state `New` land once and stay: a bisection
        // finds each to the microsecond.
        let marked =
            first_cut(&firmware, &air, (before, restart), |m| m >= Moment::Marked)?;
        let activated = first_cut(&firmware, &air, (marked, restart), |m| {
            m == Moment::Activated
        })?;

        // The window does not stay: the state's write erases the entry first,
        // which reads as `Marked` again. Cuts 8 µs apart, back from the state,
        // find one inside the window; two more bisections find where the
        // sequence number opens it and where the erase closes it.
        let micros = Duration::from_micros;
        let mut inside = activated;
        loop {
            inside -= micros(8);
            assert!(inside > marked, "{chip}: no window before {activated:?}");
            if Moment::of(&cut(&firmware, &air, inside)?) == Moment::Window {
                break;
            }
        }
        let opens =
            first_cut(&firmware, &air, (marked, inside), |m| m >= Moment::Window)?;
        let erased = first_cut(&firmware, &air, (inside, activated), |m| {
            m != Moment::Window
        })?;
        let firsts = [marked, opens, erased, activated];
        eprintln!(
            "{chip}: read back {read_back:?}, writes land at {firsts:?}, restart {restart:?}"
        );

        // Cuts on each side of each change, and through the window.
        let mut cuts = vec![before, read_back, restart];
        for first in firsts {
            cuts.extend([first - micros(1), first]);
        }
        let step = ((erased - opens) / 4).max(micros(1));
        cuts.extend((1..4).map(|i| opens + step * i).filter(|&at| at < erased));
        cuts.sort();
        cuts.dedup();

        let mut seen = Vec::new();
        for at in cuts {
            let flash = cut(&firmware, &air, at)?;
            let moment = Moment::of(&flash);
            let mut sim = boot(&firmware, &quiet, Some(flash))?;
            sim.run_until_console("ota: no update", seconds(30))?;
            eprintln!("{chip}: cut at {at:?}: {moment:?}");
            assert_in_order(&sim, &[moment.next_boot()]);
            if moment >= Moment::Window {
                assert_in_order(
                    &sim,
                    &["ota: online, sensors started: 1.1.0 confirmed"],
                );
            }
            seen.push(moment);
        }
        // Every moment was cut into, the window too.
        for moment in Moment::ALL {
            assert!(
                seen.contains(&moment),
                "{chip}: no cut at {moment:?}: {seen:?}"
            );
        }
    }
    Ok(())
}
// ANCHOR_END: power_cut
