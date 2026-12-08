//! The bench's tilt, in one line in the corner of the temperature card, on a
//! board with a tilt sensor.

use core::fmt::Write;

use lab_core::Tilt;
use lab_core::links::TiltSignal;
use oxivgl::fonts::MONTSERRAT_14;
use oxivgl::style::{Selector, Style};
use oxivgl::widgets::{Align, Label, Obj, WidgetError};

use crate::ring::style;

/// The dashboard's small print.
const DIM: u32 = 0x8b_95_a1;
/// Orange, as the ring's raised alarm: worth a look, not an alarm.
const OFF_LEVEL: u32 = 0xff_98_00;

// ANCHOR: tilt_line
pub struct TiltLine {
    label: Label<'static>,
    off_level: Style,
    shown: Option<Tilt>,
}

impl TiltLine {
    /// The line, empty until the first reading, at the bottom left of the
    /// dashboard's temperature card.
    pub fn new(screen: &Obj<'static>) -> Result<Self, WidgetError> {
        let look = style(|s| {
            s.text_font(MONTSERRAT_14).text_color_hex(DIM);
        });
        let label = Label::new(screen)?;
        label.add_style(&look, Selector::DEFAULT);
        label.text("");
        label.align(Align::TopLeft, 20, 244);
        Ok(Self {
            label,
            off_level: style(|s| {
                s.text_color_hex(OFF_LEVEL);
            }),
            shown: None,
        })
    }

    /// Shows the newest tilt, if there is one and it is not the one shown.
    pub fn update(&mut self, tilt: &TiltSignal) {
        let Some(tilt) = tilt.try_take().filter(|&tilt| self.shown != Some(tilt))
        else {
            return;
        };
        let mut line = heapless::String::<32>::new();
        // 32 bytes hold the longest line, "Bench tilted 180.0°".
        let _ = write!(line, "Bench {tilt}");
        self.label.text(&line);
        if self.shown.map(Tilt::is_level) != Some(tilt.is_level()) {
            self.label
                .remove_style(Some(&self.off_level), Selector::DEFAULT);
            if !tilt.is_level() {
                self.label.add_style(&self.off_level, Selector::DEFAULT);
            }
        }
        self.shown = Some(tilt);
    }
}
// ANCHOR_END: tilt_line
