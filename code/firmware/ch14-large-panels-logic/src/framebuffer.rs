//! A framebuffer: RGB565 pixels in memory, row after row, with a stride and a byte
//! order.

use core::convert::Infallible;
use core::fmt;
use embedded_graphics::pixelcolor::raw::RawU16;
use embedded_graphics::pixelcolor::{IntoStorage, Rgb565};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;

// ANCHOR: order
/// Which byte of a pixel comes first in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteOrder {
    /// Low byte first. The S3's LCD_CAM reads a framebuffer as little-endian 16-bit
    /// words and puts each on its sixteen data lines as it is.
    Little,
    /// High byte first: the order an SPI panel takes a pixel's two bytes on the wire.
    Big,
}

impl ByteOrder {
    /// The two bytes of `color` in this order.
    pub fn encode(self, color: Rgb565) -> [u8; 2] {
        let raw = color.into_storage();
        match self {
            ByteOrder::Little => raw.to_le_bytes(),
            ByteOrder::Big => raw.to_be_bytes(),
        }
    }

    /// The color two bytes in this order stand for.
    pub fn decode(self, pair: [u8; 2]) -> Rgb565 {
        let raw = match self {
            ByteOrder::Little => u16::from_le_bytes(pair),
            ByteOrder::Big => u16::from_be_bytes(pair),
        };
        Rgb565::from(RawU16::new(raw))
    }
}
// ANCHOR_END: order

/// Why memory cannot hold a framebuffer of the shape asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeError {
    /// A row needs `width × 2` bytes, and the stride is shorter.
    StrideTooShort { stride: usize, row: usize },
    /// The buffer holds fewer bytes than `stride × height`.
    TooSmall { needed: usize, given: usize },
}

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShapeError::StrideTooShort { stride, row } => {
                write!(
                    f,
                    "a stride of {stride} bytes is shorter than a row of {row}"
                )
            }
            ShapeError::TooSmall { needed, given } => {
                write!(f, "the frame needs {needed} bytes, the buffer has {given}")
            }
        }
    }
}

impl core::error::Error for ShapeError {}

// ANCHOR: framebuffer
/// `size` pixels in a byte buffer: row `y` starts `y × stride` bytes in, and each
/// pixel takes two bytes in `order`. The bytes past a row's last pixel, up to the
/// stride, belong to no pixel and are never written.
pub struct Framebuffer<'a> {
    size: Size,
    stride: usize,
    order: ByteOrder,
    bytes: &'a mut [u8],
}

impl<'a> Framebuffer<'a> {
    /// A framebuffer whose rows follow each other with no gap: the stride is the
    /// width times two.
    pub fn packed(
        size: Size,
        order: ByteOrder,
        bytes: &'a mut [u8],
    ) -> Result<Self, ShapeError> {
        let row = Self::row_bytes(size);
        Self::new(size, row, order, bytes)
    }

    /// A framebuffer with rows `stride` bytes apart.
    pub fn new(
        size: Size,
        stride: usize,
        order: ByteOrder,
        bytes: &'a mut [u8],
    ) -> Result<Self, ShapeError> {
        let row = Self::row_bytes(size);
        if stride < row {
            return Err(ShapeError::StrideTooShort { stride, row });
        }
        let needed = Self::bytes_for(size, stride);
        let given = bytes.len();
        let bytes = bytes
            .get_mut(..needed)
            .ok_or(ShapeError::TooSmall { needed, given })?;
        Ok(Self {
            size,
            stride,
            order,
            bytes,
        })
    }

    // Both are `const fn`s, for buffer sizes in constants, where `usize::try_from`
    // cannot be called: `as` it is, and it loses nothing, since `usize` has at least
    // 32 bits on both chips and on the host.

    /// The bytes a frame of `size` takes with rows `stride` bytes apart.
    pub const fn bytes_for(size: Size, stride: usize) -> usize {
        stride * size.height as usize
    }

    /// The bytes one row of `size` pixels takes.
    pub const fn row_bytes(size: Size) -> usize {
        size.width as usize * 2
    }
    // ANCHOR_END: framebuffer

    /// Bytes from the start of one row to the start of the next.
    pub fn stride(&self) -> usize {
        self.stride
    }

    /// The order of each pixel's two bytes.
    pub fn order(&self) -> ByteOrder {
        self.order
    }

    // ANCHOR: rows
    /// The bytes of `area`, one slice per row, top to bottom: what a partial update
    /// sends. `None` if `area` is not all on the frame.
    pub fn rows(&self, area: Rectangle) -> Option<impl Iterator<Item = &[u8]>> {
        if area.intersection(&self.bounding_box()) != area || area.is_zero_sized() {
            return None;
        }
        let start = self.offset(area.top_left)?;
        let run = Self::row_bytes(area.size);
        let height = usize::try_from(area.size.height).ok()?;
        Some(
            self.bytes[start..]
                .chunks(self.stride)
                .take(height)
                .map(move |row| &row[..run]),
        )
    }
    // ANCHOR_END: rows

    /// The frame's bytes, as a DMA engine or a panel reads them.
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }

    /// The color at `point`, if it is on the frame.
    pub fn pixel(&self, point: Point) -> Option<Rgb565> {
        let at = self.offset(point)?;
        let pair = self.bytes.get(at..)?.first_chunk::<2>()?;
        Some(self.order.decode(*pair))
    }

    // ANCHOR: offset
    /// Where the pixel at `point` starts, if it is on the frame.
    fn offset(&self, point: Point) -> Option<usize> {
        let x = u32::try_from(point.x)
            .ok()
            .filter(|&x| x < self.size.width)?;
        let y = u32::try_from(point.y)
            .ok()
            .filter(|&y| y < self.size.height)?;
        let x = usize::try_from(x).ok()?;
        let y = usize::try_from(y).ok()?;
        Some(y * self.stride + x * 2)
    }
    // ANCHOR_END: offset
}

impl OriginDimensions for Framebuffer<'_> {
    fn size(&self) -> Size {
        self.size
    }
}

// ANCHOR: draw_target
impl DrawTarget for Framebuffer<'_> {
    type Color = Rgb565;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            if let Some(at) = self.offset(point) {
                self.bytes[at..at + 2].copy_from_slice(&self.order.encode(color));
            }
        }
        Ok(())
    }

    /// A rectangle is a run of bytes in each row it covers: fill the runs, not the
    /// pixels one by one.
    fn fill_solid(
        &mut self,
        area: &Rectangle,
        color: Self::Color,
    ) -> Result<(), Self::Error> {
        let area = area.intersection(&self.bounding_box());
        let (Some(start), Some(end)) = (
            self.offset(area.top_left),
            area.bottom_right().and_then(|corner| self.offset(corner)),
        ) else {
            return Ok(());
        };
        let pair = self.order.encode(color);
        let run = end % self.stride + 2 - start % self.stride;
        for row in self.bytes[start..end + 2].chunks_mut(self.stride) {
            if let Some(pixels) = row.get_mut(..run) {
                pixels.as_chunks_mut::<2>().0.fill(pair);
            }
        }
        Ok(())
    }
}
// ANCHOR_END: draw_target

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_graphics::primitives::{PrimitiveStyle, StyledDrawable};

    #[test]
    fn the_byte_order_decides_which_byte_comes_first() {
        // Red is 0xF800.
        assert_eq!(ByteOrder::Little.encode(Rgb565::RED), [0x00, 0xf8]);
        assert_eq!(ByteOrder::Big.encode(Rgb565::RED), [0xf8, 0x00]);
        // Read back in the wrong order, red becomes a dark blue-green.
        let swapped = ByteOrder::Big.decode(ByteOrder::Little.encode(Rgb565::RED));
        assert_eq!(swapped, Rgb565::new(0, 7, 24));
    }

    #[test]
    fn a_stride_shorter_than_a_row_or_a_short_buffer_is_refused() {
        let mut bytes = [0; 40];
        let size = Size::new(4, 4);
        assert_eq!(
            Framebuffer::new(size, 6, ByteOrder::Little, &mut bytes).err(),
            Some(ShapeError::StrideTooShort { stride: 6, row: 8 })
        );
        assert_eq!(
            Framebuffer::new(size, 12, ByteOrder::Little, &mut bytes).err(),
            Some(ShapeError::TooSmall {
                needed: 48,
                given: 40
            })
        );
        assert!(Framebuffer::packed(size, ByteOrder::Little, &mut bytes).is_ok());
    }

    #[test]
    fn the_padding_past_each_row_is_never_written() {
        // Three pixels a row, rows ten bytes apart: four bytes of padding each.
        let mut bytes = [0xaa; 30];
        let size = Size::new(3, 3);
        let mut frame =
            Framebuffer::new(size, 10, ByteOrder::Big, &mut bytes).expect("fits");
        frame.clear(Rgb565::WHITE).expect("infallible");
        assert_eq!(frame.pixel(Point::new(2, 2)), Some(Rgb565::WHITE));
        for row in bytes.chunks(10) {
            assert_eq!(&row[..6], &[0xff; 6]);
            assert_eq!(&row[6..], &[0xaa; 4]);
        }
    }

    #[test]
    fn fill_solid_matches_drawing_pixel_by_pixel() {
        let size = Size::new(9, 7);
        let area = Rectangle::new(Point::new(-2, 3), Size::new(6, 9));
        let mut fast_bytes = [0; 9 * 7 * 2 + 14];
        let mut slow_bytes = fast_bytes;
        let mut fast = Framebuffer::new(size, 20, ByteOrder::Little, &mut fast_bytes)
            .expect("fits");
        fast.fill_solid(&area, Rgb565::GREEN).expect("infallible");
        let mut slow = Framebuffer::new(size, 20, ByteOrder::Little, &mut slow_bytes)
            .expect("fits");
        slow.draw_iter(area.points().map(|point| Pixel(point, Rgb565::GREEN)))
            .expect("infallible");
        assert_eq!(fast_bytes, slow_bytes);
    }

    #[test]
    fn rows_give_an_area_row_by_row() {
        let mut bytes = [0; 4 * 3 * 2];
        let mut frame =
            Framebuffer::packed(Size::new(4, 3), ByteOrder::Big, &mut bytes)
                .expect("fits");
        Pixel(Point::new(2, 1), Rgb565::RED)
            .draw(&mut frame)
            .expect("infallible");
        let area = Rectangle::new(Point::new(1, 1), Size::new(2, 2));
        let rows: Vec<&[u8]> = frame.rows(area).expect("on the frame").collect();
        assert_eq!(rows, [&[0, 0, 0xf8, 0][..], &[0, 0, 0, 0][..]]);
        let off = Rectangle::new(Point::new(3, 0), Size::new(2, 1));
        assert!(frame.rows(off).is_none());
    }

    #[test]
    fn drawing_outside_the_frame_is_clipped() {
        let mut bytes = [0; 2 * 2 * 2];
        let mut frame =
            Framebuffer::packed(Size::new(2, 2), ByteOrder::Big, &mut bytes)
                .expect("fits");
        Rectangle::new(Point::new(-5, -5), Size::new(20, 20))
            .draw_styled(&PrimitiveStyle::with_fill(Rgb565::BLUE), &mut frame)
            .expect("infallible");
        assert_eq!(frame.pixel(Point::new(1, 1)), Some(Rgb565::BLUE));
        assert_eq!(frame.pixel(Point::new(2, 0)), None);
    }
}
