//! The alarms tab: the log as a list, newest first. A tap on an alarm acknowledges
//! it; the lab task decides, and the list shows what it decided.

use core::fmt::Write;

use ch17_lab_model::{Alarm, AlarmId, LOG};
use oxivgl::enums::{EventCode, ObjFlag};
use oxivgl::event::Event;
use oxivgl::style::{Selector, lv_pct};
use oxivgl::symbols;
use oxivgl::widgets::{
    Align, AsLvHandle, Button, Child, Label, List, Obj, WidgetError,
};

use crate::theme::Theme;

pub struct AlarmsTab {
    list: List<'static>,
    empty: Label<'static>,
    /// Each row's button and the alarm it shows.
    rows: heapless::Vec<(Child<Button<'static>>, AlarmId), LOG>,
    /// What the list shows now.
    shown: heapless::Vec<Alarm, LOG>,
}

impl AlarmsTab {
    pub fn new(page: &Obj<'static>, theme: &Theme) -> Result<Self, WidgetError> {
        let list = List::new(page)?;
        list.size(lv_pct(100), lv_pct(100));
        let empty = Label::new(page)?;
        empty
            .text("No alarms")
            .add_style(&theme.dim, Selector::DEFAULT);
        empty.align(Align::Center, 0, 0);
        Ok(Self {
            list,
            empty,
            rows: heapless::Vec::new(),
            shown: heapless::Vec::new(),
        })
    }

    /// The list's object, where its rows' taps arrive.
    pub fn list(&self) -> &List<'static> {
        &self.list
    }

    // ANCHOR: show
    /// Shows `alarms`, if they differ from what the list shows: alarms change a
    /// few times an hour, so the list is built again rather than edited.
    pub fn show(&mut self, alarms: &[Alarm], theme: &Theme) {
        if self.shown == alarms {
            return;
        }
        self.rows.clear();
        self.list.clean();
        for alarm in alarms {
            let icon = if alarm.acknowledged {
                &symbols::OK
            } else {
                &symbols::WARNING
            };
            let mut text = heapless::String::<48>::new();
            let _ = write!(text, "{alarm}");
            if alarm.cleared {
                let _ = text.push_str(", cleared");
            }
            let row = self.list.add_button(Some(icon), &text);
            if !alarm.acknowledged {
                row.add_style(&theme.unseen, Selector::DEFAULT);
            }
            // The tap goes up to the list, where the view listens.
            row.bubble_events();
            let _ = self.rows.push((row, alarm.id));
        }
        self.shown = alarms.iter().copied().collect();
        if alarms.is_empty() {
            self.empty.remove_flag(ObjFlag::HIDDEN);
        } else {
            self.empty.add_flag(ObjFlag::HIDDEN);
        }
    }
    // ANCHOR_END: show

    // ANCHOR: clicked
    /// The alarm whose row `event` tapped, if it is not acknowledged yet.
    pub fn clicked(&self, event: &Event) -> Option<AlarmId> {
        if event.code() != EventCode::CLICKED {
            return None;
        }
        let target = event.target_handle();
        let (_, id) = self
            .rows
            .iter()
            .find(|(row, _)| row.lv_handle() == target)?;
        let alarm = self.shown.iter().find(|alarm| alarm.id == *id)?;
        (!alarm.acknowledged).then_some(*id)
    }
    // ANCHOR_END: clicked
}
