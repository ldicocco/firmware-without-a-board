//! The Lab Monitor's dashboard: five tabs, their bar at the bottom where a thumb
//! reaches it. The view keeps the overview's view model and changes only what it
//! says changed.

mod alarms;
mod history;
mod overview;
mod settings;
mod thermal;

use core::fmt::Write;

use ch17_lab_model::{Changes, Command, LabState, Overview, Readings};
use heapless::Deque;
use oxivgl::enums::ObjFlag;
use oxivgl::event::Event;
use oxivgl::style::Selector;
use oxivgl::view::{NavAction, View, register_event_on};
use oxivgl::widgets::{Align, AsLvHandle, DdDir, Label, Obj, Tabview, WidgetError};

use self::alarms::AlarmsTab;
use self::history::HistoryTab;
use self::overview::OverviewTab;
use self::settings::SettingsTab;
use self::thermal::ThermalTab;
use crate::links::Links;
use crate::theme::Theme;

// ANCHOR: tabs
/// The tabs, in the order of their buttons.
pub const TABS: [&str; 5] = ["Overview", "History", "Thermal", "Alarms", "Settings"];
/// The tab bar's height, in pixels: a fingertip and a margin.
pub const TAB_BAR: i32 = 56;

/// The widgets, once `create` has built them.
struct Tabs {
    theme: Theme,
    /// Kept for its object: dropping it would delete the tabs and all on them.
    _view: Tabview<'static>,
    overview: OverviewTab,
    history: HistoryTab,
    thermal: ThermalTab,
    alarms: AlarmsTab,
    settings: SettingsTab,
    /// The number of unacknowledged alarms, on the alarm tab's button.
    badge: Label<'static>,
    /// Where events from inside the tabs arrive: the alarm list and the
    /// settings page.
    listeners: [*mut oxivgl_sys::lv_obj_t; 2],
}
// ANCHOR_END: tabs

// ANCHOR: dashboard
pub struct Dashboard {
    links: Links,
    /// The overview as it is on the panel now.
    shown: Overview,
    latest: Option<Readings>,
    state: LabState,
    /// Commands the channel had no room for yet, oldest first.
    unsent: Deque<Command, 4>,
    tabs: Option<Tabs>,
}
// ANCHOR_END: dashboard

impl Dashboard {
    pub fn new(links: Links) -> Self {
        Self {
            state: links.initial.clone(),
            links,
            shown: Overview::default(),
            latest: None,
            unsent: Deque::new(),
            tabs: None,
        }
    }

    /// Queues a command and sends what the channel takes. A full queue drops the
    /// newest: the user can tap again.
    fn send(&mut self, command: Option<Command>) {
        if let Some(command) = command {
            let _ = self.unsent.push_back(command);
        }
        while let Some(&command) = self.unsent.front() {
            if self.links.commands.try_send(command).is_err() {
                break;
            }
            self.unsent.pop_front();
        }
    }
}

impl View for Dashboard {
    // ANCHOR: create
    fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
        let theme = Theme::new();
        let view = Tabview::new(screen)?;
        view.set_tab_bar_position(DdDir::Bottom)
            .set_tab_bar_size(TAB_BAR);
        let [overview, history, thermal, alarms, settings] =
            TABS.map(|name| view.add_tab(name));
        for page in [&overview, &history, &thermal, &alarms, &settings] {
            page.add_style(&theme.page, Selector::DEFAULT);
        }

        let alarms = AlarmsTab::new(&alarms, &theme)?;
        let listeners = [alarms.list().lv_handle(), settings.lv_handle()];
        let badge = badge(&view, &theme)?;
        self.tabs = Some(Tabs {
            overview: OverviewTab::new(&overview, &theme)?,
            history: HistoryTab::new(&history, &theme, &self.links.history)?,
            thermal: ThermalTab::new(&thermal, &theme)?,
            alarms,
            settings: SettingsTab::new(&settings, &theme)?,
            badge,
            listeners,
            _view: view,
            theme,
        });
        self.show_state();
        Ok(())
    }
    // ANCHOR_END: create

    // ANCHOR: listen
    /// Listens on the screen, as every view does, and on the two objects that
    /// the dashboard's controls report to: one level up, not all the way.
    fn register_events_on(&mut self, screen: &Obj<'static>) {
        register_event_on(self, screen.lv_handle());
        let listeners = self.tabs.as_ref().map(|tabs| tabs.listeners);
        for listener in listeners.into_iter().flatten() {
            register_event_on(self, listener);
        }
    }
    // ANCHOR_END: listen

    // ANCHOR: update
    /// Runs between LVGL's timer runs: takes what the lab task published since
    /// the last update and changes the widgets that show it.
    fn update(&mut self) -> Result<NavAction, WidgetError> {
        self.send(None);
        let mut changed = false;
        while let Ok(readings) = self.links.readings.try_receive() {
            if let Some(tabs) = &self.tabs {
                tabs.history.push(&readings);
            }
            self.latest = Some(readings);
            changed = true;
        }
        if let Some(state) = self.links.state.try_take() {
            self.state = state;
            self.show_state();
            changed = true;
        }
        if changed {
            self.show_overview();
        }
        if let Some(frame) = self.links.thermal.try_take()
            && let Some(tabs) = &mut self.tabs
        {
            tabs.thermal.show(&frame);
        }
        Ok(NavAction::None)
    }
    // ANCHOR_END: update

    // ANCHOR: on_event
    fn on_event(&mut self, event: &Event) -> NavAction {
        let Some(tabs) = &mut self.tabs else {
            return NavAction::None;
        };
        let command = tabs
            .alarms
            .clicked(event)
            .map(Command::Acknowledge)
            .or_else(|| tabs.settings.on_event(event));
        self.send(command);
        NavAction::None
    }
    // ANCHOR_END: on_event
}

impl Dashboard {
    // ANCHOR: show_overview
    /// Compares the overview on the panel with the newest one and changes what
    /// differs; then reports LVGL's pool, which only this task may read.
    fn show_overview(&mut self) {
        let (Some(tabs), Some(readings)) = (&self.tabs, &self.latest) else {
            return;
        };
        let newer = Overview::new(readings, &self.state);
        let changes = self.shown.changes(&newer);
        tabs.overview.apply(&newer, changes, &tabs.theme);
        if changes.contains(Changes::BADGE) {
            show_badge(&tabs.badge, newer.unacknowledged);
        }
        self.shown = newer;
        self.links.pool.signal(ch16_lab_ui::pool());
    }
    // ANCHOR_END: show_overview

    /// Shows the lab task's alarms and settings on their tabs.
    fn show_state(&mut self) {
        if let Some(tabs) = &mut self.tabs {
            tabs.alarms.show(&self.state.alarms, &tabs.theme);
            tabs.settings.show(&self.state);
        }
    }
}

/// A red count in the alarm tab's button, hidden while it is zero.
fn badge(
    view: &Tabview<'static>,
    theme: &Theme,
) -> Result<Label<'static>, WidgetError> {
    let bar = view.get_tab_bar();
    let alarms = bar.get_child(3).ok_or(WidgetError::LvglNullPointer)?;
    let badge = Label::new(&*alarms)?;
    badge.add_style(&theme.badge, Selector::DEFAULT);
    badge
        .add_flag(ObjFlag::IGNORE_LAYOUT)
        .align(Align::TopRight, -4, 2);
    show_badge(&badge, 0);
    Ok(badge)
}

fn show_badge(badge: &Label<'static>, count: usize) {
    if count == 0 {
        badge.add_flag(ObjFlag::HIDDEN);
        return;
    }
    let mut text = heapless::String::<4>::new();
    let _ = write!(text, "{count}");
    badge.text(&text).remove_flag(ObjFlag::HIDDEN);
}
