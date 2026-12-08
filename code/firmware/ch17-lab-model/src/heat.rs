//! The thermal image: an 8 × 8 sensor's temperatures (an AMG8833's, simulated),
//! interpolated to a larger square and colored, ready for the panel.

/// The sensor's pixels on a side.
pub const SENSOR: usize = 8;

// ANCHOR: frame
/// One image of the sensor, in hundredths of a degree, row 0 at the top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThermalFrame(pub [[i16; SENSOR]; SENSOR]);

impl ThermalFrame {
    /// The coolest and the warmest pixel.
    pub fn span(&self) -> (i16, i16) {
        self.0
            .iter()
            .flatten()
            .fold((i16::MAX, i16::MIN), |(low, high), &t| {
                (low.min(t), high.max(t))
            })
    }

    /// The temperature at (`x`, `y`), in 256ths of a pixel from the top left
    /// pixel's center: bilinear between the four pixels around the point.
    pub fn at(&self, x: u32, y: u32) -> i32 {
        let last = u32::try_from(SENSOR - 1).unwrap_or(7);
        let split = |v: u32| {
            let cell = (v >> 8).min(last - 1);
            (
                usize::try_from(cell).unwrap_or(0),
                i64::from(v.min(last << 8) - (cell << 8)),
            )
        };
        let ((cx, fx), (cy, fy)) = (split(x), split(y));
        let t = |col: usize, row: usize| i64::from(self.0[row][col]);
        let top = t(cx, cy) * (256 - fx) + t(cx + 1, cy) * fx;
        let bottom = t(cx, cy + 1) * (256 - fx) + t(cx + 1, cy + 1) * fx;
        let value = (top * (256 - fy) + bottom * fy) >> 16;
        i32::try_from(value).unwrap_or(0)
    }
}
// ANCHOR_END: frame

// ANCHOR: render
/// Fills `pixels`, a `side` × `side` RGB565 image, row by row. Each pixel's
/// temperature is interpolated first and colored second: blending two colors
/// would pass through hues that no temperature has. The colors stretch from the
/// frame's coolest pixel to its warmest, which the function returns.
pub fn render(frame: &ThermalFrame, side: usize, pixels: &mut [u16]) -> (i16, i16) {
    let (low, high) = frame.span();
    let range = i32::from(high - low).max(1);
    let last = u32::try_from(SENSOR - 1).unwrap_or(7) << 8;
    let steps = u32::try_from(side.saturating_sub(1).max(1)).unwrap_or(1);
    let position = |p: usize| u32::try_from(p).unwrap_or(0) * last / steps;
    for (row, line) in pixels.chunks_exact_mut(side).enumerate() {
        for (col, pixel) in line.iter_mut().enumerate() {
            let t = frame.at(position(col), position(row));
            let level = (t - i32::from(low)) * 255 / range;
            *pixel = iron(u8::try_from(level.clamp(0, 255)).unwrap_or(0));
        }
    }
    (low, high)
}

/// The "iron" color map of thermal cameras: dark blue for the coolest, through
/// purple, red and orange, to pale yellow for the warmest.
pub fn iron(level: u8) -> u16 {
    const STOPS: [(u8, [u8; 3]); 5] = [
        (0, [0, 0, 32]),
        (64, [96, 0, 144]),
        (128, [208, 32, 64]),
        (192, [248, 144, 0]),
        (255, [255, 248, 200]),
    ];
    let upper = STOPS
        .iter()
        .position(|&(at, _)| at >= level)
        .unwrap_or(4)
        .max(1);
    let ((a, from), (b, to)) = (STOPS[upper - 1], STOPS[upper]);
    let into = u16::from(level - a);
    let span = u16::from(b - a);
    let [r, g, b] = [0, 1, 2].map(|i| {
        let (from, to) = (u16::from(from[i]), u16::from(to[i]));
        (from * (span - into) + to * into) / span
    });
    ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)
}
// ANCHOR_END: render

// ANCHOR: scene
/// A bench seen from above: still air at 22 °C, a little warmer towards the
/// front, and a hot soldering iron tip that the user moves around a square every
/// eight seconds.
pub fn scene(at_ms: u32) -> ThermalFrame {
    /// The tip's corners, in 16ths of a pixel, and how long it takes between two.
    const PATH: [(i32, i32); 4] = [(24, 24), (96, 32), (88, 96), (32, 88)];
    const LEG_MS: u32 = 2000;
    let leg = usize::try_from(at_ms / LEG_MS).unwrap_or(0) % PATH.len();
    let into = i32::try_from(at_ms % LEG_MS).unwrap_or(0);
    let ((x0, y0), (x1, y1)) = (PATH[leg], PATH[(leg + 1) % PATH.len()]);
    let leg_ms = i32::try_from(LEG_MS).unwrap_or(1);
    let tip = (
        x0 + (x1 - x0) * into / leg_ms,
        y0 + (y1 - y0) * into / leg_ms,
    );

    let mut frame = ThermalFrame::default();
    for (row, line) in (0_i32..).zip(frame.0.iter_mut()) {
        for (col, t) in (0_i32..).zip(line.iter_mut()) {
            let (dx, dy) = (col * 16 + 8 - tip.0, row * 16 + 8 - tip.1);
            // The tip's heat falls off with the square of the distance: half
            // of it two pixels away (1024 is four pixels squared, in 256ths).
            let rise = 2600 * 1024 / (1024 + dx * dx + dy * dy);
            *t = i16::try_from(2200 + 20 * row + rise).unwrap_or(i16::MAX);
        }
    }
    frame
}
// ANCHOR_END: scene

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn pixel_centers_are_the_sensor_values() {
        let frame = scene(1234);
        for (row, line) in frame.0.iter().enumerate() {
            for (col, &t) in line.iter().enumerate() {
                let at = |p: usize| u32::try_from(p).unwrap() << 8;
                assert_eq!(frame.at(at(col), at(row)), i32::from(t), "({col}, {row})");
            }
        }
    }

    #[test]
    fn the_corners_of_the_image_are_the_corner_pixels() {
        let mut frame = ThermalFrame([[2000; SENSOR]; SENSOR]);
        frame.0[0][0] = 3000;
        let mut pixels = [0; 16 * 16];
        assert_eq!(render(&frame, 16, &mut pixels), (2000, 3000));
        assert_eq!(pixels[0], iron(255));
        assert_eq!(pixels[15], iron(0));
        assert_eq!(pixels[16 * 16 - 1], iron(0));
    }

    #[test]
    fn the_color_map_runs_from_dark_blue_to_pale_yellow() {
        assert_eq!(iron(0), 0x0004);
        assert_eq!(iron(255), 0xffd9);
        let brightness = |c: u16| (c >> 11) + ((c >> 5) & 0x3f) / 2 + (c & 0x1f);
        assert!(brightness(iron(0)) < brightness(iron(128)));
        assert!(brightness(iron(128)) < brightness(iron(255)));
    }

    #[test]
    fn the_tip_is_the_warmest_spot() {
        // At 0 ms the tip is at (24, 24) sixteenths: over pixel (1, 1).
        let frame = scene(0);
        assert_eq!(frame.span().1, frame.0[1][1]);
    }

    proptest! {
        #[test]
        fn interpolation_stays_within_the_frame(
            values in proptest::array::uniform8(proptest::array::uniform8(-4000_i16..8000)),
            x in 0_u32..=(7 << 8),
            y in 0_u32..=(7 << 8),
        ) {
            let frame = ThermalFrame(values);
            let (low, high) = frame.span();
            let t = frame.at(x, y);
            prop_assert!(i32::from(low) - 1 <= t && t <= i32::from(high));
        }
    }
}
