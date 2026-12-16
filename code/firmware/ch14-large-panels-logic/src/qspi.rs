//! A QSPI panel with memory of its own, the CO5300: windows in its frame memory,
//! strips that fit a small DMA buffer, and how long pixels take on four wires.

use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;

// ANCHOR: geometry
/// The visible part of the panel's frame memory: `size` pixels, starting
/// `column_offset` columns into the controller's RAM. The CO5300 on Waveshare's
/// 1.8-inch board drives 368 columns of glass from column 16; the Mosaico's from
/// column 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelGeometry {
    pub size: Size,
    pub column_offset: u16,
}

impl PanelGeometry {
    /// The parameters of CASET (columns) and RASET (rows) for `area`: first and last
    /// column, then first and last row, each a big-endian `u16`, with the column
    /// offset added. `None` if `area` is empty or not all on the panel.
    pub fn window(&self, area: &Rectangle) -> Option<([u8; 4], [u8; 4])> {
        if area.intersection(&Rectangle::new(Point::zero(), self.size)) != *area {
            return None;
        }
        let end = area.bottom_right()?;
        let column = |x: i32| u16::try_from(x).ok()?.checked_add(self.column_offset);
        let row = |y: i32| u16::try_from(y).ok();
        let span = |first: u16, last: u16| {
            let [a, b] = first.to_be_bytes();
            let [c, d] = last.to_be_bytes();
            [a, b, c, d]
        };
        Some((
            span(column(area.top_left.x)?, column(end.x)?),
            span(row(area.top_left.y)?, row(end.y)?),
        ))
    }
}
// ANCHOR_END: geometry

// ANCHOR: strips
/// `area` cut into strips of at most `lines` rows, top to bottom: each fits a buffer
/// of `lines` rows of the area's width, and they all go into one window.
pub fn strips(area: Rectangle, lines: u32) -> impl Iterator<Item = Rectangle> {
    let lines = lines.max(1);
    let height = area.size.height;
    (0..height.div_ceil(lines)).map(move |index| {
        let top = index * lines;
        let rows = lines.min(height - top);
        Rectangle::new(
            area.top_left + Point::new(0, i32::try_from(top).unwrap_or(i32::MAX)),
            Size::new(area.size.width, rows),
        )
    })
}
// ANCHOR_END: strips

// ANCHOR: wire_time
/// How long `bytes` of pixels take on `lines` data lines at `clock_hz`, in
/// microseconds, rounded up: the time a real bus needs, which esp32sim's SPI model
/// does not take.
pub fn wire_time_us(bytes: usize, clock_hz: u32, lines: u8) -> u64 {
    let bits = u64::try_from(bytes).unwrap_or(u64::MAX).saturating_mul(8);
    let bits_per_second = u64::from(clock_hz) * u64::from(lines);
    (bits * 1_000_000).div_ceil(bits_per_second)
}
// ANCHOR_END: wire_time

#[cfg(test)]
mod tests {
    use super::*;

    const WAVESHARE: PanelGeometry = PanelGeometry {
        size: Size::new(368, 448),
        column_offset: 16,
    };

    #[test]
    fn the_window_adds_the_column_offset() {
        let all = Rectangle::new(Point::zero(), WAVESHARE.size);
        // Columns 16 to 383 (0x017F), rows 0 to 447 (0x01BF).
        assert_eq!(
            WAVESHARE.window(&all),
            Some(([0x00, 0x10, 0x01, 0x7f], [0x00, 0x00, 0x01, 0xbf]))
        );
        let tile = Rectangle::new(Point::new(10, 300), Size::new(20, 2));
        assert_eq!(
            WAVESHARE.window(&tile),
            Some(([0x00, 26, 0x00, 45], [0x01, 0x2c, 0x01, 0x2d]))
        );
    }

    #[test]
    fn a_window_off_the_panel_or_empty_is_refused() {
        let wide = Rectangle::new(Point::new(300, 0), Size::new(100, 10));
        assert_eq!(WAVESHARE.window(&wide), None);
        let above = Rectangle::new(Point::new(0, -1), Size::new(10, 10));
        assert_eq!(WAVESHARE.window(&above), None);
        let empty = Rectangle::new(Point::new(5, 5), Size::zero());
        assert_eq!(WAVESHARE.window(&empty), None);
    }

    #[test]
    fn strips_cover_the_area_once_and_the_last_may_be_short() {
        let area = Rectangle::new(Point::new(64, 100), Size::new(240, 40));
        let cut: Vec<Rectangle> = strips(area, 16).collect();
        assert_eq!(cut.len(), 3);
        assert_eq!(
            cut[0],
            Rectangle::new(Point::new(64, 100), Size::new(240, 16))
        );
        assert_eq!(
            cut[2],
            Rectangle::new(Point::new(64, 132), Size::new(240, 8))
        );
        let rows: u32 = cut.iter().map(|strip| strip.size.height).sum();
        assert_eq!(rows, 40);
    }

    #[test]
    fn a_full_frame_takes_milliseconds_on_a_real_bus() {
        // 480 × 480 pixels at 80 MHz on four lines: 11.52 ms, most of a 60 Hz frame.
        assert_eq!(wire_time_us(480 * 480 * 2, 80_000_000, 4), 11_520);
        assert_eq!(wire_time_us(368 * 448 * 2, 40_000_000, 4), 16_487);
    }
}
