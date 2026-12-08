//! A CO5300 panel as the programs use it: whole pictures shown in step with the
//! tearing signal, and small areas drawn at once for the touch trace.

use ch14_large_panels::board::Amoled;
use ch14_large_panels::co5300::Pace;
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;

use crate::Error;

/// Chapter 14's CO5300, with its power and reset held for as long as it lives.
pub struct AmoledScreen {
    amoled: Amoled,
}

impl AmoledScreen {
    pub fn new(amoled: Amoled) -> Self {
        Self { amoled }
    }

    /// The panel's size in pixels.
    pub fn size(&self) -> Size {
        self.amoled.panel.geometry().size
    }

    /// Draws `scene` over the whole panel, in step with TE.
    pub async fn show<S>(&mut self, scene: &S) -> Result<(), Error>
    where
        S: Drawable<Color = Rgb565>,
    {
        let panel = &mut self.amoled.panel;
        panel.flush(panel.area(), scene, Pace::Te).await?;
        Ok(())
    }

    /// Draws `scene` over `area` only, at once.
    pub async fn draw_area<S>(
        &mut self,
        area: Rectangle,
        scene: &S,
    ) -> Result<(), Error>
    where
        S: Drawable<Color = Rgb565>,
    {
        self.amoled.panel.flush(area, scene, Pace::Free).await?;
        Ok(())
    }

    // ANCHOR: write
    /// Sends pixels that are already rendered for `area`, high byte first, at once.
    pub async fn write(&mut self, area: Rectangle, pixels: &[u8]) -> Result<(), Error> {
        self.amoled.panel.write(area, pixels, Pace::Free).await?;
        Ok(())
    }
    // ANCHOR_END: write
}
