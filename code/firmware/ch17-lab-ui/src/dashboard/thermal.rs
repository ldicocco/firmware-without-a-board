//! The thermal tab: the 8 × 8 sensor's image, interpolated to 64 × 64 pixels in
//! Rust and drawn four times larger by LVGL, with the coolest and warmest values.

use core::fmt::Write;

use ch06_sensor_pipeline_logic::Temperature;
use ch17_lab_model::{ThermalFrame, render};
use oxivgl::style::Selector;
use oxivgl::widgets::{
    Align, Child, Image, ImageAlign, Label, Obj, WidgetError, lv_image_dsc_t,
};
use oxivgl_sys::{LV_IMAGE_HEADER_MAGIC, lv_color_format_t_LV_COLOR_FORMAT_RGB565};
use static_cell::{ConstStaticCell, StaticCell};

use crate::theme::Theme;

// ANCHOR: buffer
/// The heat map's side in pixels, and the side LVGL draws it at: four times
/// larger.
const SIDE: usize = 64;
const SHOWN: i32 = 256;

/// The heat map's pixels, RGB565, in internal RAM: 8 KiB that LVGL reads every
/// time it draws the tab.
static PIXELS: ConstStaticCell<[u16; SIDE * SIDE]> =
    ConstStaticCell::new([0; SIDE * SIDE]);
/// LVGL's description of those pixels as an image.
static IMAGE: StaticCell<lv_image_dsc_t> = StaticCell::new();

/// Describes `pixels` to LVGL as a `SIDE` × `SIDE` RGB565 image.
fn describe(pixels: *const u16) -> lv_image_dsc_t {
    let side = u32::try_from(SIDE).unwrap_or(0);
    let mut image = lv_image_dsc_t::default();
    image.header.set_magic(LV_IMAGE_HEADER_MAGIC);
    image
        .header
        .set_cf(lv_color_format_t_LV_COLOR_FORMAT_RGB565);
    image.header.set_w(side);
    image.header.set_h(side);
    image.header.set_stride(side * 2);
    image.data_size = side * side * 2;
    image.data = pixels.cast();
    image
}
// ANCHOR_END: buffer

pub struct ThermalTab {
    image: Image<'static>,
    /// The pixels LVGL draws from. Only this tab writes them, and only from the
    /// UI task, between two of LVGL's runs.
    pixels: &'static mut [u16; SIDE * SIDE],
    range: Label<'static>,
}

impl ThermalTab {
    // ANCHOR: create
    /// Builds the tab. Call it once: the pixels are a static.
    pub fn new(page: &Obj<'static>, theme: &Theme) -> Result<Self, WidgetError> {
        let pixels = PIXELS.take();
        let image = Image::new(page)?;
        image.set_src(IMAGE.init(describe(pixels.as_mut_ptr())));
        // The widget is as large as the image is drawn, and stretches it to fit.
        image.set_inner_align(ImageAlign::Stretch);
        image.size(SHOWN, SHOWN).align(Align::TopMid, 0, 48);

        let title = Child::new(Label::new(page)?);
        title.text("The bench, from above");
        title.add_style(&theme.medium, Selector::DEFAULT);
        title.align(Align::TopMid, 0, 4);
        let range = Label::new(page)?;
        range.text("--").add_style(&theme.dim, Selector::DEFAULT);
        range.align(Align::BottomMid, 0, -8);
        Ok(Self {
            image,
            pixels,
            range,
        })
    }
    // ANCHOR_END: create

    // ANCHOR: show
    /// Draws a new frame into the pixels and tells LVGL to draw the image again.
    pub fn show(&mut self, frame: &ThermalFrame) {
        let (low, high) = render(frame, SIDE, self.pixels);
        self.image.invalidate();
        let degrees = |t: i16| Temperature::from_centi(i32::from(t));
        let mut text = heapless::String::<48>::new();
        let _ = write!(text, "coolest {}   warmest {}", degrees(low), degrees(high));
        self.range.text(&text);
    }
    // ANCHOR_END: show
}
