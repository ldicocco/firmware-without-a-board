//! Trial T14 (plan, Appendix B): boards of the book's own. `t14_scan` on
//! `lab-board`, the carriers with the sensor board added, on both chips; and
//! `t14_socket` on esp32sim's socket board through the library, with
//! `lab-heater` as the peer, on both chips, though esp32sim's command line
//! offers the socket board on the S3 only.

use std::error::Error;
use std::io::BufReader;
use std::os::unix::net::UnixListener;
use std::time::Duration;
use std::{env, fs, process, thread};

use esp32sim::socket_board::{Endpoint, SocketBoard};
use firmware_tests::golden_file;
use lab_board::LabBoard;
use lab_heater::{Fault, Rig, serve};
use sim_harness::{Chip, Firmware, Sim, golden};

#[test]
fn the_sensors_answer_on_the_lab_board() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "t14-boards", "t14_scan")?;
        let board = LabBoard::new(chip)?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .boot()?;
        sim.run_until_console("t14_scan: done", Duration::from_secs(10))?;
        // Every sensor answers with its identity, and the board counts the
        // address phases it acknowledged.
        let lines = sim.program_lines();
        for id in [
            "bmp280 id: Ok(58)",
            "ina226 manufacturer: Ok(5449)",
            "tcs34725 id: Ok(44)",
        ] {
            assert!(lines.iter().any(|l| l == id), "{chip}: {id}");
        }
        assert!(sim.report().contains("ina226 at 0x41 addressed 203 times"));
        golden::check(&golden_file("t14_scan_lab", chip), &sim.program_lines())?;
    }
    Ok(())
}

/// What a run of `t14_socket` printed in 3 s of emulated time, and what the
/// peer saw.
fn socket_run(chip: Chip) -> Result<(Vec<String>, Rig), Box<dyn Error>> {
    let firmware = Firmware::build(chip, "t14-boards", "t14_socket")?;
    let socket = env::temp_dir().join(format!("t14-{chip}-{}.sock", process::id()));
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let peer = thread::spawn(move || {
        let mut rig = Rig::new(Fault::None);
        let (stream, _) = listener.accept().expect("esp32sim connects");
        let input = BufReader::new(stream.try_clone().expect("a second handle"));
        serve(input, stream, &mut rig).expect("the run follows the protocol");
        rig
    });
    let board = SocketBoard::connect(
        &Endpoint::Unix(socket.clone()),
        chip.soc_name(),
        chip.board_clock_hz(),
    )?;
    let mut sim = Sim::builder(&firmware).board_model(board).boot()?;
    // On the S31 the program does not get past starting UART1 (see below).
    sim.run_for(Duration::from_secs(3))?;
    let lines = sim.program_lines();
    drop(sim);
    let rig = peer.join().map_err(|_| "the peer panicked")?;
    fs::remove_file(socket)?;
    Ok((lines, rig))
}

/// The socket board on both chips, through the library: the peer's drives
/// reach either chip, the chip's outputs reach the peer from the S3 only, and
/// esp-hal's UART driver starts on the S3 only (plan, Section 14), since
/// esp32sim's `dbd421ae`. When a later esp32sim closes a gap, this test fails
/// and says which.
#[test]
fn the_socket_board_through_the_library() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let (lines, rig) = socket_run(chip)?;
        let has = |text: &str| lines.iter().any(|l| l.starts_with(text));
        assert!(has("gpio6 (driven by the peer): Low"), "{chip}");
        let periods = lines
            .iter()
            .filter(|l| l.starts_with("gpio18: high"))
            .count();
        assert_eq!(periods, 5, "{chip}");
        let gate = rig.summary().gate.len();
        assert_eq!(gate, if chip == Chip::S3 { 2 } else { 0 }, "{chip}");
        assert!(has("uart1: starting"), "{chip}");
        assert_eq!(has("uart1: started: true"), chip == Chip::S3, "{chip}");
        assert_eq!(has("uart1: started"), chip == Chip::S3, "{chip}");
    }
    Ok(())
}
