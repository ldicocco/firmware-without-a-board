//! The bench panel: the latest temperature, a bar, an alarm LED, and two controls,
//! a slider for the alarm's limit and a switch that arms it.

use core::fmt::Write;

use ch06_sensor_pipeline_logic::Temperature;
use oxivgl::enums::{EventCode, ObjState};
use oxivgl::event::Event;
use oxivgl::fonts::{MONTSERRAT_20, MONTSERRAT_48};
use oxivgl::style::{Selector, Style, StyleBuilder, color_make};
use oxivgl::view::{NavAction, View};
use oxivgl::widgets::{Align, Bar, Label, Led, Obj, Slider, Switch, WidgetError};

use crate::links::{Links, Setting};

// ANCHOR: layout
/// Where the panel puts things, as offsets from the middle of the screen, so that
/// it fits the round 480 × 480 glass of the ESP-Mosaico as well as the square one.
/// The tests that drive the panel with touch scripts use the same numbers.
pub struct Layout;

impl Layout {
    pub const TITLE: (i32, i32) = (0, -150);
    pub const VALUE: (i32, i32) = (0, -85);
    pub const LED: (i32, i32) = (150, -85);
    pub const BAR: (i32, i32) = (0, -20);
    pub const LIMIT: (i32, i32) = (0, 40);
    pub const SLIDER: (i32, i32) = (0, 90);
    pub const SWITCH: (i32, i32) = (-40, 160);
    pub const ARMED: (i32, i32) = (40, 160);
    pub const WIDTH: i32 = 280;
    /// The slider's range, in whole degrees, and the bar's.
    pub const LOWEST: i32 = 20;
    pub const HIGHEST: i32 = 35;
}
// ANCHOR_END: layout

/// The colors the theme does not choose: dim text, and the alarm's red.
const DIM: u32 = 0x9e_9e_9e;
const ALARM: (u8, u8, u8) = (0xb2, 0x22, 0x22);

// ANCHOR: widgets
/// The widgets the panel changes after it has built them, and the ones it only
/// keeps: an oxivgl widget deletes its LVGL object when it is dropped.
struct Widgets {
    value: Label<'static>,
    bar: Bar<'static>,
    led: Led<'static>,
    limit: Label<'static>,
    slider: Slider<'static>,
    switch: Switch<'static>,
    _title: Label<'static>,
    _armed: Label<'static>,
    /// LVGL keeps pointers to these: they live as long as the widgets.
    _styles: [Style; 3],
}

/// The bench panel.
pub struct Bench {
    links: Links,
    limit: Temperature,
    armed: bool,
    /// Settings the channel had no room for yet.
    unsent_limit: bool,
    unsent_armed: bool,
    widgets: Option<Widgets>,
}
// ANCHOR_END: widgets

impl Bench {
    pub fn new(links: Links) -> Self {
        Self {
            limit: links.limit,
            armed: links.armed,
            links,
            unsent_limit: false,
            unsent_armed: false,
            widgets: None,
        }
    }

    // ANCHOR: send
    /// Sends the settings that changed. A channel that is full keeps them for the
    /// next update: the sensor task empties it ten times a second.
    fn send_settings(&mut self) {
        let settings = &self.links.settings;
        if self.unsent_limit && settings.try_send(Setting::Limit(self.limit)).is_ok() {
            self.unsent_limit = false;
        }
        if self.unsent_armed && settings.try_send(Setting::Armed(self.armed)).is_ok() {
            self.unsent_armed = false;
        }
    }
    // ANCHOR_END: send
}

/// A style with one property set by `set`.
fn style(set: impl FnOnce(&mut StyleBuilder)) -> Style {
    let mut builder = StyleBuilder::new();
    set(&mut builder);
    builder.build()
}

/// Puts `obj` at `offset` from the middle of its parent.
fn place(obj: &Obj<'_>, (x, y): (i32, i32)) {
    obj.align(Align::Center, x, y);
}

/// `t` as the panel shows it, with two decimals. The degree sign is one of the few
/// characters beyond ASCII in LVGL's built-in fonts; it takes two bytes in UTF-8.
fn degrees(t: Temperature) -> heapless::String<16> {
    let mut text = heapless::String::new();
    let sign = if t.centi() < 0 { "-" } else { "" };
    let abs = t.centi().unsigned_abs();
    let _ = write!(text, "{sign}{}.{:02} °C", abs / 100, abs % 100);
    text
}

fn limit_text(limit: Temperature) -> heapless::String<24> {
    let mut text = heapless::String::new();
    let _ = write!(text, "Alarm above {} °C", limit.centi() / 100);
    text
}

impl View for Bench {
    // ANCHOR: create
    fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
        let dim = style(|s| {
            s.text_color_hex(DIM);
        });
        let medium = style(|s| {
            s.text_font(MONTSERRAT_20);
        });
        let large = style(|s| {
            s.text_font(MONTSERRAT_48);
        });

        let title = Label::new(screen)?;
        title
            .text("Bench temperature")
            .add_style(&dim, Selector::DEFAULT);
        place(&title, Layout::TITLE);

        let value = Label::new(screen)?;
        value.text("--.-- °C").add_style(&large, Selector::DEFAULT);
        place(&value, Layout::VALUE);

        let led = Led::new(screen)?;
        led.size(24, 24);
        let (r, g, b) = ALARM;
        led.set_color(color_make(r, g, b)).off();
        place(&led, Layout::LED);

        let bar = Bar::new(screen)?;
        bar.set_range_raw(Layout::LOWEST * 100, Layout::HIGHEST * 100);
        bar.size(Layout::WIDTH, 14);
        place(&bar, Layout::BAR);

        let limit = Label::new(screen)?;
        limit
            .text(&limit_text(self.limit))
            .add_style(&medium, Selector::DEFAULT);
        place(&limit, Layout::LIMIT);

        let slider = Slider::new(screen)?;
        slider
            .set_range(Layout::LOWEST, Layout::HIGHEST)
            .set_value(self.limit.centi() / 100);
        slider.width(Layout::WIDTH);
        place(&slider, Layout::SLIDER);
        slider.bubble_events();

        let switch = Switch::new(screen)?;
        if self.armed {
            switch.add_state(ObjState::CHECKED);
        }
        place(&switch, Layout::SWITCH);
        switch.bubble_events();

        let armed = Label::new(screen)?;
        armed.text("Armed");
        place(&armed, Layout::ARMED);

        self.widgets = Some(Widgets {
            value,
            bar,
            led,
            limit,
            slider,
            switch,
            _title: title,
            _armed: armed,
            _styles: [dim, medium, large],
        });
        Ok(())
    }
    // ANCHOR_END: create

    // ANCHOR: update
    /// Runs between LVGL's timer runs: shows the sensor task's latest status, if it
    /// has published one since the last update.
    fn update(&mut self) -> Result<NavAction, WidgetError> {
        self.send_settings();
        let (Some(widgets), Some(status)) =
            (&self.widgets, self.links.status.try_take())
        else {
            return Ok(NavAction::None);
        };
        let value = status.reading.value;
        widgets.value.text(&degrees(value));
        widgets.bar.set_value_raw(value.centi(), false);
        if status.alarm {
            widgets.led.on();
        } else {
            widgets.led.off();
        }
        Ok(NavAction::None)
    }
    // ANCHOR_END: update

    // ANCHOR: on_event
    /// Runs when a widget reports an event: the slider moved or was let go, or the
    /// switch flipped.
    fn on_event(&mut self, event: &Event) -> NavAction {
        let Some(widgets) = &self.widgets else {
            return NavAction::None;
        };
        if event.matches(&widgets.slider, EventCode::VALUE_CHANGED) {
            // While the finger moves, only the label follows.
            self.limit = Temperature::from_centi(widgets.slider.get_value() * 100);
            widgets.limit.text(&limit_text(self.limit));
        } else if event.matches(&widgets.slider, EventCode::RELEASED) {
            self.unsent_limit = true;
        } else if event.matches(&widgets.switch, EventCode::VALUE_CHANGED) {
            self.armed = widgets.switch.has_state(ObjState::CHECKED);
            self.unsent_armed = true;
        }
        self.send_settings();
        NavAction::None
    }
    // ANCHOR_END: on_event
}
