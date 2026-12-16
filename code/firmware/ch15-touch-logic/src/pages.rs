//! What the gesture program shows: three of the Lab Monitor's pages, which swipes
//! turn, a long press that locks them against stray swipes, and a mark where the
//! last tap landed. The state and its picture are here, so the host tests and the
//! emulated tests check the same thing the firmware draws.

use ch11_spi_dma_display_logic::palette;
use core::fmt;
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::ascii::FONT_10X20;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{Circle, PrimitiveStyle, Rectangle};
use embedded_graphics::text::{Alignment, Text};

use crate::{Direction, Gesture};

// ANCHOR: page
/// The Lab Monitor's pages, in the order swipes visit them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Climate,
    Bench,
    Alarms,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Climate, Page::Bench, Page::Alarms];

    pub fn title(self) -> &'static str {
        match self {
            Page::Climate => "Climate",
            Page::Bench => "Bench supply",
            Page::Alarms => "Alarms",
        }
    }

    /// What the page will show once the dashboard exists (Chapter 17).
    pub fn contents(self) -> &'static str {
        match self {
            Page::Climate => "temperature, humidity",
            Page::Bench => "voltage, current",
            Page::Alarms => "active and past alarms",
        }
    }
}
// ANCHOR_END: page

// ANCHOR: response
/// What a gesture did to the pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    /// A swipe turned to this page.
    Turned(Page),
    /// A swipe that could not turn: past the first or the last page, along the
    /// wrong axis, or while the pages are locked.
    Stayed(&'static str),
    /// A long press locked or unlocked the pages.
    Locked(bool),
    /// A tap left its mark.
    Marked(Point),
}
// ANCHOR_END: response

// ANCHOR: pages
/// The pages' state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pages {
    index: usize,
    locked: bool,
    mark: Option<Point>,
}

impl Pages {
    pub const fn new() -> Self {
        Self {
            index: 0,
            locked: false,
            mark: None,
        }
    }

    pub fn page(&self) -> Page {
        Page::ALL[self.index]
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Applies a gesture. A swipe to the left shows the next page, as on a phone:
    /// the finger pushes the page out to the left.
    pub fn apply(&mut self, gesture: Gesture) -> Response {
        match gesture {
            Gesture::Swipe { .. } if self.locked => Response::Stayed("locked"),
            Gesture::Swipe { direction, .. } => {
                let next = match direction {
                    Direction::Left => self.index.checked_add(1),
                    Direction::Right => self.index.checked_sub(1),
                    Direction::Up | Direction::Down => {
                        return Response::Stayed("no pages up or down");
                    }
                };
                match next.filter(|&index| index < Page::ALL.len()) {
                    Some(index) => {
                        self.index = index;
                        self.mark = None;
                        Response::Turned(self.page())
                    }
                    None => Response::Stayed("no more pages that way"),
                }
            }
            Gesture::LongPress(_) => {
                self.locked = !self.locked;
                Response::Locked(self.locked)
            }
            Gesture::Tap(point) => {
                self.mark = Some(point);
                Response::Marked(point)
            }
        }
    }

    /// The pages drawn on a display of `size`.
    pub fn view(&self, size: Size) -> PagesView {
        PagesView { pages: *self, size }
    }
}
// ANCHOR_END: pages

impl fmt::Display for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Response::Turned(page) => {
                let number = Page::ALL.iter().position(|p| p == page).unwrap_or(0) + 1;
                write!(f, "page {number} of {}: {}", Page::ALL.len(), page.title())
            }
            Response::Stayed(why) => write!(f, "page stays: {why}"),
            Response::Locked(true) => f.write_str("pages locked"),
            Response::Locked(false) => f.write_str("pages unlocked"),
            Response::Marked(p) => write!(f, "mark at ({}, {})", p.x, p.y),
        }
    }
}

// ANCHOR: view
/// The picture of the pages: the title and contents in the middle, a dot per
/// page under them, "locked" when the pages are, and a ring at the last tap. It
/// stays inside the circle of a round panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PagesView {
    pages: Pages,
    size: Size,
}

impl PagesView {
    /// The middle of the display.
    pub fn center(&self) -> Point {
        Rectangle::new(Point::zero(), self.size).center()
    }

    /// The center of page `index`'s dot.
    pub fn dot(&self, index: usize) -> Point {
        let offset = i32::try_from(index).unwrap_or(0) - 1;
        self.center() + Point::new(offset * 40, 60)
    }

    /// Where "locked" is written, centered.
    pub fn lock_label(&self) -> Point {
        self.center() + Point::new(0, 110)
    }

    pub const DOT_DIAMETER: u32 = 20;
    pub const MARK_DIAMETER: u32 = 40;
}

impl Drawable for PagesView {
    type Color = embedded_graphics::pixelcolor::Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Self::Color>,
    {
        let Self { pages, size } = *self;
        target.fill_solid(&Rectangle::new(Point::zero(), size), palette::BACKGROUND)?;
        let center = self.center();
        let page = pages.page();
        let title = MonoTextStyle::new(&FONT_10X20, palette::TITLE);
        let label = MonoTextStyle::new(&FONT_10X20, palette::LABEL);
        Text::with_alignment(
            page.title(),
            center - Point::new(0, 40),
            title,
            Alignment::Center,
        )
        .draw(target)?;
        Text::with_alignment(page.contents(), center, label, Alignment::Center)
            .draw(target)?;

        for (index, other) in Page::ALL.into_iter().enumerate() {
            let style = if other == page {
                PrimitiveStyle::with_fill(palette::TEXT)
            } else {
                PrimitiveStyle::with_stroke(palette::LABEL, 2)
            };
            Circle::with_center(self.dot(index), Self::DOT_DIAMETER)
                .into_styled(style)
                .draw(target)?;
        }
        if pages.locked {
            let style = MonoTextStyle::new(&FONT_10X20, palette::ALARM);
            Text::with_alignment("locked", self.lock_label(), style, Alignment::Center)
                .draw(target)?;
        }
        if let Some(mark) = pages.mark {
            Circle::with_center(mark, Self::MARK_DIAMETER)
                .into_styled(PrimitiveStyle::with_stroke(palette::OK, 4))
                .draw(target)?;
        }
        Ok(())
    }
}
// ANCHOR_END: view

#[cfg(test)]
mod tests {
    use super::*;

    fn swipe(direction: Direction) -> Gesture {
        Gesture::Swipe {
            direction,
            from: Point::zero(),
            to: Point::zero(),
        }
    }

    #[test]
    fn swipes_turn_the_pages_until_they_run_out() {
        let mut pages = Pages::new();
        assert_eq!(
            pages.apply(swipe(Direction::Left)),
            Response::Turned(Page::Bench)
        );
        assert_eq!(
            pages.apply(swipe(Direction::Left)),
            Response::Turned(Page::Alarms)
        );
        assert!(matches!(
            pages.apply(swipe(Direction::Left)),
            Response::Stayed(_)
        ));
        assert_eq!(
            pages.apply(swipe(Direction::Right)),
            Response::Turned(Page::Bench)
        );
        assert!(matches!(
            pages.apply(swipe(Direction::Up)),
            Response::Stayed(_)
        ));
        assert_eq!(
            Response::Turned(Page::Bench).to_string(),
            "page 2 of 3: Bench supply"
        );
    }

    #[test]
    fn a_long_press_locks_the_pages_against_swipes() {
        let mut pages = Pages::new();
        let here = Point::new(5, 5);
        assert_eq!(
            pages.apply(Gesture::LongPress(here)),
            Response::Locked(true)
        );
        assert_eq!(
            pages.apply(swipe(Direction::Left)),
            Response::Stayed("locked")
        );
        assert_eq!(pages.page(), Page::Climate);
        assert_eq!(
            pages.apply(Gesture::LongPress(here)),
            Response::Locked(false)
        );
        assert_eq!(
            pages.apply(swipe(Direction::Left)),
            Response::Turned(Page::Bench)
        );
    }
}
