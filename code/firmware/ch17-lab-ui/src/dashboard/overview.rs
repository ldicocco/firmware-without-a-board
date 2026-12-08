//! The overview tab: the temperature large, the other three values in tiles below
//! it, the supply current on a gauge. A grid lays the tiles out.

use core::fmt::Write;

use ch17_lab_model::{Changes, Overview, Quantity};
use oxivgl::layout::{GRID_TEMPLATE_LAST, GridAlign, GridCell, grid_fr};
use oxivgl::style::Selector;
use oxivgl::widgets::{Align, Arc, Child, Label, Obj, Part, WidgetError};

use crate::theme::Theme;

// ANCHOR: grid
/// Three equal columns; the first row twice as tall as the second. LVGL keeps
/// pointers to these arrays, so they are statics.
static COLUMNS: [i32; 4] = [grid_fr(1), grid_fr(1), grid_fr(1), GRID_TEMPLATE_LAST];
static ROWS: [i32; 3] = [grid_fr(2), grid_fr(1), GRID_TEMPLATE_LAST];

/// Where each quantity's tile goes: (column, row, columns spanned).
const fn cell(quantity: Quantity) -> (i32, i32, i32) {
    match quantity {
        Quantity::Temperature => (0, 0, 3),
        Quantity::Humidity => (0, 1, 1),
        Quantity::Pressure => (1, 1, 1),
        Quantity::Current => (2, 1, 1),
    }
}
// ANCHOR_END: grid

/// The highest current the gauge shows, in mA.
const GAUGE_MA: i32 = 600;
/// The gauge's diameter in pixels.
const GAUGE: i32 = 64;

/// A tile: its panel, which turns red in alarm, and the label with its value.
struct Tile {
    panel: Obj<'static>,
    value: Label<'static>,
}

pub struct OverviewTab {
    tiles: [Tile; 4],
    clock: Label<'static>,
    gauge: Arc<'static>,
}

impl OverviewTab {
    // ANCHOR: create
    pub fn new(page: &Obj<'static>, theme: &Theme) -> Result<Self, WidgetError> {
        page.set_grid_dsc_array(&COLUMNS, &ROWS);
        let t = tile(page, theme, Quantity::Temperature)?;
        let h = tile(page, theme, Quantity::Humidity)?;
        let p = tile(page, theme, Quantity::Pressure)?;
        let c = tile(page, theme, Quantity::Current)?;

        let clock = Label::new(&t.panel)?;
        clock.text("--:--").add_style(&theme.dim, Selector::DEFAULT);
        clock.align(Align::TopRight, 0, 0);

        // The gauge sits below the current's name, and the value, in a smaller
        // font than the other tiles', below the gauge.
        let gauge = Arc::new(&c.panel)?;
        gauge.size(GAUGE, GAUGE).align(Align::TopMid, 0, 22);
        gauge.set_bg_angles(135, 45).set_rotation(0);
        gauge.set_range_raw(0, GAUGE_MA);
        gauge.remove_style(None, Part::Knob).remove_clickable();
        gauge.add_style(&theme.track, Selector::DEFAULT);
        gauge.add_style(&theme.gauge, Part::Indicator);
        c.value.add_style(&theme.medium, Selector::DEFAULT);
        c.value.align(Align::BottomMid, 0, 0);
        Ok(Self {
            tiles: [t, h, p, c],
            clock,
            gauge,
        })
    }
    // ANCHOR_END: create

    // ANCHOR: apply
    /// Changes the widgets that `changes` names, to show `overview`.
    pub fn apply(&self, overview: &Overview, changes: Changes, theme: &Theme) {
        for (tile, quantity) in self.tiles.iter().zip(Quantity::ALL) {
            let q = quantity as usize;
            if changes.contains(Changes::value(quantity)) {
                let mut text = heapless::String::<16>::new();
                let _ = write!(text, "{}", overview.values[q]);
                tile.value.text(&text);
                if quantity == Quantity::Current {
                    self.gauge.set_value_raw(overview.values[q].digits());
                }
            }
            if changes.contains(Changes::alert(quantity)) {
                if overview.alert[q] {
                    tile.panel.add_style(&theme.alert, Selector::DEFAULT);
                } else {
                    tile.panel
                        .remove_style(Some(&theme.alert), Selector::DEFAULT);
                }
            }
        }
        if changes.contains(Changes::CLOCK) {
            let mut text = heapless::String::<8>::new();
            let _ = write!(text, "{}", overview.minute);
            self.clock.text(&text);
        }
    }
    // ANCHOR_END: apply
}

/// A tile for `quantity` in its grid cell: a panel with the quantity's name at
/// the top and its value below.
fn tile(
    page: &Obj<'static>,
    theme: &Theme,
    quantity: Quantity,
) -> Result<Tile, WidgetError> {
    let (column, row, span) = cell(quantity);
    let panel = Obj::new(page)?;
    panel
        .add_style(&theme.tile, Selector::DEFAULT)
        .remove_scrollable();
    panel.set_grid_cell(
        GridCell::new(GridAlign::Stretch, column, span),
        GridCell::new(GridAlign::Stretch, row, 1),
    );
    let name = Child::new(Label::new(&panel)?);
    name.text(quantity.name())
        .add_style(&theme.dim, Selector::DEFAULT);
    name.align(Align::TopLeft, 0, 0);
    let value = Label::new(&panel)?;
    value.text("--");
    let font = match quantity {
        Quantity::Temperature => &theme.hero,
        _ => &theme.large,
    };
    value
        .add_style(font, Selector::DEFAULT)
        .align(Align::Center, 0, 8);
    Ok(Tile { panel, value })
}
