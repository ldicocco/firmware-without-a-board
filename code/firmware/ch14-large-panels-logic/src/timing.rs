//! An RGB panel's timing: how many pixel clocks a line takes, how many lines a frame
//! takes, and what that makes the refresh rate.

use crate::Millihertz;

// ANCHOR: axis
/// One direction of the scan, in a panel datasheet's terms: in pixel clocks for a
/// line, in lines for a frame. The sync pulse comes first, then the back porch, the
/// active pixels and the front porch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axis {
    pub sync: u16,
    pub back_porch: u16,
    pub active: u16,
    pub front_porch: u16,
}

impl Axis {
    /// Everything in one line, or one frame: what the panel scans, visible or not.
    pub fn total(&self) -> u32 {
        u32::from(self.sync)
            + u32::from(self.back_porch)
            + u32::from(self.active)
            + u32::from(self.front_porch)
    }

    /// The blank part before the first active pixel or line: the sync pulse and the
    /// back porch. esp-hal's `FrameTiming` calls this the "front porch".
    pub fn before_active(&self) -> u32 {
        u32::from(self.sync) + u32::from(self.back_porch)
    }
}
// ANCHOR_END: axis

// ANCHOR: timing
/// The timing an RGB panel needs: a pixel clock, and the shape of a line and a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RgbTiming {
    pub pixel_clock_hz: u32,
    pub horizontal: Axis,
    pub vertical: Axis,
}

impl RgbTiming {
    /// The Waveshare ESP32-S3-Touch-LCD-4B's ST7701S at 16 MHz, as a firmware for
    /// the board programs LCD_CAM (read from its registers in esp32sim).
    pub const WAVESHARE_LCD4B: Self = Self {
        pixel_clock_hz: 16_000_000,
        horizontal: Axis {
            sync: 10,
            back_porch: 10,
            active: 480,
            front_porch: 20,
        },
        vertical: Axis {
            sync: 10,
            back_porch: 10,
            active: 480,
            front_porch: 10,
        },
    };

    /// Pixel clocks in one frame, blanking included.
    pub fn clocks_per_frame(&self) -> u64 {
        u64::from(self.horizontal.total()) * u64::from(self.vertical.total())
    }

    /// How long one line takes, in nanoseconds.
    pub fn line_ns(&self) -> u64 {
        u64::from(self.horizontal.total()) * 1_000_000_000
            / u64::from(self.pixel_clock_hz)
    }

    /// How long one frame takes, in microseconds.
    pub fn frame_us(&self) -> u64 {
        self.clocks_per_frame() * 1_000_000 / u64::from(self.pixel_clock_hz)
    }

    /// Frames a second.
    pub fn refresh(&self) -> Millihertz {
        let millihertz =
            u64::from(self.pixel_clock_hz) * 1000 / self.clocks_per_frame();
        Millihertz(u32::try_from(millihertz).unwrap_or(u32::MAX))
    }

    /// How fast the pixels leave memory while a line's active part is on the wire,
    /// in bytes a second, at two bytes a pixel.
    pub fn active_bytes_per_second(&self) -> u64 {
        u64::from(self.pixel_clock_hz) * 2
    }
}
// ANCHOR_END: timing

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lcd4b_scans_about_sixty_frames_a_second() {
        let timing = RgbTiming::WAVESHARE_LCD4B;
        assert_eq!(timing.horizontal.total(), 520);
        assert_eq!(timing.vertical.total(), 510);
        assert_eq!(timing.horizontal.before_active(), 20);
        assert_eq!(timing.line_ns(), 32_500);
        assert_eq!(timing.frame_us(), 16_575);
        assert_eq!(timing.refresh(), Millihertz(60_331));
        assert_eq!(timing.active_bytes_per_second(), 32_000_000);
    }

    #[test]
    fn a_faster_clock_shortens_the_frame() {
        let timing = RgbTiming {
            pixel_clock_hz: 21_000_000,
            ..RgbTiming::WAVESHARE_LCD4B
        };
        assert_eq!(timing.frame_us(), 12_628);
        assert_eq!(timing.refresh(), Millihertz(79_185));
    }
}
