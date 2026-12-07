//! Links with esp-hal's linker script, `linkall.x`, which esp-hal's own build
//! script puts on the linker's search path.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-link-arg=-Tlinkall.x");
}
