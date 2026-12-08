//! The status ring: Chapter 12's ring of LEDs, drawn by the panel. An outline
//! as large as the screen, square or round, on top of everything else and
//! deaf to touch, in one of `lab-core`'s colors.

use lab_core::{Ring, Shape};
use oxivgl::style::{Selector, Style, StyleBuilder};
use oxivgl::widgets::{Obj, WidgetError};

/// The outline's width, in pixels.
const WIDTH: i16 = 8;

// ANCHOR: ring
pub struct StatusRing {
    outline: Obj<'static>,
    /// One style per color, built once: changing the color swaps a style
    /// rather than setting a property, which would cost LVGL's pool.
    colors: [(Ring, Style); 6],
    shown: Option<Ring>,
}

impl StatusRing {
    /// An outline around a panel of `size` pixels: a circle on a round
    /// panel, the panel's edge on a square one.
    pub fn new(
        screen: &Obj<'static>,
        shape: Shape,
        size: (i32, i32),
    ) -> Result<Self, WidgetError> {
        let look = style(|s| {
            s.bg_opa(0).border_width(WIDTH).border_opa(255);
            match shape {
                Shape::Round => s.radius_circle(),
                Shape::Square => s.radius(0),
            };
        });
        let outline = Obj::new(screen)?;
        outline
            .remove_style_all()
            .remove_clickable()
            .remove_scrollable();
        outline.add_style(&look, Selector::DEFAULT);
        let (w, h) = size;
        outline.size(w, h).pos(0, 0);
        let colors = Ring::ALL.map(|ring| {
            let color = style(|s| {
                s.border_color_hex(ring.rgb());
            });
            (ring, color)
        });
        Ok(Self {
            outline,
            colors,
            shown: None,
        })
    }

    /// Shows `ring`'s color, if it is not the one shown.
    pub fn show(&mut self, ring: Ring) {
        if self.shown == Some(ring) {
            return;
        }
        let find = |wanted| self.colors.iter().find(|(ring, _)| *ring == wanted);
        if let Some((_, old)) = self.shown.and_then(find) {
            self.outline.remove_style(Some(old), Selector::DEFAULT);
        }
        if let Some((_, new)) = find(ring) {
            self.outline.add_style(new, Selector::DEFAULT);
        }
        self.shown = Some(ring);
    }
}
// ANCHOR_END: ring

/// A style with the properties `set` gives it.
pub(crate) fn style(set: impl FnOnce(&mut StyleBuilder)) -> Style {
    let mut builder = StyleBuilder::new();
    set(&mut builder);
    builder.build()
}
