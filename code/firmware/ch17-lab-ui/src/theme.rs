//! The dashboard's theme: a handful of shared styles on top of LVGL's default dark
//! theme. Each style is built once and added to every widget that uses it; a style
//! set on one widget alone (oxivgl's deprecated inline setters) costs LVGL's pool
//! a few bytes per widget, per property.

use oxivgl::fonts::{MONTSERRAT_20, MONTSERRAT_28};
use oxivgl::style::{Style, StyleBuilder, color_make};
use oxivgl::widgets::lv_color_t;

use crate::fonts::LAB_DIGITS_72;

// ANCHOR: colors
/// One accent, one warning color, and greys: a panel read from across a room
/// needs few colors, each with one meaning.
pub const BLUE: u32 = 0x21_96_f3;
pub const ORANGE: u32 = 0xff_98_00;
pub const RED: u32 = 0xb2_22_22;
pub const DIM: u32 = 0x9e_9e_9e;
pub const TILE: u32 = 0x23_27_2b;
// ANCHOR_END: colors

// ANCHOR: theme
/// The styles the dashboard's widgets share. Each widget keeps a reference to
/// the styles it uses, so these live as long as the widgets do.
pub struct Theme {
    /// A tile on the overview: a rounded panel a shade lighter than the screen.
    pub tile: Style,
    /// A tile whose value is in alarm.
    pub alert: Style,
    pub dim: Style,
    pub medium: Style,
    pub large: Style,
    /// The overview's temperature, in the dashboard's own font.
    pub hero: Style,
    /// A tab's page: less padding than LVGL's default.
    pub page: Style,
    /// The count on the alarm tab's button.
    pub badge: Style,
    /// The chart: no padding, so that the scales beside it line up; and no
    /// dot on each point, which on sixty points would hide the line.
    pub chart: Style,
    pub no_points: Style,
    /// The current gauge's arc, and its track.
    pub gauge: Style,
    pub track: Style,
    /// An alarm in the list nobody has acknowledged.
    pub unseen: Style,
}

impl Theme {
    pub fn new() -> Self {
        Self {
            tile: style(|s| {
                s.bg_color_hex(TILE).bg_opa(255).radius(12).pad_all(12);
                s.border_width(0);
            }),
            alert: style(|s| {
                s.bg_color_hex(RED);
            }),
            dim: style(|s| {
                s.text_color_hex(DIM);
            }),
            medium: style(|s| {
                s.text_font(MONTSERRAT_20);
            }),
            large: style(|s| {
                s.text_font(MONTSERRAT_28);
            }),
            hero: style(|s| {
                s.text_font(LAB_DIGITS_72);
            }),
            page: style(|s| {
                s.pad_all(8).pad_row(8).pad_column(8);
            }),
            badge: style(|s| {
                s.bg_color_hex(RED)
                    .bg_opa(255)
                    .radius_circle()
                    .pad_hor(7)
                    .pad_ver(1);
                s.text_color_hex(0xff_ff_ff);
            }),
            chart: style(|s| {
                s.pad_all(0);
            }),
            no_points: style(|s| {
                s.size(0, 0);
            }),
            gauge: style(|s| {
                s.arc_color(color(ORANGE)).arc_width(8);
            }),
            track: style(|s| {
                s.arc_width(8);
            }),
            unseen: style(|s| {
                s.text_color_hex(0xff_6b_6b);
            }),
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::new()
    }
}
// ANCHOR_END: theme

/// An LVGL color from its hex code, as the colors above are written.
pub fn color(hex: u32) -> lv_color_t {
    let [_, r, g, b] = hex.to_be_bytes();
    color_make(r, g, b)
}

/// A style with the properties `set` gives it.
pub fn style(set: impl FnOnce(&mut StyleBuilder)) -> Style {
    let mut builder = StyleBuilder::new();
    set(&mut builder);
    builder.build()
}
