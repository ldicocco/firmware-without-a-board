//! Compiles the dashboard's font, a C file in LVGL's font format (written by
//! `tools/lv_font.py`), with LVGL's headers and the book's `lv_conf.h`, for
//! whichever target this crate is built for: either chip, or the computer.

use std::env;
use std::path::PathBuf;

// ANCHOR: build
const FONTS: [&str; 1] = ["fonts/lab_digits_72.c"];

fn main() {
    // `oxivgl-sys` says where it unpacked LVGL; `tools/fw.py` and the desktop
    // workspace's `.cargo/config.toml` say where `lv_conf.h` is.
    let lvgl = PathBuf::from(env::var("DEP_LV_SRC_DIR").expect("oxivgl-sys's LVGL"));
    let conf =
        PathBuf::from(env::var("DEP_LV_CONFIG_PATH").expect("lv_conf.h's directory"));
    let target = env::var("TARGET").unwrap_or_default();

    let mut build = cc::Build::new();
    build
        .files(FONTS)
        .define("LV_LVGL_H_INCLUDE_SIMPLE", None)
        .define("LV_CONF_INCLUDE_SIMPLE", None)
        .include(&lvgl)
        .include(&conf)
        .warnings(false);
    // The same code-model flags `oxivgl-sys` gives LVGL: calls across the
    // Xtensa address space, and the RISC-V chip's hard-float ABI.
    if target.starts_with("xtensa") {
        build.flag("-mlongcalls");
    } else if target.starts_with("riscv32") {
        build.flag("-march=rv32imafc").flag("-mabi=ilp32f");
    }
    build.compile("lab_fonts");

    for font in FONTS {
        println!("cargo::rerun-if-changed={font}");
    }
    println!("cargo::rerun-if-env-changed=DEP_LV_CONFIG_PATH");
}
// ANCHOR_END: build
