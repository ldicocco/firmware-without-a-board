//! Chapter 24's programs on boards of the book's own: the Lab Monitor's
//! `lab-board`, with the sensor board on the carrier's I²C bus in a lab whose
//! conditions the test scripts; the thermocouple board, a MAX31855 on SPI that
//! the chip reads by DMA; and the heater rig of `lab-heater`, a board in
//! another process that esp32sim's socket board reaches (the S3 only).

use std::error::Error;
use std::io::{self, BufReader};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use std::{env, fs, process};

use ch24_board_models_logic::max31855::{self, Temperature};
use esp32sim::socket_board::{Endpoint, SocketBoard};
use firmware_tests::golden_file;
use lab_board::{Conditions, Environment, LabBoard, ThermocoupleBoard};
use lab_heater::{BENCH, Fault, Rig, SILENCE, serve};
use sim_harness::{Board, Chip, Firmware, Sim, golden, paths};

fn seconds(s: u64) -> Duration {
    Duration::from_secs(s)
}

// ANCHOR: afternoon
/// An afternoon in the lab, a second of emulated time for each of the
/// program's minutes: the air warms from 21.5 to 29.5 °C and the sun comes
/// round between 2 s and 6 s, a hot plate under the camera goes on at 6 s and
/// off at 9 s, and the bench supply draws 650 mA from 7 s to 9 s.
fn afternoon() -> Environment {
    Environment::steady(Conditions::default())
        .hold_until(seconds(2))
        .then(seconds(6), |lab| Conditions {
            air: 29.5,
            humidity: 38.0,
            light: 700,
            ..lab
        })
        .then(seconds(6), |lab| Conditions {
            surface: 72.0,
            ..lab
        })
        .hold_until(seconds(7))
        .then(seconds(7), |lab| Conditions {
            supply_milliamps: 650.0,
            ..lab
        })
        .hold_until(seconds(9))
        .then(seconds(9), |lab| Conditions {
            supply_milliamps: 120.0,
            surface: 24.0,
            ..lab
        })
}
// ANCHOR_END: afternoon

// ANCHOR: boot
#[test]
fn the_lab_sensors_follow_an_afternoon_on_both_chips() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch24-board-models", "ch24_lab_sensors")?;
        let board = LabBoard::new(chip)?.with_environment(afternoon());
        // Handles to the five models, kept by the test.
        let sensors = board.sensors();
        let mut sim = Sim::builder(&firmware)
            .board(board.base()) // the carrier's memory: flash, PSRAM
            .board_model(board)
            .boot()?;
        sim.run_until_console("ch24_lab_sensors: done", seconds(20))?;
        // The firmware started one conversion of the AHT20 per sample.
        assert_eq!(sensors.aht20.borrow().conversions, 12);
        golden::check(
            &golden_file("ch24_lab_sensors_afternoon", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: boot

// ANCHOR: delegation
/// The lab board is the carrier and more: Chapter 15's gestures, which use the
/// carrier's panel and touch controller and nothing of the sensor board's, run
/// on it as they run on the carrier, line for line.
#[test]
fn the_carriers_panel_and_touch_still_work_on_the_lab_board()
-> Result<(), Box<dyn Error>> {
    let script = paths::firmware_dir().join("ch15-touch/scripts/gestures.txt");
    let script = fs::read_to_string(script)?;
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch15-touch", "ch15_gestures")?;
        let board = LabBoard::new(chip)?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .script(script.as_str())
            .boot()?;
        sim.run_until_console("ch15_gestures: done", seconds(20))?;
        golden::check(
            &golden::firmware_file("ch15-touch", "ch15_gestures", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: delegation

// ANCHOR: thermocouple_test
/// The probe goes into a hot-air stream after the second reading, comes
/// unplugged after the fourth, and is back after the sixth.
#[test]
fn the_thermocouple_is_read_by_dma_on_both_chips() -> Result<(), Box<dyn Error>> {
    let celsius = Temperature::from_centi;
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch24-board-models", "ch24_thermocouple")?;
        let board = ThermocoupleBoard::new();
        let converter = board.converter();
        let mut sim = Sim::builder(&firmware)
            .board(Board::None) // a bare module: the flash, nothing else
            .board_model(board)
            .boot()?;
        sim.run_until_console("reading 2:", seconds(5))?;
        converter.measure(celsius(41_225), celsius(2456));
        sim.run_until_console("reading 4:", seconds(2))?;
        converter.fail(Some(max31855::Fault::Open));
        sim.run_until_console("reading 6:", seconds(2))?;
        converter.fail(None);
        converter.measure(celsius(39_850), celsius(2512));
        sim.run_until_console("ch24_thermocouple: done", seconds(2))?;
        // Eight reads, each a transaction with chip select low.
        assert_eq!((converter.frames(), converter.missed()), (8, 0));
        golden::check(
            &golden_file("ch24_thermocouple_probe", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: thermocouple_test

// ANCHOR: peer
/// A socket for one run's peer, in the system's temporary folder, and the
/// peer serving its rig from a thread. The thread hands the rig back when
/// the run is over, so the test can look at what the rig saw.
fn heater_peer(name: &str, fault: Fault) -> io::Result<(PathBuf, JoinHandle<Rig>)> {
    let socket = env::temp_dir().join(format!("ch24-{name}-{}.sock", process::id()));
    // A socket left from an interrupted run would refuse the bind.
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let peer = thread::spawn(move || {
        let mut rig = Rig::new(fault);
        let (stream, _) = listener.accept().expect("esp32sim connects");
        let input = BufReader::new(stream.try_clone().expect("a second handle"));
        serve(input, stream, &mut rig).expect("the run follows the protocol");
        rig
    });
    Ok((socket, peer))
}
// ANCHOR_END: peer

// ANCHOR: heater_test
/// The heater program on the S3 with its rig in another process, reached
/// through esp32sim's socket board as the command line reaches it.
#[test]
fn the_thermostat_holds_the_block_near_45_degrees() -> Result<(), Box<dyn Error>> {
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "ch24-board-models", "ch24_heater")?;
    let (socket, peer) = heater_peer("heater", Fault::None)?;
    let board = SocketBoard::connect(
        &Endpoint::Unix(socket.clone()),
        chip.soc_name(),
        chip.board_clock_hz(),
    )?;
    let mut sim = Sim::builder(&firmware).board_model(board).boot()?;
    sim.run_until_console("ch24_heater: done", seconds(30))?;
    let lines = sim.program_lines();
    // The end of the run: the board tells the peer to stop.
    drop(sim);
    let rig = peer.join().map_err(|_| "the peer panicked")?;
    fs::remove_file(socket)?;

    // The rig saw every switch the program reports, and nothing opened the
    // cutout.
    let switches = lines.iter().filter(|l| l.contains(": heater o")).count();
    assert_eq!(rig.summary().gate.len(), switches);
    assert_eq!(rig.summary().cutout_opened, None);
    // After the first time it reaches 45.5 °C, the block stays within 2 °C.
    let block = rig.block().temperature();
    assert!((43.5..47.5).contains(&block), "{block}");
    golden::check(&golden_file("ch24_heater", chip), &lines)?;
    // The bench computer got an answer to each command within 2 ms: a
    // command's seven bytes take 0.6 ms on the line at 115,200 baud, and the
    // UART's receive timeout 0.9 ms more.
    let answers = &rig.summary().answers;
    let said: Vec<&str> = answers.iter().map(|(_, line)| line.as_str()).collect();
    assert_eq!(
        said,
        [
            "34.34 °C, heater on",
            "46.76 °C, heater off",
            "error: unknown command",
            "45.33 °C, heater off",
        ]
    );
    for (&(asked, _), &(answered, _)) in BENCH.iter().zip(answers) {
        assert!(answered - asked < Duration::from_millis(2), "{answered:?}");
    }
    Ok(())
}
// ANCHOR_END: heater_test

// ANCHOR: stuck_test
/// A heater whose MOSFET fails short: the program switches it off at 45.5 °C,
/// the block heats on, and the cutout opens at 60 °C, which the program sees.
#[test]
fn a_stuck_heater_trips_the_cutout() -> Result<(), Box<dyn Error>> {
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "ch24-board-models", "ch24_heater")?;
    let (socket, peer) = heater_peer("stuck", Fault::StuckOn)?;
    let board = SocketBoard::connect(
        &Endpoint::Unix(socket.clone()),
        chip.soc_name(),
        chip.board_clock_hz(),
    )?;
    let mut sim = Sim::builder(&firmware).board_model(board).boot()?;
    let opened = sim.run_until_console("cutout open at", seconds(30))?;
    sim.run_until_console("ch24_heater: done", seconds(1))?;
    let lines = sim.program_lines();
    drop(sim);
    let rig = peer.join().map_err(|_| "the peer panicked")?;
    fs::remove_file(socket)?;

    let tripped = rig
        .summary()
        .cutout_opened
        .ok_or("the cutout stayed closed")?;
    // The program looks at the cutout with each reading; the edge that opened
    // it ended a period, so it sees it almost at once.
    assert!(opened > tripped && opened - tripped < Duration::from_millis(200));
    golden::check(&golden_file("ch24_heater_stuck", chip), &lines)?;
    Ok(())
}
// ANCHOR_END: stuck_test

// ANCHOR: silent_test
/// A probe that goes quiet for a second while the block heats: the program
/// switches the heater off, on again once readings come back, and the block
/// still reaches its setpoint.
#[test]
fn a_silent_probe_stops_the_heater_until_it_reads_again() -> Result<(), Box<dyn Error>>
{
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "ch24-board-models", "ch24_heater")?;
    let (socket, peer) = heater_peer("silent", Fault::ProbeSilent)?;
    let board = SocketBoard::connect(
        &Endpoint::Unix(socket.clone()),
        chip.soc_name(),
        chip.board_clock_hz(),
    )?;
    let mut sim = Sim::builder(&firmware).board_model(board).boot()?;
    sim.run_until_console("ch24_heater: done", seconds(30))?;
    let lines = sim.program_lines();
    drop(sim);
    let rig = peer.join().map_err(|_| "the peer panicked")?;
    fs::remove_file(socket)?;

    // The gate went low during the silence and high again after it.
    let gate = &rig.summary().gate;
    let off = gate
        .iter()
        .position(|&(at, on)| !on && SILENCE.contains(&at))
        .ok_or("the heater stayed on while the probe was silent")?;
    let (back_on, _) = gate[off..]
        .iter()
        .find(|&&(_, on)| on)
        .ok_or("the heater never came back on")?;
    assert!(*back_on > SILENCE.end, "{back_on:?}");
    // The thermostat went on to switch the heater off at its setpoint.
    assert!(
        lines.iter().any(|l| l.contains("heater off at 45.")),
        "{lines:?}"
    );
    golden::check(&golden_file("ch24_heater_silent", chip), &lines)?;
    Ok(())
}
// ANCHOR_END: silent_test
