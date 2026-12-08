//! Chapter 25's Lab Monitor on the lab board, on both chips: it starts, keeps
//! a scripted day in the lab, raises and clears its alarms on the panel, on
//! MQTT and (on the S3) on the speaker and the LED ring, takes a new limit
//! from the network, and rides out a router that goes away; and its
//! configuration page changes a setting as MQTT and the panel do.

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::time::Duration;

use ch19_protocols_logic::websocket::{Header, Opcode, accept_key};
use firmware_tests::golden_file;
use lab_board::{Conditions, Environment, LabBoard};
use lab_core::{Extras, Ring};
use sim_harness::{
    Air, Audio, Broker, Chip, Firmware, Frame, HttpFiles, HttpRequest, Lan, Network,
    Peer, Sim, SimError, golden, paths,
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
    lab_air(&lab_lan(broker))
}

/// The lab's wired side, which a test also uses to dial the device.
fn lab_lan(broker: &Broker) -> Lan {
    let server = broker.clone();
    let files = HttpFiles::new();
    Lan::new()
        .serve(1883, move || Box::new(server.connect()))
        .serve(8080, move || files.peer())
}

/// The access point, with `lan` behind it.
fn lab_air(lan: &Lan) -> Air {
    Air::new()
        .access_point("ssid=lab,psk=lab-pass-2026")
        .network(Network::Lan(lan.clone()))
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
        // On the S3, the tilt sensor rides esp32sim's handling script, which
        // holds the board upright, then swings and turns it: never level.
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

/// The key a WebSocket client sends, from RFC 6455's example.
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// The page's live view as a browser opens it: the upgrade, then the text
/// messages, kept. Chapter 19's viewer also closes; this one only watches.
#[derive(Clone, Default)]
struct Viewer {
    state: Rc<RefCell<Watched>>,
}

#[derive(Default)]
struct Watched {
    asked: bool,
    received: Vec<u8>,
    /// The handshake's status and `Sec-WebSocket-Accept`.
    upgraded: Option<(u16, String)>,
    messages: Vec<String>,
}

impl Watched {
    fn read_head(&mut self) {
        let Some(end) = self.received.windows(4).position(|w| w == b"\r\n\r\n") else {
            return;
        };
        let head = String::from_utf8_lossy(&self.received[..end]).into_owned();
        self.received.drain(..end + 4);
        let status = head.split(' ').nth(1).and_then(|code| code.parse().ok());
        let accept = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-accept"))
            .map(|(_, value)| value.trim().to_owned());
        self.upgraded = Some((status.unwrap_or(0), accept.unwrap_or_default()));
    }

    fn read_frames(&mut self) {
        while let Ok(Some((header, at))) = Header::decode(&self.received) {
            let end = at + usize::try_from(header.len).expect("a short frame");
            if self.received.len() < end {
                return;
            }
            let payload: Vec<u8> = self.received.drain(..end).skip(at).collect();
            if header.opcode == Opcode::Text {
                self.messages.push(String::from_utf8_lossy(&payload).into());
            }
        }
    }
}

impl Peer for Viewer {
    fn receive(&mut self, data: &[u8]) {
        let mut state = self.state.borrow_mut();
        state.received.extend_from_slice(data);
        if state.upgraded.is_none() {
            state.read_head();
        }
        if state.upgraded.is_some() {
            state.read_frames();
        }
    }

    fn take(&mut self) -> Vec<u8> {
        let mut state = self.state.borrow_mut();
        if std::mem::replace(&mut state.asked, true) {
            return Vec::new();
        }
        format!(
            "GET /live HTTP/1.1\r\nHost: lab-monitor\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: {KEY}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        )
        .into_bytes()
    }

    fn closed(&self) -> bool {
        false
    }
}

// ANCHOR: page
#[test]
fn the_page_changes_the_settings_on_both_chips() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let broker = Broker::new();
        let lan = lab_lan(&broker);
        let board = lab_board(chip, Environment::steady(Conditions::default()))?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .air(lab_air(&lan))
            .boot()?;
        sim.run_until_console("mqtt: subscribed", seconds(10))?;

        // The page, then its form as a browser posts it: a new limit, and
        // the alarms' box unticked.
        let (page, form) = (
            HttpRequest::get("/"),
            HttpRequest::post_form("/settings", "limit=26.5"),
        );
        lan.dial(80, page.clone());
        lan.dial(80, form.clone());
        sim.run_for(seconds(1))?;
        // The settings as the page reads them back, and the live view.
        let (settings, viewer) = (HttpRequest::get("/api/settings"), Viewer::default());
        lan.dial(80, settings.clone());
        lan.dial(80, viewer.clone());
        sim.run_for(seconds(3))?;
        golden::check(
            &golden_file("ch25_lab_monitor_page", chip),
            &sim.program_lines(),
        )?;

        let page = page.response().expect("the page");
        assert_eq!(page.status, 200, "{chip}");
        assert!(
            page.text()
                .contains(r#"<form method="post" action="/settings">"#)
        );
        let form = form.response().expect("the form's answer");
        assert_eq!((form.status, form.header("location")), (303, Some("/")));
        let settings = settings.response().expect("the settings");
        assert_eq!(settings.text(), r#"{"limit":26.5,"armed":false}"#, "{chip}");
        // MQTT announces what the page changed.
        assert_eq!(
            broker.retained("lab/bench-3/settings"),
            Some(br#"{"limit":26.5,"armed":false}"#.to_vec()),
            "{chip}"
        );
        let watched = viewer.state.borrow();
        let (status, accept) = watched.upgraded.clone().expect("an upgrade");
        assert_eq!((status, accept.as_bytes()), (101, &accept_key(KEY)[..]));
        assert!(
            watched.messages.len() >= 2,
            "{chip}: {:?}",
            watched.messages
        );
        assert!(watched.messages[0].contains(r#""temperature":21.5"#));

        // The new limit is in the flash: the next power-on starts with it.
        let flash = sim.power_off();
        let board = lab_board(chip, Environment::steady(Conditions::default()))?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .air(lab_network(&Broker::new()))
            .flash(flash)
            .boot()?;
        sim.run_until_console("settings: ", seconds(5))?;
        let lines = sim.program_lines();
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("settings: alarm 10.00 to 26.50 C")),
            "{chip}: {lines:#?}"
        );
    }
    Ok(())
}
// ANCHOR_END: page
