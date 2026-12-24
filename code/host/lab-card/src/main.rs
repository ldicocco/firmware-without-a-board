//! Chapter 21's card images, from the command line:
//!
//! ```text
//! cargo run -p lab-card -- new card.img [MiB]   # a blank FAT16 card, 32 MiB by default
//! cargo run -p lab-card -- ls card.img          # its files and their lengths
//! cargo run -p lab-card -- cat card.img NAME    # one file's contents
//! ```
//!
//! Give esp32sim the image as `--sd-rw card.img` to keep what the firmware
//! writes, or as `--sd card.img` to let it write to a copy.

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::{env, fs};

const USAGE: &str = "usage: lab-card new IMAGE [MiB] | ls IMAGE | cat IMAGE NAME";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["new", image] => new(Path::new(image), 32),
        ["new", image, mib] => match mib.parse() {
            Ok(mib) => new(Path::new(image), mib),
            Err(_) => Err(io::Error::other(format!("{mib}: not a number of MiB"))),
        },
        ["ls", image] => ls(Path::new(image)),
        ["cat", image, name] => cat(Path::new(image), name),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("lab-card: {error}");
            ExitCode::FAILURE
        }
    }
}

fn new(image: &Path, mib: usize) -> io::Result<()> {
    fs::write(image, lab_card::format(mib)?)?;
    println!("{}: a blank {mib} MiB card", image.display());
    Ok(())
}

fn ls(image: &Path) -> io::Result<()> {
    for entry in lab_card::list(&fs::read(image)?)? {
        println!("{:>10}  {}", entry.len, entry.name);
    }
    Ok(())
}

fn cat(image: &Path, name: &str) -> io::Result<()> {
    io::stdout().write_all(&lab_card::read(&fs::read(image)?, name)?)
}
