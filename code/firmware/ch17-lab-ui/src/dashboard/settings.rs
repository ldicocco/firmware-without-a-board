//! The settings tab: the temperature alarm's limit, typed on LVGL's on-screen
//! keypad, and a switch that arms the alarms.

use core::fmt::Write;

use ch06_sensor_pipeline_logic::Temperature;
use ch17_lab_model::{Command, LabState, parse_limit};
use oxivgl::enums::{EventCode, ObjState};
use oxivgl::event::Event;
use oxivgl::style::Selector;
use oxivgl::widgets::{
    Align, Child, Keyboard, KeyboardMode, Label, Obj, Switch, Textarea, WidgetError,
};

use crate::theme::Theme;

/// The limits a user may type, in hundredths of a degree.
const ALLOWED: core::ops::RangeInclusive<i32> = 1500..=4500;

pub struct SettingsTab {
    entry: Textarea<'static>,
    keypad: Keyboard<'static>,
    status: Label<'static>,
    armed: Switch<'static>,
    /// The limit and arming the lab task last published.
    shown: Option<(i32, bool)>,
}

impl SettingsTab {
    // ANCHOR: create
    pub fn new(page: &Obj<'static>, theme: &Theme) -> Result<Self, WidgetError> {
        let caption = Child::new(Label::new(page)?);
        caption
            .text("Alarm above")
            .add_style(&theme.medium, Selector::DEFAULT);
        caption.align(Align::TopLeft, 4, 12);

        // One line of digits and a point, five characters at most.
        let entry = Textarea::new(page)?;
        entry
            .set_one_line(true)
            .set_accepted_chars(c"0123456789.")
            .set_max_length(5);
        entry.width(120).align(Align::TopLeft, 140, 0);
        let unit = Child::new(Label::new(page)?);
        unit.text("°C").add_style(&theme.medium, Selector::DEFAULT);
        unit.align(Align::TopLeft, 270, 12);

        let armed = Switch::new(page)?;
        armed.align(Align::TopRight, -84, 8);
        armed.bubble_events();
        let label = Child::new(Label::new(page)?);
        label
            .text("Armed")
            .add_style(&theme.medium, Selector::DEFAULT);
        label.align(Align::TopRight, 0, 12);

        let status = Label::new(page)?;
        status.text("").add_style(&theme.dim, Selector::DEFAULT);
        status.align(Align::TopLeft, 4, 60);

        // LVGL's keypad types into the entry; its ✓ key sends READY.
        let keypad = Keyboard::new(page)?;
        keypad.set_mode(KeyboardMode::Number).set_textarea(&entry);
        keypad.height(220);
        keypad.bubble_events();
        Ok(Self {
            entry,
            keypad,
            status,
            armed,
            shown: None,
        })
    }
    // ANCHOR_END: create

    // ANCHOR: show
    /// Shows the settings the lab task holds: what it applied, not what was typed.
    pub fn show(&mut self, state: &LabState) {
        if self.shown == Some((state.limit, state.armed)) {
            return;
        }
        self.shown = Some((state.limit, state.armed));
        let limit = Temperature::from_centi(state.limit);
        let mut placeholder = heapless::String::<8>::new();
        let _ = write!(
            placeholder,
            "{}.{}",
            state.limit / 100,
            state.limit % 100 / 10
        );
        self.entry.set_placeholder_text(&placeholder);
        let mut text = heapless::String::<40>::new();
        let _ = write!(text, "Alarm above {limit}");
        self.status.text(&text);
        if state.armed {
            self.armed.add_state(ObjState::CHECKED);
        } else {
            self.armed.remove_state(ObjState::CHECKED);
        }
    }
    // ANCHOR_END: show

    // ANCHOR: on_event
    /// What `event` asks the lab task to do, if anything: a typed limit when the
    /// ✓ key is pressed, or the switch's new position.
    pub fn on_event(&mut self, event: &Event) -> Option<Command> {
        if event.matches(&*self.armed, EventCode::VALUE_CHANGED) {
            return Some(Command::Armed(self.armed.has_state(ObjState::CHECKED)));
        }
        if !event.matches(&*self.keypad, EventCode::READY) {
            return None;
        }
        let typed = self.entry.get_text().unwrap_or("");
        match parse_limit(typed, ALLOWED) {
            Ok(limit) => {
                self.entry.set_text("");
                // The lab task's state will say when it has applied it.
                self.shown = None;
                Some(Command::Limit(limit))
            }
            Err(error) => {
                let mut text = heapless::String::<40>::new();
                let _ = write!(text, "{typed}: {error}");
                self.status.text(&text);
                None
            }
        }
    }
    // ANCHOR_END: on_event
}
