//! Chapter 25's Lab Monitor on the lab board, on both chips: it starts, keeps
//! a scripted day in the lab, raises and clears its alarms on the panel, on
//! MQTT and (on the S3) on the speaker and the LED ring, takes a new limit
//! from the network, and rides out a router that goes away.

use std::error::Error;
use std::time::Duration;

use firmware_tests::golden_file;
use lab_board::{Conditions, Environment, LabBoard};
use lab_core::{Extras, Ring};
use sim_harness::{
    Air, Audio, Broker, Chip, Firmware, Frame, HttpFiles, Lan, Network, Sim, SimError,
    golden, paths,
};

/// 1 December 2026, 00:00:00 UTC: the network's clock at power-on.
const EPOCH: u64 = 1_796_083_200;

fn seconds(s: u64) -> Duration {
    Duration::from_secs(s)
}

// ANCHOR: lab_board
/// The lab board as the product has it on `chip`: on the S3 with the status
/// ring and the tilt sensor; the Mosaico as it comes.
fn lab_board(chip: Chip, environment: Environment) -> Result<LabBoard, Box<dyn Error>> {
    let board = LabBoard::new(chip)?.with_environment(environment);
    Ok(match chip {
        Chip::S3 => board.with_extras(Extras::LCD4B)?,
        Chip::S31 => board,
    })
}

/// The lab's network: the access point, a broker on port 1883 and an update
/// server on port 8080 that has nothing to offer yet.
fn lab_network(broker: &Broker) -> Air {
    let server = broker.clone();
    let files = HttpFiles::new();
    let lan = Lan::new()
        .serve(1883, move || Box::new(server.connect()))
        .serve(8080, move || files.peer());
    Air::new()
        .access_point("ssid=lab,psk=lab-pass-2026")
        .network(Network::Lan(lan))
        .epoch(EPOCH)
}
// ANCHOR_END: lab_board

/// Saves `frame` as the book's screen `name` when the golden files are being
/// blessed (`SIM_BLESS=1`), as Chapter 17's tests do.
fn bless_screen(frame: &Frame, name: &str, chip: Chip) -> Result<(), SimError> {
    if std::env::var_os(golden::BLESS_VAR).is_some() {
        let file = paths::repo_root()
            .join("book/images/screens")
            .join(format!("{name}-{chip}.png"));
        frame.save_png(file)?;
    }
    Ok(())
}

// ANCHOR: boot
#[test]
fn the_lab_monitor_starts_and_reports_on_both_chips() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let broker = Broker::new();
        let board = lab_board(chip, Environment::steady(Conditions::default()))?;
        // On the S3, the tilt sensor rides esp32sim's handling script: the
        // bench is picked up, tipped and set down again.
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .air(lab_network(&broker))
            .imu_motion(1)
            .boot()?;
        sim.run_until_console("mqtt: subscribed", seconds(10))?;
        sim.run_for(seconds(12))?;
        golden::check(
            &golden_file("ch25_lab_monitor_start", chip),
            &sim.program_lines(),
        )?;
        let report = broker
            .messages()
            .into_iter()
            .find(|message| message.topic == "lab/bench-3/readings")
            .map(|message| String::from_utf8_lossy(&message.payload).into_owned());
        let expected = r#""temperature":21.5,"humidity":45.0,"pressure":1013.24"#;
        assert!(
            report
                .as_deref()
                .is_some_and(|json| json.contains(expected)),
            "{chip}: {report:?}"
        );
        if chip == Chip::S3 {
            let lines = sim.program_lines();
            assert!(
                lines.iter().any(|line| line.starts_with("bench: tilted")),
                "{lines:#?}"
            );
        }
    }
    Ok(())
}
// ANCHOR_END: boot

// ANCHOR: day
/// A day in the lab, a second of emulated time for each of the program's
/// minutes: the air warms past the 30 °C limit between 15 s and 25 s, a
/// soldering station on the bench supply draws 650 mA from 34 s to 38 s,
/// and the air cools again from 40 s.
fn day() -> Environment {
    Environment::steady(Conditions::default())
        .hold_until(seconds(15))
        .then(seconds(25), |lab| Conditions { air: 31.5, ..lab })
        .hold_until(seconds(34))
        .then(seconds(34), |lab| Conditions {
            supply_milliamps: 650.0,
            ..lab
        })
        .hold_until(seconds(38))
        .then(seconds(38), |lab| Conditions {
            supply_milliamps: 120.0,
            ..lab
        })
        .hold_until(seconds(40))
        .then(seconds(45), |lab| Conditions { air: 24.0, ..lab })
}
// ANCHOR_END: day

/// The frequency of a clean tone: whole periods between its first and last
/// rising zero crossing, over the time between them (Chapter 13's test).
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

/// The time of sample `index` of `audio`, from the capture's start.
fn at(audio: &Audio, index: usize) -> Duration {
    let index = u64::try_from(index).expect("a short run");
    Duration::from_micros(index * 1_000_000 / u64::from(audio.rate_hz))
}

// ANCHOR: day_test
#[test]
fn a_day_in_the_lab_raises_and_clears_the_alarms() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let broker = Broker::new();
        let air = lab_network(&broker);
        let board = lab_board(chip, day())?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .air(air.clone())
            .boot()?;

        // The air passes the limit: the alarm is raised everywhere at once.
        sim.run_until_console("lab: alarm 1 raised", seconds(30))?;
        // The speaker's stream so far: silence, from its start.
        let silence = sim.audio().samples.len();
        sim.run_for(seconds(3))?;
        bless_screen(&sim.frame()?, "ch25-alarm", chip)?;
        if chip == Chip::S3 {
            assert_eq!(sim.leds()?, [Ring::Alarm.led(); 12], "the ring is red");
            let audio = sim.audio();
            let first = audio.samples.iter().position(|&s| s != 0);
            let start = at(&audio, first.expect("a chime"));
            let raised = at(&audio, silence);
            // The chime follows the line within the stream's queue, half a second.
            assert!(
                start >= raised && start - raised < Duration::from_millis(600),
                "{start:?} {raised:?}"
            );
            let high = audio.between(start, Duration::from_millis(150));
            let low = audio.between(
                start + Duration::from_millis(200),
                Duration::from_millis(150),
            );
            let (high, low) = (
                frequency(high, audio.rate_hz),
                frequency(low, audio.rate_hz),
            );
            assert!(
                high.abs_diff(880) <= 2 && low.abs_diff(660) <= 2,
                "{high} {low} Hz"
            );
        }

        // The lab's dashboard raises the limit over MQTT: the alarm clears.
        broker.publish("lab/bench-3/set/limit", b"33");
        sim.run_until_console("lab: alarm 1 cleared", seconds(5))?;

        // The supply's alarm comes and goes with the soldering station.
        sim.run_until_console("lab: alarm 2 cleared", seconds(15))?;

        // The router loses power. The radio notices when its beacons stop,
        // and the router comes back then.
        sim.clear_air()?;
        sim.run_until_console("link: lost the network", seconds(25))?;
        sim.set_air(&air)?;
        sim.run_until_console("mqtt: connected", seconds(20))?;
        sim.run_for(seconds(2))?;
        golden::check(
            &golden_file("ch25_lab_monitor_day", chip),
            &sim.program_lines(),
        )?;
        assert_eq!(
            broker.retained("lab/bench-3/settings"),
            Some(br#"{"limit":33.0,"armed":true}"#.to_vec()),
            "{chip}"
        );
        assert_eq!(
            broker.retained("lab/bench-3/status"),
            Some(b"online".to_vec()),
            "{chip}"
        );
        // Five reports: the one sent while the radio still thought it was
        // joined is lost (QoS 0); the next waits for the session to end, and
        // goes out after the rejoin.
        let reports = broker
            .messages()
            .iter()
            .filter(|message| message.topic == "lab/bench-3/readings")
            .count();
        assert_eq!(reports, 4, "{chip}");
        bless_screen(&sim.frame()?, "ch25-evening", chip)?;
        if chip == Chip::S3 {
            assert_eq!(sim.leds()?, [Ring::Calm.led(); 12], "the ring is green");
        }
    }
    Ok(())
}
// ANCHOR_END: day_test
