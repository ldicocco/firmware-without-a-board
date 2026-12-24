//! Links with the linker script `linkall.x`, which esp-bootloader-esp-idf's build
//! script writes for the chip and puts on the linker's search path, and with
//! defmt's, `defmt.x`, which keeps defmt's format strings in the ELF for the host
//! to read.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-link-arg=-Tlinkall.x");
    println!("cargo::rustc-link-arg=-Tdefmt.x");
    // defmt filters its log levels at compile time, from `DEFMT_LOG` (like
    // `RUST_LOG`). Without it only errors are kept; this crate's default is
    // `info`.
    println!("cargo::rerun-if-env-changed=DEFMT_LOG");
    if std::env::var_os("DEFMT_LOG").is_none() {
        println!("cargo::rustc-env=DEFMT_LOG=info");
    }
}
