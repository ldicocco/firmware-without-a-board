//! The dashboard's own font: Montserrat's digits at 72 pixels, converted for LVGL by
//! `tools/lv_font.py` and compiled by this crate's build script. LVGL's built-in
//! sizes stop at 48.

use oxivgl::fonts::Font;
use oxivgl_sys::lv_font_t;

// ANCHOR: font
unsafe extern "C" {
    /// `fonts/lab_digits_72.c`: " -.0123456789°C" and nothing else.
    static lab_digits_72: lv_font_t;
}

/// The big digits, for the overview's temperature.
// SAFETY: the C file defines the symbol as a `const lv_font_t`, which lives for
// the whole program and which LVGL only reads.
pub static LAB_DIGITS_72: Font = unsafe { Font::from_raw(&raw const lab_digits_72) };
// ANCHOR_END: font
