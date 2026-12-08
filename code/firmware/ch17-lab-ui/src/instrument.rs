//! The round instrument: one face for a round panel, a ring of ticks, a compass
//! needle with the heading of the screen's top edge, and a bubble that rolls to
//! the lowest point of its ring. It follows the layout of esp32sim's Mosaico C
//! demo, so that the two can be compared on the same emulated panel. On a board
//! without a magnetometer it shows the bubble, and the roll in degrees.

use core::fmt::Write;

use ch17_lab_model::{
    BUBBLE_RADIUS, Compass, Face, LEVEL_RADIUS, NEEDLE_LENGTH, cardinal,
};
use embassy_time::Instant;
use oxivgl::fonts::{MONTSERRAT_14, MONTSERRAT_20, MONTSERRAT_32};
use oxivgl::style::{Selector, Style, StyleBuilder};
use oxivgl::view::{NavAction, View};
use oxivgl::widgets::{
    Align, Label, Line, Obj, Part, Scale, ScaleMode, TextAlign, WidgetError,
};

use crate::links::AttitudeSignal;
use crate::theme::color;

// ANCHOR: look
/// The C demo's colors: its first accent, the needle's two ends, the hub, the
/// minor ticks and the small print.
const ACCENT: u32 = 0x18_c8_ff;
const NORTH: u32 = 0xff_3b_30;
const SOUTH: u32 = 0x9a_a5_b1;
const HUB: u32 = 0xe5_e7_eb;
const MINOR: u32 = 0x4a_55_68;
const SMALL_PRINT: u32 = 0x8b_95_a1;
// ANCHOR_END: look

/// The face's widgets, kept because the view changes them or because dropping
/// one deletes its object. The needles are children of the scale, which turns
/// them.
struct Widgets {
    scale: Scale<'static>,
    needles: Option<(Line<'static>, Line<'static>)>,
    bubble: Obj<'static>,
    north: Option<Label<'static>>,
    heading: Label<'static>,
    uptime: Label<'static>,
    _level: Obj<'static>,
    _hub: Option<Obj<'static>>,
    _title: Label<'static>,
}

pub struct Instrument {
    attitude: &'static AttitudeSignal,
    /// The panel's size, and whether the board has a magnetometer.
    size: (i32, i32),
    compass: bool,
    /// The chip's name, for the line at the bottom.
    chip: &'static str,
    shown: Option<Face>,
    seconds: Option<u64>,
    widgets: Option<Widgets>,
}

impl Instrument {
    pub fn new(
        attitude: &'static AttitudeSignal,
        size: (i32, i32),
        compass: bool,
        chip: &'static str,
    ) -> Self {
        Self {
            attitude,
            size,
            compass,
            chip,
            shown: None,
            seconds: None,
            widgets: None,
        }
    }
}

fn style(set: impl FnOnce(&mut StyleBuilder)) -> Style {
    let mut builder = StyleBuilder::new();
    set(&mut builder);
    builder.build()
}

/// A text style: a font, a color, centered lines.
fn text(font: oxivgl::fonts::Font, hex: u32) -> Style {
    style(|s| {
        s.text_font(font)
            .text_color(color(hex))
            .text_align(TextAlign::Center);
    })
}

/// An object with none of the theme's styles, which takes no touch and does not
/// scroll: a shape the face draws, and nothing else.
fn plain(parent: &Obj<'static>, look: &Style) -> Result<Obj<'static>, WidgetError> {
    let obj = Obj::new(parent)?;
    obj.remove_style_all()
        .remove_clickable()
        .remove_scrollable();
    obj.add_style(look, Selector::DEFAULT);
    Ok(obj)
}

fn label(
    parent: &Obj<'static>,
    look: &Style,
    content: &str,
) -> Result<Label<'static>, WidgetError> {
    let label = Label::new(parent)?;
    label.text(content).add_style(look, Selector::DEFAULT);
    Ok(label)
}

impl View for Instrument {
    // ANCHOR: create
    fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
        let (w, h) = self.size;
        let black = style(|s| {
            s.bg_color_hex(0).bg_opa(255);
        });
        screen
            .add_style(&black, Selector::DEFAULT)
            .remove_scrollable();

        let ring = style(|s| {
            s.radius_circle().border_width(2).border_opa(255);
            s.border_color(color(ACCENT));
        });
        let level = plain(screen, &ring)?;
        level
            .size(2 * LEVEL_RADIUS, 2 * LEVEL_RADIUS)
            .align(Align::Center, 0, 0);
        let ball = style(|s| {
            s.radius_circle().bg_opa(255).bg_color(color(ACCENT));
        });
        let bubble = plain(screen, &ball)?;
        bubble.size(2 * BUBBLE_RADIUS, 2 * BUBBLE_RADIUS);
        bubble.pos(w / 2 - BUBBLE_RADIUS, h / 2 - BUBBLE_RADIUS);

        // The ring of ticks: 73 over the full circle, every sixth a major one.
        let ticks = style(|s| {
            s.arc_width(0);
        });
        let major = style(|s| {
            s.length(18).line_width(4).line_color(color(ACCENT));
        });
        let minor = style(|s| {
            s.length(8).line_width(2).line_color(color(MINOR));
        });
        let scale = Scale::new(screen)?;
        scale.remove_clickable();
        let diameter = w.min(h) - 24;
        scale.size(diameter, diameter).center();
        scale.set_mode(ScaleMode::RoundInner).set_range(0, 360);
        scale.set_angle_range(360).set_rotation(270);
        scale
            .set_total_tick_count(73)
            .set_major_tick_every(6)
            .set_label_show(false);
        scale.add_style(&ticks, Part::Main);
        scale.add_style(&major, Part::Indicator);
        scale.add_style(&minor, Part::Items);

        let needle = |hex| {
            style(|s| {
                s.line_width(8).line_color(color(hex)).line_rounded(true);
            })
        };
        let (south_look, north_look) = (needle(SOUTH), needle(NORTH));
        let disc = style(|s| {
            s.radius_circle().bg_opa(255).bg_color(color(HUB));
        });
        let (needles, hub) = if self.compass {
            let south = Line::new(&scale)?;
            south.add_style(&south_look, Selector::DEFAULT);
            let north = Line::new(&scale)?;
            north.add_style(&north_look, Selector::DEFAULT);
            let hub = plain(screen, &disc)?;
            hub.size(18, 18).center();
            (Some((north, south)), Some(hub))
        } else {
            (None, None)
        };

        let small = text(MONTSERRAT_20, NORTH);
        let north = match self.compass {
            true => Some(label(screen, &small, "N")?),
            false => None,
        };
        // The heading above the level and the title below it, as far from the
        // center as the C demo puts them on its 456-pixel ring: 146 pixels.
        let offset = diameter * 146 / 456;
        let large = text(MONTSERRAT_32, 0xff_ff_ff);
        let heading = label(screen, &large, "---°")?;
        heading.align(Align::Center, 0, -offset);
        let accent = text(MONTSERRAT_20, ACCENT);
        let title = label(screen, &accent, "Lab Monitor")?;
        title.align(Align::Center, 0, offset);
        let print = text(MONTSERRAT_14, SMALL_PRINT);
        let uptime = label(screen, &print, "")?;
        uptime.align(Align::BottomMid, 0, -36);

        self.widgets = Some(Widgets {
            scale,
            needles,
            bubble,
            north,
            heading,
            uptime,
            _level: level,
            _hub: hub,
            _title: title,
        });
        // Each widget keeps the styles added to it: they need no owner here.
        Ok(())
    }
    // ANCHOR_END: create

    // ANCHOR: update
    fn update(&mut self) -> Result<NavAction, WidgetError> {
        let Some(widgets) = &self.widgets else {
            return Ok(NavAction::None);
        };
        let seconds = Instant::now().as_secs();
        if self.seconds != Some(seconds) {
            self.seconds = Some(seconds);
            let mut line = heapless::String::<32>::new();
            let _ = write!(line, "{} • up {seconds} s", self.chip);
            widgets.uptime.text(&line);
        }
        let Some(attitude) = self.attitude.try_take() else {
            return Ok(NavAction::None);
        };
        let face = Face::new(&attitude);
        let shown = self.shown.unwrap_or_default();
        if self.shown.is_none() || face.bubble != shown.bubble {
            let (w, h) = self.size;
            let (bx, by) = face.bubble;
            widgets
                .bubble
                .pos(w / 2 + bx - BUBBLE_RADIUS, h / 2 + by - BUBBLE_RADIUS);
        }
        match face.compass {
            Some(compass) if self.shown.is_none() || Some(compass) != shown.compass => {
                show_compass(widgets, compass);
            }
            None if self.shown.is_none() || face.roll != shown.roll => {
                let mut text = heapless::String::<8>::new();
                let _ = write!(text, "{}°", face.roll);
                widgets.heading.text(&text);
            }
            _ => {}
        }
        self.shown = Some(face);
        Ok(NavAction::None)
    }
    // ANCHOR_END: update
}

// ANCHOR: show_compass
/// Points the needle, places the "N" beyond its tip, and writes the heading.
fn show_compass(widgets: &Widgets, compass: Compass) {
    if let Some((north, south)) = &widgets.needles {
        // The scale counts from its top, clockwise; the needle's angle counts
        // from the right. Its tail is the short way round.
        let value = (compass.needle + 90).rem_euclid(360);
        widgets
            .scale
            .set_line_needle_value(north, NEEDLE_LENGTH, value);
        let tail = (value + 180).rem_euclid(360);
        widgets
            .scale
            .set_line_needle_value(south, NEEDLE_LENGTH - 40, tail);
    }
    if let Some(north) = &widgets.north {
        let (x, y) = compass.north;
        north.align(Align::Center, x, y);
    }
    let mut text = heapless::String::<16>::new();
    let _ = write!(text, "{}° {}", compass.heading, cardinal(compass.heading));
    widgets.heading.text(&text);
}
// ANCHOR_END: show_compass
