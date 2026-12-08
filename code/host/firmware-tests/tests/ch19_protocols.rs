//! Chapter 19's protocols on both chips, against servers and clients inside the
//! test: the lab's profile over HTTP and HTTPS, certificates refused, MQTT
//! telemetry through a broker that loses a message, and the configuration page
//! with its WebSocket.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ch19_protocols_logic::Report;
use ch19_protocols_logic::websocket::{Header, Opcode, accept_key, apply_mask};
use sim_harness::{
    Air, Broker, Chip, Firmware, HttpFiles, HttpRequest, Lan, Message, Network, Peer,
    Sim, SimError, TlsServer,
};

/// 1 December 2026, 00:00:00 UTC: the network's clock at power-on.
const EPOCH: u64 = 1_796_083_200;

/// The lab's server's certificate for `localhost`, signed by the lab's CA, and
/// an impostor's, signed by another CA (`cargo run -p lab-certs`).
const LOCALHOST: &[u8] = include_bytes!("../../certs/localhost.der");
const LOCALHOST_KEY: &[u8] = include_bytes!("../../certs/localhost-key.der");
const IMPOSTOR: &[u8] = include_bytes!("../../certs/impostor.der");
const IMPOSTOR_KEY: &[u8] = include_bytes!("../../certs/impostor-key.der");

const PROFILE: &[u8] =
    br#"{"name":"Bench 3","timezone":"Europe/Berlin","utc_offset_minutes":60}"#;

// ANCHOR: lab_server
/// The lab's server inside the test: the profile over HTTP on 8080, and the
/// same files through TLS on 8443.
fn lab_server(tls: &TlsServer) -> (Lan, HttpFiles) {
    let files = HttpFiles::new().file("/profile.json", "application/json", PROFILE);
    let (plain, wrapped, tls) = (files.clone(), files.clone(), tls.clone());
    let lan = Lan::new()
        .serve(8080, move || plain.peer())
        .serve(8443, move || tls.wrap(wrapped.peer()));
    (lan, files)
}

/// The lab's access point with `lan` behind it, its clock at `epoch`.
fn air(lan: &Lan, epoch: u64) -> Air {
    Air::new()
        .access_point("ssid=lab,psk=lab-pass-2026")
        .network(Network::Lan(lan.clone()))
        .epoch(epoch)
}
// ANCHOR_END: lab_server

// ANCHOR: fetch
#[test]
fn the_profile_arrives_over_http_and_https() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch19-protocols", "ch19_fetch")?;
        let tls = TlsServer::new(LOCALHOST, LOCALHOST_KEY)?;
        let (lan, files) = lab_server(&tls);
        let mut sim = Sim::builder(&firmware).air(air(&lan, EPOCH)).boot()?;
        sim.run_until_console("fetch: done", Duration::from_secs(20))?;

        let console = sim.program_lines();
        for how in ["over HTTP", "over HTTPS"] {
            let line = format!("fetch: {how}: Bench 3 in Europe/Berlin, UTC+60 min");
            assert!(console.contains(&line), "{chip}: {how}\n{console:#?}");
        }
        assert_eq!(
            files.requests(),
            ["GET /profile.json HTTP/1.1"; 2],
            "{chip}"
        );
        assert_eq!(
            tls.log(),
            ["handshake: TLSv1_3, Some(TLS13_AES_128_GCM_SHA256)"],
            "{chip}"
        );
    }
    Ok(())
}
// ANCHOR_END: fetch

// ANCHOR: refused
#[test]
fn an_impostor_and_an_expired_certificate_are_refused() -> Result<(), SimError> {
    // 1 June 2031: the lab's certificate expired on 1 January.
    const LATER: u64 = 1_938_124_800;
    for chip in Chip::ALL {
        for (what, certificate, key, epoch) in [
            ("an impostor", IMPOSTOR, IMPOSTOR_KEY, EPOCH),
            ("an expired certificate", LOCALHOST, LOCALHOST_KEY, LATER),
        ] {
            let firmware = Firmware::build(chip, "ch19-protocols", "ch19_fetch")?;
            let tls = TlsServer::new(certificate, key)?;
            let (lan, files) = lab_server(&tls);
            let mut sim = Sim::builder(&firmware).air(air(&lan, epoch)).boot()?;
            sim.run_until_console("fetch: done", Duration::from_secs(20))?;
            // Long enough for the reset to reach the server.
            sim.run_for(Duration::from_millis(100))?;

            let console = sim.program_lines();
            let refused =
                "fetch: https://localhost/profile.json: TLS: InvalidCertificate";
            assert!(console.iter().any(|line| line == refused), "{chip}: {what}");
            // Only the plain request reached the files: the device closed the
            // TLS connection in the handshake, without an alert.
            assert_eq!(files.requests(), ["GET /profile.json HTTP/1.1"], "{chip}");
            assert_eq!(tls.log(), ["ended during the handshake"], "{chip}: {what}");
        }
    }
    Ok(())
}
// ANCHOR_END: refused

/// The device's topics in the broker.
const READINGS: &str = "lab/bench-3/readings";
const STATUS: &str = "lab/bench-3/status";
const SETTINGS: &str = "lab/bench-3/settings";

/// The payloads of the messages on `topic`, as text.
fn payloads(messages: &[Message], topic: &str) -> Vec<String> {
    messages
        .iter()
        .filter(|message| message.topic == topic)
        .map(|message| String::from_utf8_lossy(&message.payload).into_owned())
        .collect()
}

// ANCHOR: mqtt
#[test]
fn every_reading_arrives_once_a_lost_one_is_sent_again() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch19-protocols", "ch19_mqtt_telemetry")?;
        let broker = Broker::new();
        let server = broker.clone();
        let lan = Lan::new().serve(1883, move || Box::new(server.connect()));
        let mut sim = Sim::builder(&firmware).air(air(&lan, EPOCH)).boot()?;
        sim.run_until_console("mqtt: subscribed", Duration::from_secs(20))?;

        // A dashboard sets the limit; then the broker loses the next reading
        // and drops the connection it came on.
        broker.publish("lab/bench-3/set/limit", b"29.5");
        broker.drop_next_publish(READINGS);
        if let Err(error) = sim.run_until_console("mqtt: done", Duration::from_secs(40))
        {
            // What the broker saw tells where a stalled run stopped.
            eprintln!("{chip}: the broker's log:\n{}", broker.log().join("\n"));
            return Err(error);
        }

        let console = sim.program_lines();
        let messages = broker.messages();
        let log = broker.log().join("\n");
        assert!(
            console.contains(&"lab: limit 29.50 °C".to_owned()),
            "{chip}\n{console:#?}"
        );
        let summary = "mqtt: 20 acknowledged, 0 waiting, 0 dropped;";
        assert!(
            console.iter().any(|line| line.starts_with(summary)),
            "{chip}\n{console:#?}"
        );

        // Twenty readings, a second apart, in order: the lost one again, with DUP.
        let reports: Vec<Report> = payloads(&messages, READINGS)
            .iter()
            .map(|json| serde_json::from_str(json).expect("a report"))
            .collect();
        assert_eq!(reports.len(), 20, "{chip}\n{log}");
        assert!(
            reports
                .windows(2)
                .all(|pair| pair[1].time == pair[0].time + 1),
            "{chip}"
        );
        let again = messages.iter().filter(|message| message.dup).count();
        assert_eq!(again, 1, "{chip}\n{log}");

        // The status: online, the will's offline when the connection broke,
        // online again, and offline said on the way out.
        assert_eq!(
            payloads(&messages, STATUS),
            ["online", "offline", "online", "offline"],
            "{chip}\n{log}"
        );
        assert_eq!(
            broker.retained(SETTINGS),
            Some(br#"{"limit":29.5,"armed":true}"#.to_vec()),
            "{chip}"
        );
    }
    Ok(())
}
// ANCHOR_END: mqtt

// ANCHOR: viewer
/// The key a WebSocket client sends, from RFC 6455's example.
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// A WebSocket client in the test, written with the chapter's own frame code:
/// it asks for the upgrade, reads text messages, and after `wanted` of them
/// sends a masked Close and waits for the device's. A clone shares the state.
#[derive(Clone)]
struct Viewer {
    state: Rc<RefCell<ViewerState>>,
}

#[derive(Default)]
struct ViewerState {
    out: Vec<u8>,
    received: Vec<u8>,
    /// The handshake's status and `Sec-WebSocket-Accept`.
    upgraded: Option<(u16, String)>,
    messages: Vec<String>,
    wanted: usize,
    close_sent: bool,
    close_received: bool,
}

impl Viewer {
    fn new(wanted: usize) -> Self {
        let request = format!(
            "GET /live HTTP/1.1\r\nHost: lab-monitor\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: {KEY}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        let state = ViewerState {
            out: request.into_bytes(),
            wanted,
            ..ViewerState::default()
        };
        Self {
            state: Rc::new(RefCell::new(state)),
        }
    }
}

impl ViewerState {
    /// The response's head, once it is complete.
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

    /// Every complete frame: a text message is kept, a close noted.
    fn read_frames(&mut self) {
        while let Ok(Some((header, at))) = Header::decode(&self.received) {
            let end = at + usize::try_from(header.len).expect("a short frame");
            if self.received.len() < end {
                return;
            }
            let payload: Vec<u8> = self.received.drain(..end).skip(at).collect();
            match header.opcode {
                Opcode::Text => {
                    self.messages.push(String::from_utf8_lossy(&payload).into())
                }
                Opcode::Close => self.close_received = true,
                _ => {}
            }
        }
    }

    /// A Close with status 1000, "normal closure", masked as a client must.
    fn close(&mut self) {
        let mask = [0x37, 0xfa, 0x21, 0x3d];
        let mut payload = 1000u16.to_be_bytes();
        apply_mask(mask, &mut payload);
        let header = Header {
            fin: true,
            opcode: Opcode::Close,
            mask: Some(mask),
            len: 2,
        };
        let mut buffer = [0; 14];
        self.out.extend_from_slice(header.encode(&mut buffer));
        self.out.extend_from_slice(&payload);
        self.close_sent = true;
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
        if state.messages.len() >= state.wanted && !state.close_sent {
            state.close();
        }
    }

    fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.state.borrow_mut().out)
    }

    fn closed(&self) -> bool {
        let state = self.state.borrow();
        state.close_sent && state.close_received
    }
}
// ANCHOR_END: viewer

// ANCHOR: page
#[test]
fn the_page_changes_settings_and_streams_readings() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch19-protocols", "ch19_config_page")?;
        let lan = Lan::new();
        let mut sim = Sim::builder(&firmware).air(air(&lan, EPOCH)).boot()?;
        sim.run_until_console("page: serving", Duration::from_secs(20))?;
        // The server tasks start listening.
        sim.run_for(Duration::from_millis(100))?;

        // The page, then the form as a browser posts it: the box unticked.
        let (page, form) = (
            HttpRequest::get("/"),
            HttpRequest::post_form("/settings", "limit=26.5"),
        );
        lan.dial(80, page.clone());
        lan.dial(80, form.clone());
        sim.run_for(Duration::from_millis(500))?;
        // The settings as JSON, a limit out of range, and a live view.
        let api = HttpRequest::get("/api/settings");
        let refused = HttpRequest::post_form("/settings", "limit=99&armed=on");
        let viewer = Viewer::new(3);
        lan.dial(80, api.clone());
        lan.dial(80, refused.clone());
        lan.dial(80, viewer.clone());
        sim.run_for(Duration::from_secs(4))?;

        let page = page.response().expect("the page");
        assert_eq!(page.status, 200, "{chip}");
        assert!(
            page.text()
                .contains("<form method=\"post\" action=\"/settings\">")
        );
        let form = form.response().expect("the form's answer");
        assert_eq!(
            (form.status, form.header("location")),
            (303, Some("/")),
            "{chip}"
        );
        let api = api.response().expect("the settings");
        assert_eq!(
            api.header("content-type"),
            Some("application/json"),
            "{chip}"
        );
        assert_eq!(api.text(), r#"{"limit":26.5,"armed":false}"#, "{chip}");
        let refused = refused.response().expect("the refusal");
        assert_eq!(refused.status, 400, "{chip}");
        assert!(
            refused.text().starts_with("limit: "),
            "{chip}: {}",
            refused.text()
        );

        let state = viewer.state.borrow();
        let (status, accept) = state.upgraded.clone().expect("an upgrade");
        assert_eq!(
            (status, accept.as_bytes()),
            (101, &accept_key(KEY)[..]),
            "{chip}"
        );
        assert!(state.messages.len() >= 3, "{chip}: {:?}", state.messages);
        for message in &state.messages {
            let report: Report = serde_json::from_str(message).expect("a report");
            assert!(u64::from(report.time) > EPOCH, "{chip}: {report:?}");
        }
        assert!(state.close_received, "{chip}");

        let console = sim.program_lines();
        for line in [
            "lab: limit 26.50 °C",
            "lab: disarmed",
            "page: the viewer left",
        ] {
            assert!(
                console.contains(&line.to_owned()),
                "{chip}: {line}\n{console:#?}"
            );
        }
    }
    Ok(())
}
// ANCHOR_END: page
