//! `lab-heater PATH [--stuck-on]`: listens on the Unix socket PATH, serves one
//! run of esp32sim's `--board socket:PATH` as the heater rig, and prints what
//! it saw. `--stuck-on` fails the heater's MOSFET short.

use std::error::Error;
use std::io::BufReader;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::{env, fs, process};

use lab_heater::{Fault, Rig, serve};

fn main() {
    if let Err(error) = run() {
        eprintln!("lab-heater: {error}");
        process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let path: PathBuf = args
        .next()
        .ok_or("usage: lab-heater PATH [--stuck-on]")?
        .into();
    let fault = match args.next().as_deref() {
        None => Fault::None,
        Some("--stuck-on") => Fault::StuckOn,
        Some(other) => return Err(format!("unknown option {other}").into()),
    };
    // A socket left from an earlier run would refuse the bind.
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let (stream, _) = listener.accept()?;
    let mut rig = Rig::new(fault);
    let served = serve(BufReader::new(stream.try_clone()?), stream, &mut rig);
    let _ = fs::remove_file(&path);
    served?;
    let summary = rig.summary();
    eprintln!(
        "lab-heater: {} syncs, {} readings, {} gate changes, cutout {}",
        summary.syncs,
        summary.readings,
        summary.gate.len(),
        summary
            .cutout_opened
            .map_or("closed".to_owned(), |at| format!("opened at {at:?}")),
    );
    Ok(())
}
