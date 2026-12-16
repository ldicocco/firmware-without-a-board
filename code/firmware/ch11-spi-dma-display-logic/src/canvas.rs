//! A small RGB565 framebuffer that embedded-graphics can draw on.

use core::convert::Infallible;
use embedded_graphics::pixelcolor::raw::RawU16;
use embedded_graphics::pixelcolor::{IntoStorage, Rgb565};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;

// ANCHOR: canvas
/// A rectangle of RGB565 pixels in memory the caller provides, two bytes per pixel,
/// most significant byte first: the order a panel takes them over SPI. Drawing on it
/// costs no bus traffic; sending it is one transfer.
pub struct Canvas<'a> {
    size: Size,
    pixels: &'a mut [[u8; 2]],
}

impl<'a> Canvas<'a> {
    /// A canvas of `size` over the start of `bytes`, or `None` if `bytes` is too
    /// small to hold it.
    pub fn new(size: Size, bytes: &'a mut [u8]) -> Option<Self> {
        let len = Self::len_of(size)?;
        let pixels = bytes.get_mut(..len)?.as_chunks_mut::<2>().0;
        Some(Self { size, pixels })
    }

    /// The bytes a canvas of `size` needs, if that fits in a `usize`.
    pub fn len_of(size: Size) -> Option<usize> {
        let pixels = usize::try_from(size.width)
            .ok()?
            .checked_mul(usize::try_from(size.height).ok()?)?;
        pixels.checked_mul(2)
    }

    /// The pixels as they go on the wire.
    pub fn bytes(&self) -> &[u8] {
        self.pixels.as_flattened()
    }

    /// The pixels as colors, row by row from the top left.
    pub fn colors(&self) -> impl Iterator<Item = Rgb565> + '_ {
        self.pixels.iter().copied().map(color_of)
    }

    /// The color at `point`, if it is on the canvas.
    pub fn pixel(&self, point: Point) -> Option<Rgb565> {
        let index = self.index(point)?;
        self.pixels.get(index).copied().map(color_of)
    }

    /// Where the pixel at `point` is, if it is on the canvas.
    fn index(&self, point: Point) -> Option<usize> {
        let x = u32::try_from(point.x)
            .ok()
            .filter(|&x| x < self.size.width)?;
        let y = u32::try_from(point.y)
            .ok()
            .filter(|&y| y < self.size.height)?;
        usize::try_from(y * self.size.width + x).ok()
    }
}

/// A pixel's two bytes as a color.
fn color_of(pair: [u8; 2]) -> Rgb565 {
    Rgb565::from(RawU16::new(u16::from_be_bytes(pair)))
}

impl OriginDimensions for Canvas<'_> {
    fn size(&self) -> Size {
        self.size
    }
}

impl DrawTarget for Canvas<'_> {
    type Color = Rgb565;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            if let Some(index) = self.index(point) {
                self.pixels[index] = color.into_storage().to_be_bytes();
            }
        }
        Ok(())
    }

    fn fill_solid(
        &mut self,
        area: &Rectangle,
        color: Self::Color,
    ) -> Result<(), Self::Error> {
        let pair = color.into_storage().to_be_bytes();
        let area = area.intersection(&self.bounding_box());
        // Each row of the area is a run of `run` pixels in memory.
        let run = usize::try_from(area.size.width).unwrap_or_default();
        for y in area.rows() {
            let start = self.index(Point::new(area.top_left.x, y));
            if let Some(row) =
                start.and_then(|start| self.pixels.get_mut(start..start + run))
            {
                row.fill(pair);
            }
        }
        Ok(())
    }
}
// ANCHOR_END: canvas

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_too_small_is_refused() {
        let mut bytes = [0; 7];
        assert!(Canvas::new(Size::new(2, 2), &mut bytes).is_none());
        assert!(Canvas::new(Size::new(2, 1), &mut bytes).is_some());
    }

    #[test]
    fn pixels_are_stored_big_endian_and_read_back() {
        let mut bytes = [0; 2 * 3 * 2];
        let mut canvas = Canvas::new(Size::new(3, 2), &mut bytes).expect("fits");
        Pixel(Point::new(2, 1), Rgb565::RED)
            .draw(&mut canvas)
            .expect("infallible");
        assert_eq!(canvas.pixel(Point::new(2, 1)), Some(Rgb565::RED));
        assert_eq!(canvas.pixel(Point::new(0, 0)), Some(Rgb565::BLACK));
        // Red is 0xF800: the high byte goes first.
        assert_eq!(&canvas.bytes()[10..12], &[0xf8, 0x00]);
    }

    #[test]
    fn drawing_outside_is_clipped() {
        let mut bytes = [0; 2 * 2 * 2];
        let mut canvas = Canvas::new(Size::new(2, 2), &mut bytes).expect("fits");
        Rectangle::new(Point::new(-5, -5), Size::new(20, 20))
            .into_styled(embedded_graphics::primitives::PrimitiveStyle::with_fill(
                Rgb565::GREEN,
            ))
            .draw(&mut canvas)
            .expect("infallible");
        assert!(canvas.colors().all(|color| color == Rgb565::GREEN));
        assert_eq!(canvas.pixel(Point::new(2, 0)), None);
    }
}
