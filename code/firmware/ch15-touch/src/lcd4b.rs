//! The Waveshare ESP32-S3-Touch-LCD-4B: Chapter 14's RGB panel with bounce buffers
//! and double buffering, and the GT911 on the same I²C bus as the TCA9554 that
//! woke the panel. esp32sim's board model gives the GT911 no interrupt line, so it
//! is polled.

use allocator_api2::vec::Vec;
use ch14_large_panels::board::Lcd4bParts;
use ch14_large_panels::rgb::{
    self, BLOCK_BYTES, BOUNCE_DESCRIPTORS, Block, FRAME_BYTES, Scanout,
};
use ch14_large_panels_logic::{ByteOrder, Framebuffer};
use ch15_touch_logic::gt911::{Address, Gt911};
use ch15_touch_logic::{TouchController, Transform};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use esp_alloc::ExternalMemory;
use esp_hal::Async;
use esp_hal::dma::DmaDescriptor;
use esp_hal::i2c::master::I2c;
use esp_hal::psram::{Psram, PsramConfig};
use static_cell::ConstStaticCell;

use crate::sampler::{Sampler, Wake};
use crate::{About, Error};

/// The pins and peripherals the board's display and touch take.
pub struct Parts {
    /// The RGB panel, and I2C0 with the TCA9554 and the GT911 on it.
    pub display: Lcd4bParts,
    pub psram: esp_hal::peripherals::PSRAM<'static>,
}

/// Moves the board's display and touch peripherals out of esp-hal's `Peripherals`.
#[macro_export]
macro_rules! lcd4b_board {
    ($peripherals:ident) => {
        $crate::lcd4b::Parts {
            display: ch14_large_panels::lcd4b_parts!($peripherals),
            psram: $peripherals.PSRAM,
        }
    };
}

/// The GT911 on esp-hal's async I²C driver.
pub type Touch = Sampler<Gt911<I2c<'static, Async>>>;

/// The board, started.
pub struct Board {
    pub screen: RgbScreen,
    pub touch: Touch,
    pub about: About,
}

static DESCRIPTORS: ConstStaticCell<[DmaDescriptor; BOUNCE_DESCRIPTORS]> =
    ConstStaticCell::new([DmaDescriptor::EMPTY; BOUNCE_DESCRIPTORS]);
static BLOCKS: ConstStaticCell<[Block; 2]> =
    ConstStaticCell::new([Block([0; BLOCK_BYTES]), Block([0; BLOCK_BYTES])]);

// ANCHOR: start
/// Wakes the panel through the expander, starts the scanout, and hands the I²C
/// bus on to the GT911: from then on the touch controller is the bus's only user.
/// Call it once: its buffers are static.
pub async fn start(parts: Parts) -> Result<Board, Error> {
    let display = rgb::lcd4b(parts.display)?;
    let (i2c, _commands) = rgb::panel_on(display.i2c).await?;

    let psram = Psram::new(parts.psram, PsramConfig::default());
    esp_alloc::psram_allocator!(&psram);
    let front = framebuffer();
    let scanout =
        Scanout::start(display.dpi, DESCRIPTORS.take(), BLOCKS.take(), front)?;
    let screen = RgbScreen {
        scanout,
        back: framebuffer(),
    };

    let gt911 = Gt911::new(i2c, Address::IntHigh).await?;
    let about = About {
        chip: "GT911",
        firmware: u32::from(gt911.firmware()),
        resolution: gt911.resolution(),
        wake: "polled every 15 ms",
    };
    let transform = Transform::new(gt911.resolution(), screen.size());
    let touch = Sampler::new(gt911, Wake::poll(), transform);
    Ok(Board {
        screen,
        touch,
        about,
    })
}
// ANCHOR_END: start

/// A framebuffer in PSRAM for the program's whole run, black.
fn framebuffer() -> &'static mut [u8] {
    let mut frame: Vec<u8, _> = Vec::with_capacity_in(FRAME_BYTES, ExternalMemory);
    frame.resize(FRAME_BYTES, 0);
    frame.leak()
}

// ANCHOR: screen
/// The RGB panel with two framebuffers: pictures are drawn into the back one and
/// presented at a frame's start.
pub struct RgbScreen {
    scanout: Scanout,
    back: &'static mut [u8],
}

impl RgbScreen {
    pub fn size(&self) -> Size {
        Size::new(u32::from(rgb::WIDTH), u32::from(rgb::HEIGHT))
    }

    /// Draws `scene` into the back framebuffer and presents it.
    pub async fn show<S>(&mut self, scene: &S) -> Result<(), Error>
    where
        S: Drawable<Color = Rgb565>,
    {
        let back = core::mem::take(&mut self.back);
        if let Err(error) = draw_into(&mut *back, self.size(), scene) {
            self.back = back;
            return Err(error);
        }
        self.back = self.scanout.present(back).await;
        Ok(())
    }
}

/// Draws `scene` into a framebuffer of the panel's, low byte first as LCD_CAM
/// sends it.
fn draw_into<S>(frame: &mut [u8], size: Size, scene: &S) -> Result<(), Error>
where
    S: Drawable<Color = Rgb565>,
{
    let mut target = Framebuffer::packed(size, ByteOrder::Little, frame)
        .map_err(|_| Error::Config)?;
    let Ok(_) = scene.draw(&mut target);
    Ok(())
}
// ANCHOR_END: screen

impl RgbScreen {
    // ANCHOR: write
    /// Copies pixels that are already rendered for `area`, each in `order`, into
    /// the framebuffer on the panel.
    pub fn write(
        &self,
        area: Rectangle,
        pixels: &[u8],
        order: ByteOrder,
    ) -> Result<(), Error> {
        self.scanout.write_front(area, pixels, order)?;
        Ok(())
    }
    // ANCHOR_END: write
}
