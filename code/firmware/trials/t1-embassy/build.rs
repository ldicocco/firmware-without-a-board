//! Links with the linker script `linkall.x`, which esp-bootloader-esp-idf's build
//! script writes for the chip (with esp-hal's fragments) and puts on the linker's
//! search path.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-link-arg=-Tlinkall.x");
}
