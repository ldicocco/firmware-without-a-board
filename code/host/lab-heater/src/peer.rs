//! The socket board's protocol (esp32sim's `docs/socket-board.md`, version 1),
//! from the peer's side: what the rig answers to each message the emulator
//! sends.

use std::error::Error;
use std::fmt;
use std::io::{self, BufRead, Write};
use std::time::Duration;

use ch24_board_models_logic::heater::{TMP05_OFFSET, TMP05_SLOPE};
use ch24_board_models_logic::wiring::{HEATER_RIG, TERMINAL_BAUD};
use serde_json::{Value, json};

use crate::block::{Block, Fault, SILENCE};

// ANCHOR: constants
/// The protocol version this peer speaks.
pub const VERSION: u64 = 1;
/// The TMP05's low time, the same every period; the high time carries the
/// temperature. (The part's low time drifts a little with temperature; the
/// ratio is what counts.)
pub const LOW_TIME: Duration = Duration::from_millis(76);
/// When the probe's first period starts.
pub const FIRST_PERIOD: Duration = Duration::from_millis(10);
// ANCHOR_END: constants

// ANCHOR: bench
/// The UART the bench computer's line reaches on the chip.
pub const TERMINAL_PORT: u8 = 1;

/// What the bench computer sends the rig over the serial line, and when: the
/// rig's status three times, and once a command the rig does not know.
pub const BENCH: [(Duration, &str); 4] = [
    (Duration::from_secs(5), "status\n"),
    (Duration::from_secs(10), "status\n"),
    (Duration::from_millis(12_500), "temp?\n"),
    (Duration::from_secs(15), "status\n"),
];
// ANCHOR_END: bench

/// What went wrong between the peer and the emulator.
#[derive(Debug)]
pub enum PeerError {
    Io(io::Error),
    /// A line that is not JSON.
    Json(serde_json::Error),
    /// A message that breaks the protocol.
    Protocol(String),
}

impl fmt::Display for PeerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "the connection: {error}"),
            Self::Json(error) => write!(f, "a line that is not JSON: {error}"),
            Self::Protocol(what) => write!(f, "the protocol: {what}"),
        }
    }
}

impl Error for PeerError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Protocol(_) => None,
        }
    }
}

impl From<io::Error> for PeerError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for PeerError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

/// What the rig saw over a run, for a test to check.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Periods of the probe's output: one reading each.
    pub readings: u64,
    pub syncs: u64,
    /// When the heater's gate changed, and to what.
    pub gate: Vec<(Duration, bool)>,
    pub cutout_opened: Option<Duration>,
    pub resets: u64,
    /// The lines the chip sent back on the serial line, each with the time
    /// its last byte went into the UART.
    pub answers: Vec<(Duration, String)>,
}

// ANCHOR: rig
/// The heater rig as the peer of a socket board: the block, and what the
/// protocol needs to remember between messages.
#[derive(Debug)]
pub struct Rig {
    block: Block,
    /// The probe's next edge, and the level it goes to.
    next_edge: Duration,
    rising: bool,
    /// Gate changes the chip made since the last sync, in time order.
    gate: Vec<(Duration, bool)>,
    /// Whether the cutout's and the probe's lines are driven yet.
    started: bool,
    /// How many of the bench computer's commands are on the line.
    sent: usize,
    /// The chip's answer so far, until its line ends.
    line: Vec<u8>,
    summary: Summary,
}
// ANCHOR_END: rig

impl Rig {
    pub fn new(fault: Fault) -> Self {
        Self {
            block: Block::new(fault),
            next_edge: FIRST_PERIOD,
            rising: true,
            gate: Vec::new(),
            started: false,
            sent: 0,
            line: Vec::new(),
            summary: Summary::default(),
        }
    }

    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    /// The block, as the rig has run it so far.
    pub fn block(&self) -> &Block {
        &self.block
    }

    // ANCHOR: handle
    /// The rig's answer to one message: the messages to send back, in order,
    /// and `None` once the emulator has said the run is over.
    pub fn handle(&mut self, message: &Value) -> Result<Option<Vec<Value>>, PeerError> {
        let answer = match message["type"].as_str().unwrap_or_default() {
            "hello" => vec![self.hello(message)?],
            "gpio_out" => {
                self.gpio_out(message)?;
                Vec::new()
            }
            "uart_tx" => {
                self.uart_tx(message)?;
                Vec::new()
            }
            "reset" => {
                self.summary.resets += 1;
                Vec::new()
            }
            "sync" => self.sync(time(message, "t")?),
            "stop" => return Ok(None),
            // Later versions of the protocol add messages only on request.
            _ => Vec::new(),
        };
        Ok(Some(answer))
    }
    // ANCHOR_END: handle

    // ANCHOR: hello
    /// The rig speaks first at once, to drive its lines. It watches the
    /// heater's gate and listens to UART1, but answers nothing the chip does,
    /// so it names no latency: what the gate does shows in the probe's next
    /// edge, and the bench computer sends its commands at times of its own,
    /// both of which the rig names anyway.
    fn hello(&self, hello: &Value) -> Result<Value, PeerError> {
        if hello["version"].as_u64() != Some(VERSION) {
            return Err(PeerError::Protocol(format!(
                "the emulator speaks version {}, the rig {VERSION}",
                hello["version"]
            )));
        }
        Ok(json!({
            "type": "hello",
            "version": VERSION,
            "name": "lab-heater",
            "quiet_until": 0,
            "latency": null,
            "uarts": [TERMINAL_PORT],
            "gpio": [HEATER_RIG.heater],
        }))
    }
    // ANCHOR_END: hello

    /// The chip changed an output the rig watches: the heater's gate.
    fn gpio_out(&mut self, message: &Value) -> Result<(), PeerError> {
        let t = time(message, "t")?;
        let changes = message["changes"]
            .as_array()
            .ok_or_else(|| PeerError::Protocol("gpio_out without changes".into()))?;
        for change in changes {
            if let [pin, level] =
                change.as_array().map(Vec::as_slice).unwrap_or_default()
                && pin.as_u64() == Some(u64::from(HEATER_RIG.heater))
            {
                let on = level.as_u64() == Some(1);
                self.gate.push((t, on));
                self.summary.gate.push((t, on));
            }
        }
        Ok(())
    }

    // ANCHOR: uart_tx
    /// The chip wrote to UART1: part of an answer, or the end of one.
    fn uart_tx(&mut self, message: &Value) -> Result<(), PeerError> {
        let written = time(message, "t_end")?;
        let data = message["data"]
            .as_str()
            .ok_or_else(|| PeerError::Protocol("uart_tx without data".into()))?;
        for byte in unhex(data)? {
            if byte == b'\n' {
                let answer = String::from_utf8_lossy(&self.line).into_owned();
                self.summary.answers.push((written, answer));
                self.line.clear();
            } else {
                self.line.push(byte);
            }
        }
        Ok(())
    }
    // ANCHOR_END: uart_tx

    // ANCHOR: sync
    /// Emulated time has reached `now`: every edge of the probe's output due
    /// by then, each stamped with its own time; the cutout, checked at the
    /// start of each period; and when the rig will speak next.
    fn sync(&mut self, now: Duration) -> Vec<Value> {
        self.summary.syncs += 1;
        let mut out = Vec::new();
        if !self.started {
            // The cutout is closed and holds its line low; so is the probe's.
            out.push(drive(now, HEATER_RIG.cutout, false));
            out.push(drive(now, HEATER_RIG.probe, false));
            self.started = true;
        }
        while self.next_edge <= now {
            let at = self.next_edge;
            self.follow_gate(at);
            if self.rising
                && let Some(end) = self.silent_until(at)
            {
                // A silent probe leaves its line low until it reads again.
                self.next_edge = end;
                continue;
            }
            if self.rising {
                if self.block.check_cutout() {
                    // Open, it lets the chip's pull-up take the line high.
                    out.push(json!({"type": "release", "t": nanos(at),
                                    "pin": HEATER_RIG.cutout}));
                    self.summary.cutout_opened = Some(at);
                }
                self.next_edge = at + high_time(self.block.probe());
                self.summary.readings += 1;
            } else {
                self.next_edge = at + LOW_TIME;
            }
            out.push(drive(at, HEATER_RIG.probe, self.rising));
            self.rising = !self.rising;
        }
        while let Some(&(at, command)) = BENCH.get(self.sent)
            && at <= now
        {
            out.push(json!({"type": "uart_rx", "t": nanos(at),
                            "pin": HEATER_RIG.terminal_rx, "baud": TERMINAL_BAUD,
                            "data": hex(command.as_bytes())}));
            self.sent += 1;
        }
        self.follow_gate(now);
        let next_command = BENCH.get(self.sent).map(|&(at, _)| at);
        let quiet_until =
            next_command.map_or(self.next_edge, |at| at.min(self.next_edge));
        out.push(json!({"type": "done", "quiet_until": nanos(quiet_until)}));
        out
    }
    // ANCHOR_END: sync

    /// When a silent probe, at `at`, starts to read again.
    fn silent_until(&self, at: Duration) -> Option<Duration> {
        (self.block.fault() == Fault::ProbeSilent && SILENCE.contains(&at))
            .then_some(SILENCE.end)
    }

    /// Runs the block up to `t`, switching its heater as the chip did.
    fn follow_gate(&mut self, t: Duration) {
        let due = self.gate.partition_point(|&(at, _)| at <= t);
        for (at, on) in self.gate.drain(..due) {
            self.block.set_gate(at, on);
        }
        self.block.run_until(t);
    }
}

// ANCHOR: high_time
/// The TMP05's high time at `celsius`: its transfer function, `T = 421 - 751
/// * TH / TL`, solved for TH, to the nanosecond.
pub fn high_time(celsius: f64) -> Duration {
    let ratio = (TMP05_OFFSET as f64 - celsius) / TMP05_SLOPE as f64;
    let nanos = (LOW_TIME.as_nanos() as f64 * ratio).round();
    // The part's range, -40 to 150 °C, gives high times of 47 to 27 ms.
    Duration::from_nanos(nanos as u64)
}
// ANCHOR_END: high_time

/// The rig drives chip GPIO `pin` to `high` from `at`.
fn drive(at: Duration, pin: u8, high: bool) -> Value {
    json!({"type": "gpio_in", "t": nanos(at), "pin": pin, "level": u8::from(high)})
}

/// A time field of a message, in nanoseconds.
fn time(message: &Value, key: &str) -> Result<Duration, PeerError> {
    message[key]
        .as_u64()
        .map(Duration::from_nanos)
        .ok_or_else(|| {
            PeerError::Protocol(format!("{} without {key}", message["type"]))
        })
}

fn nanos(t: Duration) -> u64 {
    u64::try_from(t.as_nanos()).unwrap_or(u64::MAX)
}

/// Bytes as the protocol carries them: two hex digits each.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The bytes two hex digits each stand for.
fn unhex(text: &str) -> Result<Vec<u8>, PeerError> {
    (0..text.len())
        .step_by(2)
        .map(|at| {
            text.get(at..at + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| {
                    PeerError::Protocol(format!("data that is not hex: {text}"))
                })
        })
        .collect()
}

// ANCHOR: serve
/// Serves one run: reads the emulator's messages from `input`, one a line,
/// and writes the rig's answers to `output`, until the emulator stops or
/// closes the connection.
pub fn serve(
    input: impl BufRead,
    mut output: impl Write,
    rig: &mut Rig,
) -> Result<(), PeerError> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = serde_json::from_str(&line)?;
        let Some(answer) = rig.handle(&message)? else {
            break;
        };
        for reply in &answer {
            serde_json::to_writer(&mut output, reply)?;
            output.write_all(b"\n")?;
        }
        if !answer.is_empty() {
            output.flush()?;
        }
    }
    Ok(())
}
// ANCHOR_END: serve

#[cfg(test)]
mod tests {
    use ch24_board_models_logic::heater::tmp05;

    use super::*;

    fn rig_after_hello() -> Rig {
        let mut rig = Rig::new(Fault::None);
        let hello = rig
            .handle(&json!({"type": "hello", "version": 1, "chip": "esp32s3"}))
            .unwrap()
            .unwrap();
        assert_eq!(hello[0]["quiet_until"], 0);
        assert_eq!(hello[0]["gpio"], json!([5]));
        assert_eq!(hello[0]["uarts"], json!([1]));
        rig
    }

    fn sync(rig: &mut Rig, micros: u64) -> Vec<Value> {
        let t = nanos(Duration::from_micros(micros));
        rig.handle(&json!({"type": "sync", "t": t}))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn the_first_sync_drives_both_lines_and_the_pulses_follow() {
        let mut rig = rig_after_hello();
        let first = sync(&mut rig, 0);
        assert_eq!(
            first[0],
            json!({"type": "gpio_in", "t": 0, "pin": 6, "level": 0})
        );
        assert_eq!(
            first[1],
            json!({"type": "gpio_in", "t": 0, "pin": 18, "level": 0})
        );
        assert_eq!(first[2], json!({"type": "done", "quiet_until": 10_000_000}));
        // A sync comes a little after the time the rig named.
        let rise = sync(&mut rig, 10_001);
        assert_eq!(
            rise[0],
            json!({"type": "gpio_in", "t": 10_000_000, "pin": 18,
                                   "level": 1})
        );
        let fall_at = rise[1]["quiet_until"].as_u64().unwrap();
        let high = Duration::from_nanos(fall_at) - FIRST_PERIOD;
        let reading = tmp05(
            u64::try_from(high.as_micros()).unwrap(),
            u64::try_from(LOW_TIME.as_micros()).unwrap(),
        );
        assert_eq!(reading.unwrap().centi(), 2200);
    }

    #[test]
    fn the_gate_heats_the_block_from_its_own_time() {
        let mut rig = rig_after_hello();
        sync(&mut rig, 0);
        let on = json!({"type": "gpio_out", "t": 50_000_000, "changes": [[5, 1]],
                        "enable": 32, "out": 32});
        rig.handle(&on).unwrap();
        sync(&mut rig, 1_000_000);
        assert_eq!(rig.summary().gate, vec![(Duration::from_millis(50), true)]);
        let warmed = rig.block().temperature() - crate::AMBIENT;
        assert!((2.7..2.9).contains(&warmed), "{warmed}");
    }

    #[test]
    fn the_bench_computer_asks_at_its_own_times() {
        let mut rig = rig_after_hello();
        sync(&mut rig, 0);
        // The probe's edges come every few tens of milliseconds; a sync just
        // before the first command names the command's time if it comes first.
        let mut at = 0;
        while at < 4_990_000 {
            let answer = sync(&mut rig, at);
            at = answer.last().unwrap()["quiet_until"].as_u64().unwrap() / 1000 + 1;
        }
        let answer = sync(&mut rig, 5_000_001);
        let command = answer.iter().find(|m| m["type"] == "uart_rx").unwrap();
        assert_eq!(
            *command,
            json!({"type": "uart_rx", "t": 5_000_000_000_u64, "pin": 21,
                   "baud": 115_200, "data": "7374617475730a"})
        );
    }

    #[test]
    fn the_chips_answer_is_kept_line_by_line() {
        let mut rig = rig_after_hello();
        // "45.60 °C, heat" then "er off\n", as two FIFO fills.
        for (t_end, data) in [
            (5_001_000, "34352e363020c2b0432c2068656174"),
            (5_002_000, "6572206f66660a"),
        ] {
            let message = json!({"type": "uart_tx", "t": t_end - 500, "t_end": t_end,
                                 "port": 1, "tx": [17], "rx": 21, "baud": 115_200,
                                 "data": data});
            rig.handle(&message).unwrap();
        }
        assert_eq!(
            rig.summary().answers,
            vec![(
                Duration::from_nanos(5_002_000),
                "45.60 °C, heater off".to_owned()
            )]
        );
        let odd = json!({"type": "uart_tx", "t": 0, "t_end": 0, "data": "4"});
        assert!(rig.handle(&odd).is_err());
    }

    #[test]
    fn high_times_span_the_parts_range() {
        assert_eq!(high_time(25.0), Duration::from_nanos(40_074_567));
        assert!(high_time(150.0) > Duration::from_millis(27));
        assert!(high_time(-40.0) < Duration::from_millis(47));
    }
}
