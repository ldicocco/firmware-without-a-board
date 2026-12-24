//! What the chapter's programs draw: a test pattern that shows at a glance whether
//! the byte order and the stride are right, the Lab Monitor's screen on a whole
//! large panel, and a round gauge for the AMOLEDs.

use ch11_spi_dma_display_logic::{Layout, Tile, TileView, Title, Values, palette};
use core::fmt::Write;
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::ascii::FONT_10X20;
use embedded_graphics::pixelcolor::{Rgb565, WebColors};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{
    Arc, Circle, Line, PrimitiveStyle, PrimitiveStyleBuilder, Rectangle,
};
use embedded_graphics::text::{Alignment, Text};

// ANCHOR: test_pattern
/// Eight color bars over the top two thirds, a gray ramp under them, and a one-pixel
/// white frame round the edge. Swapped bytes turn the bars into other colors, a wrong
/// stride slants them, and a missing edge of the frame shows lines lost at a border.
pub struct TestPattern;

impl TestPattern {
    pub const BARS: [Rgb565; 8] = [
        Rgb565::WHITE,
        Rgb565::YELLOW,
        Rgb565::CYAN,
        Rgb565::GREEN,
        Rgb565::MAGENTA,
        Rgb565::RED,
        Rgb565::BLUE,
        Rgb565::BLACK,
    ];

    /// The gray `step` of 32 steps from black to white.
    pub fn gray(step: u8) -> Rgb565 {
        let step = step.min(31);
        Rgb565::new(step, step * 2 + step / 16, step)
    }
}

impl Drawable for TestPattern {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let size = target.bounding_box().size;
        let bars_height = size.height * 2 / 3;
        let bar_width = size.width.div_ceil(8);
        for (index, color) in (0_u32..).zip(Self::BARS) {
            let x = i32::try_from(index * bar_width).unwrap_or(i32::MAX);
            let bar =
                Rectangle::new(Point::new(x, 0), Size::new(bar_width, bars_height));
            target.fill_solid(&bar, color)?;
        }
        let step_width = size.width.div_ceil(32);
        let ramp_top = i32::try_from(bars_height).unwrap_or(i32::MAX);
        for step in 0_u8..32 {
            let x = i32::try_from(u32::from(step) * step_width).unwrap_or(i32::MAX);
            let area = Rectangle::new(
                Point::new(x, ramp_top),
                Size::new(step_width, size.height - bars_height),
            );
            target.fill_solid(&area, Self::gray(step))?;
        }
        Rectangle::new(Point::zero(), size)
            .into_styled(PrimitiveStyle::with_stroke(Rgb565::WHITE, 1))
            .draw(target)
    }
}
// ANCHOR_END: test_pattern

// ANCHOR: lab_screen
/// Chapter 11's title and tiles in the middle of a whole panel, drawn from scratch:
/// what a double-buffered display draws into its back buffer each time.
pub struct LabScreen {
    pub values: Values,
}

impl Drawable for LabScreen {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        target.clear(palette::BACKGROUND)?;
        let Some(layout) = Layout::new(target.bounding_box().size) else {
            return Ok(());
        };
        Title.draw(&mut target.translated(layout.title().top_left))?;
        for tile in Tile::ALL {
            let view = TileView {
                tile,
                values: self.values,
            };
            view.draw(&mut target.translated(layout.tile(tile).top_left))?;
        }
        Ok(())
    }
}
// ANCHOR_END: lab_screen

// ANCHOR: gauge
/// A round gauge: a track over 270°, an arc that fills it to `percent`, ticks every
/// tenth, a needle and the value in figures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gauge {
    pub center: Point,
    pub diameter: u16,
    pub percent: u8,
}

impl Gauge {
    const START_DEGREES: f32 = 135.0;
    const SWEEP_DEGREES: f32 = 270.0;
    const TRACK: u16 = 14;

    /// The square the gauge draws in: what a flush sends.
    pub fn area(&self) -> Rectangle {
        let side = u32::from(self.diameter);
        Rectangle::with_center(self.center, Size::new(side, side))
    }

    /// The color for a value: green, amber from 70 %, red from 90 %.
    pub fn color(percent: u8) -> Rgb565 {
        match percent {
            0..70 => palette::OK,
            70..90 => Rgb565::CSS_ORANGE,
            _ => palette::ALARM,
        }
    }

    /// The radius of the middle of the track, where the value's arc runs.
    pub fn track_radius(&self) -> f32 {
        f32::from(self.diameter.saturating_sub(2 * Self::TRACK)) / 2.0
    }

    /// The point at `radius` from the center, at `fraction` of the way round the
    /// gauge (0.0 at the lower left, 1.0 at the lower right).
    pub fn at(&self, fraction: f32, radius: f32) -> Point {
        let degrees = Self::START_DEGREES + Self::SWEEP_DEGREES * fraction;
        let radians = degrees.to_radians();
        let x = libm::roundf(radius * libm::cosf(radians));
        let y = libm::roundf(radius * libm::sinf(radians));
        // Both are within ± the radius, far inside an i32.
        self.center + Point::new(x as i32, y as i32)
    }
}

impl Drawable for Gauge {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let percent = self.percent.min(100);
        let fraction = f32::from(percent) / 100.0;
        target.fill_solid(&self.area(), palette::BACKGROUND)?;

        let track_diameter = self.diameter.saturating_sub(2 * Self::TRACK);
        let start = Self::START_DEGREES.deg();
        let (diameter, width) = (u32::from(track_diameter), u32::from(Self::TRACK));
        Arc::with_center(self.center, diameter, start, Self::SWEEP_DEGREES.deg())
            .into_styled(PrimitiveStyle::with_stroke(palette::TILE, width))
            .draw(target)?;
        if percent > 0 {
            let sweep = (Self::SWEEP_DEGREES * fraction).deg();
            Arc::with_center(self.center, diameter, start, sweep)
                .into_styled(PrimitiveStyle::with_stroke(Self::color(percent), width))
                .draw(target)?;
        }

        let outer = f32::from(track_diameter) / 2.0 - f32::from(Self::TRACK);
        let tick = PrimitiveStyle::with_stroke(palette::LABEL, 2);
        for tenth in 0_u8..=10 {
            let fraction = f32::from(tenth) / 10.0;
            Line::new(self.at(fraction, outer - 12.0), self.at(fraction, outer))
                .into_styled(tick)
                .draw(target)?;
        }
        Line::new(self.center, self.at(fraction, outer - 18.0))
            .into_styled(PrimitiveStyle::with_stroke(palette::TEXT, 5))
            .draw(target)?;
        let hub = PrimitiveStyleBuilder::new()
            .fill_color(palette::TEXT)
            .build();
        Circle::with_center(self.center, 18)
            .into_styled(hub)
            .draw(target)?;

        let mut figures = heapless::String::<8>::new();
        // Up to "100 %": five bytes, which always fit.
        let _ = write!(figures, "{percent} %");
        let below = self.center + Point::new(0, i32::from(self.diameter / 4));
        Text::with_alignment(
            &figures,
            below,
            MonoTextStyle::new(&FONT_10X20, palette::TEXT),
            Alignment::Center,
        )
        .draw(target)?;
        Ok(())
    }
}
// ANCHOR_END: gauge

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ByteOrder, Framebuffer};
    use ch06_sensor_pipeline_logic::{Reading, Temperature};

    fn frame(size: Size) -> Vec<u8> {
        vec![0; Framebuffer::bytes_for(size, Framebuffer::row_bytes(size))]
    }

    #[test]
    fn the_test_pattern_puts_each_bar_and_the_ramp_in_place() {
        let size = Size::new(480, 480);
        let mut bytes = frame(size);
        let mut fb =
            Framebuffer::packed(size, ByteOrder::Little, &mut bytes).expect("fits");
        let Ok(()) = TestPattern.draw(&mut fb);
        for (index, color) in (0..).zip(TestPattern::BARS) {
            assert_eq!(fb.pixel(Point::new(30 + 60 * index, 100)), Some(color));
        }
        assert_eq!(fb.pixel(Point::new(7, 400)), Some(TestPattern::gray(0)));
        assert_eq!(fb.pixel(Point::new(470, 400)), Some(TestPattern::gray(31)));
        assert_eq!(fb.pixel(Point::new(479, 479)), Some(Rgb565::WHITE));
        assert_eq!(TestPattern::gray(31), Rgb565::WHITE);
    }

    #[test]
    fn the_lab_screen_centers_chapter_11s_column() {
        let size = Size::new(480, 480);
        let mut bytes = frame(size);
        let mut fb =
            Framebuffer::packed(size, ByteOrder::Little, &mut bytes).expect("fits");
        let values = Values {
            reading: Reading {
                at_ms: 100,
                value: Temperature::from_centi(2512),
            },
            highest: Temperature::from_centi(2512),
            alarm: true,
        };
        let Ok(()) = LabScreen { values }.draw(&mut fb);
        let layout = Layout::new(size).expect("the column fits the panel");
        let title = layout.title().top_left + Point::new(5, 5);
        assert_eq!(fb.pixel(title), Some(palette::TITLE));
        let alarm = layout.tile(Tile::Alarm).top_left + Point::new(110, 64);
        assert_eq!(fb.pixel(alarm), Some(palette::ALARM));
        assert_eq!(fb.pixel(Point::zero()), Some(palette::BACKGROUND));
    }

    #[test]
    fn the_gauge_fills_its_arc_to_the_value() {
        let size = Size::new(240, 240);
        let gauge = Gauge {
            // A square of even side has no middle pixel: embedded-graphics puts the
            // center just above and left of the middle.
            center: Point::new(119, 119),
            diameter: 240,
            percent: 50,
        };
        let mut bytes = frame(size);
        let mut fb =
            Framebuffer::packed(size, ByteOrder::Big, &mut bytes).expect("fits");
        let Ok(()) = gauge.draw(&mut fb);
        // The track's middle runs at a radius of 106: the lower left is filled, the
        // right is still the bare track.
        assert_eq!(gauge.track_radius(), 106.0);
        let lower_left = gauge.at(0.1, gauge.track_radius());
        let right = gauge.at(0.85, gauge.track_radius());
        assert_eq!(fb.pixel(lower_left), Some(palette::OK));
        assert_eq!(fb.pixel(right), Some(palette::TILE));
        assert_eq!(fb.pixel(gauge.center), Some(palette::TEXT));
        assert_eq!(gauge.area(), Rectangle::new(Point::zero(), size));
    }

    #[test]
    fn the_gauge_turns_amber_then_red() {
        assert_eq!(Gauge::color(69), palette::OK);
        assert_eq!(Gauge::color(70), Rgb565::CSS_ORANGE);
        assert_eq!(Gauge::color(95), palette::ALARM);
    }
}
