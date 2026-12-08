//! Chapter 25's supervisor on the S3: the watchdog build plants a fault in
//! one task per boot, at 8 s: the lab task hangs, the display spins, the lab
//! task panics. Each time the device restarts and writes down why, and after
//! the third crash in a row it starts in safe mode.

use std::error::Error;
use std::time::Duration;

use firmware_tests::golden_file;
use lab_board::{Conditions, Environment, LabBoard};
use lab_core::Extras;
use sim_harness::{Air, Broker, Chip, Firmware, HttpFiles, Lan, Network, Sim, golden};

/// 1 December 2026, 00:00:00 UTC: the network's clock at power-on.
const EPOCH: u64 = 1_796_083_200;

// ANCHOR: recovery
#[test]
fn three_faults_in_a_row_end_in_safe_mode_on_the_s3() -> Result<(), Box<dyn Error>> {
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor_faults")?;
    let broker = Broker::new();
    let files = HttpFiles::new();
    let lan = Lan::new()
        .serve(1883, move || Box::new(broker.connect()))
        .serve(8080, move || files.peer());
    let air = Air::new()
        .access_point("ssid=lab,psk=lab-pass-2026")
        .network(Network::Lan(lan))
        .epoch(EPOCH);
    let board = LabBoard::new(chip)?
        .with_environment(Environment::steady(Conditions::default()))
        .with_extras(Extras::LCD4B)?;
    let mut sim = Sim::builder(&firmware)
        .board(board.base())
        .board_model(board)
        .air(air)
        .boot()?;
    sim.run_until_console("status: magenta: safe mode", Duration::from_secs(60))?;
    sim.run_until_console("supervisor: watching", Duration::from_secs(10))?;
    eprintln!("{}", sim.program_lines().join("\n"));
    assert_eq!(sim.reboots(), 3);
    golden::check(
        &golden_file("ch25_lab_monitor_faults", chip),
        &sim.program_lines(),
    )?;
    Ok(())
}
// ANCHOR_END: recovery
