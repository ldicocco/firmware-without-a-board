//! The round panel's face. A round panel has no corners for tabs, so the face
//! shows one screen: the lab's clock, the temperature large, the other three
//! readings small, and the newest alarm, which a tap anywhere acknowledges.

use core::fmt::Write;
use core::iter;

use ch17_lab_model::{Alarm, Command, LabState, Quantity, Readings};
use ch17_lab_ui::Links;
use oxivgl::enums::EventCode;
use oxivgl::event::Event;
use oxivgl::fonts::{MONTSERRAT_14, MONTSERRAT_20, MONTSERRAT_28, MONTSERRAT_48};
use oxivgl::style::{Selector, Style};
use oxivgl::view::{NavAction, View, register_event_on};
use oxivgl::widgets::{Align, AsLvHandle, Label, Obj, TextAlign, WidgetError};

use crate::ring::style;

/// The face's colors: the dashboard's accent, white, the small print's grey,
/// and the alarm's red.
const ACCENT: u32 = 0x18_c8_ff;
const WHITE: u32 = 0xff_ff_ff;
const DIM: u32 = 0x8b_95_a1;
const RED: u32 = 0xff_6b_6b;

// ANCHOR: face
/// The labels the face changes, and those it only keeps alive.
struct Widgets {
    clock: Label<'static>,
    temperature: Label<'static>,
    others: [(Quantity, Label<'static>); 3],
    alarm: Label<'static>,
    _title: Label<'static>,
    _board: Label<'static>,
    /// The alarm line's two looks.
    unseen: Style,
    seen: Style,
}

pub struct RoundFace {
    links: Links,
    /// The board's line at the bottom of the face.
    board: &'static str,
    latest: Option<Readings>,
    state: LabState,
    widgets: Option<Widgets>,
}
// ANCHOR_END: face

impl RoundFace {
    pub fn new(links: Links, board: &'static str) -> Self {
        Self {
            state: links.initial.clone(),
            latest: links.history.latest().copied(),
            links,
            board,
            widgets: None,
        }
    }
}

/// A centered text style in `font` and `hex`.
fn text(font: oxivgl::fonts::Font, hex: u32) -> Style {
    style(|s| {
        s.text_font(font)
            .text_color_hex(hex)
            .text_align(TextAlign::Center);
    })
}

fn label(
    parent: &Obj<'static>,
    look: &Style,
    (x, y): (i32, i32),
) -> Result<Label<'static>, WidgetError> {
    let label = Label::new(parent)?;
    label.add_style(look, Selector::DEFAULT);
    label.align(Align::Center, x, y);
    Ok(label)
}

impl View for RoundFace {
    // ANCHOR: create
    fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
        let black = style(|s| {
            s.bg_color_hex(0).bg_opa(255);
        });
        screen
            .add_style(&black, Selector::DEFAULT)
            .remove_scrollable();
        let title = label(screen, &text(MONTSERRAT_20, ACCENT), (0, -160))?;
        title.text("Lab Monitor");
        let clock = label(screen, &text(MONTSERRAT_28, DIM), (0, -112))?;
        let temperature = label(screen, &text(MONTSERRAT_48, WHITE), (0, -45))?;
        let small = text(MONTSERRAT_20, WHITE);
        let others = [
            (Quantity::Humidity, label(screen, &small, (-120, 25))?),
            (Quantity::Pressure, label(screen, &small, (0, 25))?),
            (Quantity::Current, label(screen, &small, (120, 25))?),
        ];
        let alarm = label(screen, &text(MONTSERRAT_20, WHITE), (0, 105))?;
        let board = label(screen, &text(MONTSERRAT_14, DIM), (0, 185))?;
        board.text(self.board);
        self.widgets = Some(Widgets {
            clock,
            temperature,
            others,
            alarm,
            _title: title,
            _board: board,
            unseen: style(|s| {
                s.text_color_hex(RED);
            }),
            seen: style(|s| {
                s.text_color_hex(DIM);
            }),
        });
        self.show_readings();
        self.show_alarm();
        Ok(())
    }
    // ANCHOR_END: create

    fn register_events_on(&mut self, screen: &Obj<'static>) {
        register_event_on(self, screen.lv_handle());
    }

    // ANCHOR: update
    fn update(&mut self) -> Result<NavAction, WidgetError> {
        // Only the newest of the readings that wait is shown.
        let newest = iter::from_fn(|| self.links.readings.try_receive().ok()).last();
        if newest.is_some() {
            self.latest = newest;
            self.show_readings();
        }
        if let Some(state) = self.links.state.try_take() {
            self.state = state;
            self.show_alarm();
        }
        // No thermal image on this face: the newest frame is dropped.
        let _ = self.links.thermal.try_take();
        Ok(NavAction::None)
    }

    /// A tap anywhere acknowledges the newest alarm nobody has seen.
    fn on_event(&mut self, event: &Event) -> NavAction {
        if event.code() == EventCode::CLICKED
            && let Some(alarm) = unseen(&self.state)
        {
            // A full channel drops the tap: the user can tap again.
            let _ = self.links.commands.try_send(Command::Acknowledge(alarm.id));
        }
        NavAction::None
    }
    // ANCHOR_END: update
}

/// The newest alarm nobody has acknowledged.
fn unseen(state: &LabState) -> Option<&Alarm> {
    state.alarms.iter().find(|alarm| !alarm.acknowledged)
}

impl RoundFace {
    fn show_readings(&self) {
        let (Some(widgets), Some(readings)) = (&self.widgets, &self.latest) else {
            return;
        };
        let mut line = heapless::String::<16>::new();
        let _ = write!(line, "{}", readings.minute);
        widgets.clock.text(&line);
        line.clear();
        let _ = write!(
            line,
            "{}",
            Quantity::Temperature.show(readings[Quantity::Temperature])
        );
        widgets.temperature.text(&line);
        for (quantity, label) in &widgets.others {
            line.clear();
            let _ = write!(line, "{}", quantity.show(readings[*quantity]));
            label.text(&line);
        }
    }

    /// The newest alarm still raised or not yet seen; nothing when all is
    /// quiet.
    fn show_alarm(&self) {
        let Some(widgets) = &self.widgets else {
            return;
        };
        let newest = self
            .state
            .alarms
            .iter()
            .find(|alarm| !alarm.cleared || !alarm.acknowledged);
        let mut line = heapless::String::<64>::new();
        if let Some(alarm) = newest {
            let value = alarm.quantity.show(alarm.value);
            let _ = write!(
                line,
                "{} {value} at {}",
                alarm.quantity.name(),
                alarm.raised_at
            );
            let (look, other, hint) = if alarm.acknowledged {
                (&widgets.seen, &widgets.unseen, "")
            } else {
                (&widgets.unseen, &widgets.seen, "\ntap to acknowledge")
            };
            let _ = line.push_str(hint);
            widgets.alarm.remove_style(Some(other), Selector::DEFAULT);
            widgets.alarm.remove_style(Some(look), Selector::DEFAULT);
            widgets.alarm.add_style(look, Selector::DEFAULT);
        }
        widgets.alarm.text(&line);
    }
}
