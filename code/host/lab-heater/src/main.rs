//! `lab-heater PATH [--stuck-on]`: listens on the Unix socket PATH, serves one
//! run of esp32sim's `--board socket:PATH` as the heater rig, and prints what
//! it saw and what the bench computer said with the chip. `--stuck-on` fails
//! the heater's MOSFET short.

use std::error::Error;
use std::io::BufReader;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::time::Duration;
use std::{env, fs, process};

use lab_heater::{BENCH, Fault, Rig, serve};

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
        .ok_or("usage: lab-heater PATH [--stuck-on | --probe-silent]")?
        .into();
    let fault = match args.next().as_deref() {
        None => Fault::None,
        Some("--stuck-on") => Fault::StuckOn,
        Some("--probe-silent") => Fault::ProbeSilent,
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
    // Each command, and the answer that came back for it.
    let seconds = |t: Duration| format!("{:.3} s", t.as_secs_f64());
    for (&(asked, command), (answered, answer)) in BENCH.iter().zip(&summary.answers) {
        eprintln!("lab-heater: {} > {}", seconds(asked), command.trim_end());
        eprintln!("lab-heater: {} < {answer}", seconds(*answered));
    }
    Ok(())
}
