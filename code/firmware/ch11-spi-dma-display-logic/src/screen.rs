//! The first screen: a title bar and three tiles in a column, centered on the panel.

use ch06_sensor_pipeline_logic::{Reading, Temperature};
use core::fmt::Write;
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::iso_8859_1::{FONT_7X13, FONT_10X20};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle, RoundedRectangle};
use embedded_graphics::text::{Alignment, Baseline, Text, TextStyleBuilder};
use heapless::String;

/// The screen's colors.
pub mod palette {
    use embedded_graphics::pixelcolor::{Rgb565, WebColors};
    use embedded_graphics::prelude::RgbColor;

    pub const BACKGROUND: Rgb565 = Rgb565::BLACK;
    pub const TITLE: Rgb565 = Rgb565::CSS_STEEL_BLUE;
    pub const TILE: Rgb565 = Rgb565::new(5, 10, 5);
    pub const OK: Rgb565 = Rgb565::CSS_FOREST_GREEN;
    pub const ALARM: Rgb565 = Rgb565::CSS_FIRE_BRICK;
    pub const LABEL: Rgb565 = Rgb565::CSS_LIGHT_GRAY;
    pub const TEXT: Rgb565 = Rgb565::WHITE;
}

// ANCHOR: values
/// What the screen shows: the latest filtered reading, the highest value so far, and
/// whether the alarm is raised. The display task keeps the last `Values` it drew and
/// redraws only the tiles whose part of it changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Values {
    pub reading: Reading,
    pub highest: Temperature,
    pub alarm: bool,
}

/// The screen's tiles, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Temperature,
    Highest,
    Alarm,
}

impl Tile {
    pub const ALL: [Tile; 3] = [Tile::Temperature, Tile::Highest, Tile::Alarm];

    /// The tile's row on the screen, from 0 at the top: also its index in `ALL`.
    pub const fn row(self) -> usize {
        match self {
            Tile::Temperature => 0,
            Tile::Highest => 1,
            Tile::Alarm => 2,
        }
    }

    /// Whether this tile shows something that differs between `old` and `new`.
    fn differs(self, old: &Values, new: &Values) -> bool {
        match self {
            Tile::Temperature => old.reading != new.reading,
            Tile::Highest => old.highest != new.highest,
            Tile::Alarm => old.alarm != new.alarm,
        }
    }
}

/// The tiles to redraw when `new` replaces `old`: all of them on the first draw.
pub fn changed_tiles<'a>(
    old: Option<&'a Values>,
    new: &'a Values,
) -> impl Iterator<Item = Tile> + 'a {
    Tile::ALL
        .into_iter()
        .filter(move |tile| old.is_none_or(|old| tile.differs(old, new)))
}
// ANCHOR_END: values

// ANCHOR: layout
/// Where everything goes: a column 220 pixels wide, a 40-pixel title and three
/// 70-pixel tiles 10 pixels apart, centered on the panel. The column fits a
/// 240 × 320 ILI9341 and the circle a 480 × 480 round AMOLED shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    origin: Point,
}

impl Layout {
    pub const TITLE: Size = Size::new(220, 40);
    pub const TILE: Size = Size::new(220, 70);
    pub const GAP: u32 = 10;
    /// The whole column: the title, then a gap and a tile, three times.
    pub const COLUMN: Size = Size::new(
        Self::TITLE.width,
        Self::TITLE.height + 3 * (Self::GAP + Self::TILE.height),
    );

    /// The layout for a panel of `display` pixels, or `None` if the column does not fit.
    pub fn new(display: Size) -> Option<Self> {
        let spare_x = display.width.checked_sub(Self::COLUMN.width)?;
        let spare_y = display.height.checked_sub(Self::COLUMN.height)?;
        let origin = Point::new(
            i32::try_from(spare_x / 2).ok()?,
            i32::try_from(spare_y / 2).ok()?,
        );
        Some(Self { origin })
    }

    /// The title bar's place on the panel.
    pub fn title(&self) -> Rectangle {
        Rectangle::new(self.origin, Self::TITLE)
    }

    /// A tile's place on the panel.
    pub fn tile(&self, tile: Tile) -> Rectangle {
        let step = Self::GAP + Self::TILE.height;
        let row = u32::try_from(tile.row()).unwrap_or_default();
        let top = Self::TITLE.height + Self::GAP + row * step;
        Rectangle::new(self.origin + Size::new(0, top), Self::TILE)
    }
}
// ANCHOR_END: layout

// ANCHOR: title
/// The title bar, drawn with its top left corner at (0, 0) of the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Title;

impl Drawable for Title {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        Rectangle::new(Point::zero(), Layout::TITLE)
            .into_styled(PrimitiveStyle::with_fill(palette::TITLE))
            .draw(target)?;
        let style = MonoTextStyle::new(&FONT_10X20, palette::TEXT);
        let left_middle = Point::zero() + Size::new(10, Layout::TITLE.height / 2);
        Text::with_baseline("Lab Monitor", left_middle, style, Baseline::Middle)
            .draw(target)?;
        Ok(())
    }
}
// ANCHOR_END: title

// ANCHOR: tile
/// One tile showing `values`, drawn with its top left corner at (0, 0) of the
/// target: a rounded panel, a label, and a value in a large font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileView {
    pub tile: Tile,
    pub values: Values,
}

impl Drawable for TileView {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let Self { tile, values } = *self;
        let mut value: String<24> = String::new();
        let (label, fill) = match tile {
            Tile::Temperature => {
                write!(value, "{}", values.reading.value).ok();
                ("Temperature", palette::TILE)
            }
            Tile::Highest => {
                write!(value, "{}", values.highest).ok();
                ("Highest", palette::TILE)
            }
            Tile::Alarm if values.alarm => {
                value.push_str("ALARM").ok();
                ("Alarm", palette::ALARM)
            }
            Tile::Alarm => {
                value.push_str("OK").ok();
                ("Alarm", palette::OK)
            }
        };

        let area = Rectangle::new(Point::zero(), Layout::TILE);
        area.into_styled(PrimitiveStyle::with_fill(palette::BACKGROUND))
            .draw(target)?;
        RoundedRectangle::with_equal_corners(area, Size::new(8, 8))
            .into_styled(PrimitiveStyle::with_fill(fill))
            .draw(target)?;

        let small = MonoTextStyle::new(&FONT_7X13, palette::LABEL);
        let large = MonoTextStyle::new(&FONT_10X20, palette::TEXT);
        Text::with_baseline(label, Point::new(10, 8), small, Baseline::Top)
            .draw(target)?;
        Text::with_baseline(&value, Point::new(10, 32), large, Baseline::Top)
            .draw(target)?;

        if tile == Tile::Temperature {
            let mut when: String<24> = String::new();
            write!(when, "at {} ms", values.reading.at_ms).ok();
            let right = TextStyleBuilder::new()
                .alignment(Alignment::Right)
                .baseline(Baseline::Top)
                .build();
            Text::with_text_style(&when, Point::new(210, 8), small, right)
                .draw(target)?;
        }
        Ok(())
    }
}
// ANCHOR_END: tile

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Canvas;

    fn values(centi: i32, at_ms: u32, alarm: bool) -> Values {
        let value = Temperature::from_centi(centi);
        Values {
            reading: Reading { at_ms, value },
            highest: value,
            alarm,
        }
    }

    #[test]
    fn the_column_is_centered_on_both_panels() {
        let ili9341 = Layout::new(Size::new(240, 320)).expect("fits");
        assert_eq!(ili9341.title().top_left, Point::new(10, 20));
        assert_eq!(
            ili9341.tile(Tile::Alarm).bottom_right(),
            Some(Point::new(229, 299))
        );

        let co5300 = Layout::new(Size::new(480, 480)).expect("fits");
        assert_eq!(co5300.title().top_left, Point::new(130, 100));
    }

    #[test]
    fn the_column_stays_inside_the_round_panel() {
        let layout = Layout::new(Size::new(480, 480)).expect("fits");
        let corners = [
            layout.title().top_left,
            layout.tile(Tile::Alarm).bottom_right().expect("not empty"),
        ];
        for corner in corners {
            let (dx, dy) = (corner.x - 240, corner.y - 240);
            assert!(dx * dx + dy * dy < 240 * 240, "{corner:?} is outside");
        }
    }

    #[test]
    fn a_panel_too_small_has_no_layout() {
        assert_eq!(Layout::new(Size::new(219, 320)), None);
        assert_eq!(Layout::new(Size::new(320, 240)), None);
    }

    #[test]
    fn tiles_do_not_overlap() {
        let layout = Layout::new(Size::new(240, 320)).expect("fits");
        let mut areas = Tile::ALL.map(|tile| layout.tile(tile)).to_vec();
        areas.push(layout.title());
        for (i, a) in areas.iter().enumerate() {
            for b in &areas[i + 1..] {
                assert!(a.intersection(b).is_zero_sized(), "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn the_first_draw_changes_every_tile() {
        let new = values(2200, 100, false);
        assert!(changed_tiles(None, &new).eq(Tile::ALL));
    }

    #[test]
    fn only_what_changed_is_redrawn() {
        let old = values(2950, 4000, false);
        let same = old;
        assert_eq!(changed_tiles(Some(&old), &same).count(), 0);

        let cooler = Values {
            reading: Reading {
                at_ms: 4100,
                value: Temperature::from_centi(2940),
            },
            ..old
        };
        assert!(changed_tiles(Some(&old), &cooler).eq([Tile::Temperature]));

        let raised = Values {
            alarm: true,
            ..cooler
        };
        assert!(changed_tiles(Some(&cooler), &raised).eq([Tile::Alarm]));
    }

    fn tile_pixels(tile: Tile, values: &Values) -> std::vec::Vec<u8> {
        let mut bytes = vec![0; Canvas::len_of(Layout::TILE).expect("small")];
        let mut canvas = Canvas::new(Layout::TILE, &mut bytes).expect("fits");
        TileView {
            tile,
            values: *values,
        }
        .draw(&mut canvas)
        .expect("infallible");
        bytes
    }

    #[test]
    fn the_alarm_tile_turns_red() {
        let color_below_text = |bytes: &mut [u8]| {
            let canvas = Canvas::new(Layout::TILE, bytes).expect("fits");
            canvas.pixel(Point::new(110, 64))
        };
        let mut ok = tile_pixels(Tile::Alarm, &values(2200, 100, false));
        assert_eq!(color_below_text(&mut ok), Some(palette::OK));
        let mut alarm = tile_pixels(Tile::Alarm, &values(2950, 4000, true));
        assert_eq!(color_below_text(&mut alarm), Some(palette::ALARM));
    }

    #[test]
    fn corners_are_rounded_into_the_background() {
        let mut bytes = tile_pixels(Tile::Highest, &values(2200, 100, false));
        let canvas = Canvas::new(Layout::TILE, &mut bytes).expect("fits");
        assert_eq!(canvas.pixel(Point::zero()), Some(palette::BACKGROUND));
        assert_eq!(canvas.pixel(Point::new(110, 1)), Some(palette::TILE));
    }

    #[test]
    fn a_new_value_changes_the_pixels() {
        let warm = tile_pixels(Tile::Temperature, &values(2812, 3000, false));
        let warmer = tile_pixels(Tile::Temperature, &values(2813, 3000, false));
        let later = tile_pixels(Tile::Temperature, &values(2812, 3100, false));
        assert_ne!(warm, warmer);
        assert_ne!(warm, later);
        assert_eq!(
            warm,
            tile_pixels(Tile::Temperature, &values(2812, 3000, false))
        );
    }
}
