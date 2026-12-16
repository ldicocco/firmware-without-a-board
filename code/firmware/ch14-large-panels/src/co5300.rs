//! The CO5300 QSPI AMOLED controller: one driver for the ESP32-S3 and the
//! ESP32-S31. It knows the controller's framing, windows and tearing signal; it does
//! not know a single pin. The board code builds the SPI bus and the TE input and
//! passes them in, with the panel's geometry.

use ch14_large_panels_logic::{ByteOrder, Framebuffer, PanelGeometry, strips};
use embassy_time::{Duration, Timer};
use embedded_graphics::draw_target::DrawTargetExt;
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use esp_hal::Async;
use esp_hal::dma::DmaTxBuf;
use esp_hal::gpio::Input;
use esp_hal::spi::master::{Address, Command, DataMode, SpiDma};

use crate::Error;

// ANCHOR: framing
/// The first byte of every transaction: a register access on one line, or pixels
/// on four.
const WRITE_REGISTER: u8 = 0x02;
const WRITE_PIXELS: u8 = 0x32;

/// MIPI DCS commands.
const SLEEP_OUT: u8 = 0x11;
const TEARING_ON: u8 = 0x35;
const PIXEL_FORMAT: u8 = 0x3a;
const DISPLAY_ON: u8 = 0x29;
const BRIGHTNESS: u8 = 0x51;
const COLUMNS: u8 = 0x2a;
const ROWS: u8 = 0x2b;
const MEMORY_WRITE: u8 = 0x2c;
const MEMORY_WRITE_CONTINUE: u8 = 0x3c;

/// The command goes in the middle byte of the 24-bit address.
fn address(command: u8) -> Address {
    Address::_24Bit(u32::from(command) << 8, DataMode::Single)
}
// ANCHOR_END: framing

// ANCHOR: pace
/// When a flush may start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Right away: the panel may be scanning the area while it changes.
    Free,
    /// At the tearing signal's next rising edge: the start of the panel's
    /// blanking, when the scan is not in the frame memory.
    Te,
}
// ANCHOR_END: pace

// ANCHOR: panel
/// A CO5300 on a quad SPI bus with DMA. The bus and the strip buffer each live in an
/// `Option`: a DMA transfer takes both and gives them back when it ends.
pub struct Co5300 {
    spi: Option<SpiDma<'static, Async>>,
    strip: Option<DmaTxBuf>,
    te: Input<'static>,
    geometry: PanelGeometry,
    pixel_bytes: u64,
}
// ANCHOR_END: panel

impl Co5300 {
    // ANCHOR: new
    /// Wakes the panel: sleep out, 16-bit pixels, the tearing signal on, display on,
    /// full brightness.
    /// The panel must be powered and out of reset; that is the board's business.
    pub async fn new(
        spi: SpiDma<'static, Async>,
        te: Input<'static>,
        geometry: PanelGeometry,
        strip: DmaTxBuf,
    ) -> Result<Self, Error> {
        let mut panel = Self {
            spi: Some(spi),
            strip: Some(strip),
            te,
            geometry,
            pixel_bytes: 0,
        };
        panel.command(SLEEP_OUT, &[]).await?;
        Timer::after(Duration::from_millis(120)).await;
        panel.command(PIXEL_FORMAT, &[0x55]).await?; // 16 bits a pixel
        panel.command(TEARING_ON, &[0x00]).await?; // TE in the vertical blanking
        panel.command(DISPLAY_ON, &[]).await?;
        panel.command(BRIGHTNESS, &[0xff]).await?; // 0 at power-on: dark
        Ok(panel)
    }
    // ANCHOR_END: new

    /// The visible panel.
    pub fn geometry(&self) -> PanelGeometry {
        self.geometry
    }

    /// The panel's whole area.
    pub fn area(&self) -> Rectangle {
        Rectangle::new(Point::zero(), self.geometry.size)
    }

    /// Pixel bytes sent since power-on.
    pub fn pixel_bytes(&self) -> u64 {
        self.pixel_bytes
    }

    /// Waits for the tearing signal's next rising edge.
    pub async fn wait_for_te(&mut self) {
        self.te.wait_for_rising_edge().await;
    }

    // ANCHOR: flush
    /// Draws `scene` over `area` of the panel, with no framebuffer: each strip of
    /// the area is drawn into the DMA buffer and sent while the CPU waits for it.
    /// `scene` draws in panel coordinates; each strip keeps only its own rows, so
    /// the whole scene is drawn once per strip.
    pub async fn flush<S>(
        &mut self,
        area: Rectangle,
        scene: &S,
        pace: Pace,
    ) -> Result<(), Error>
    where
        S: Drawable<Color = Rgb565>,
    {
        self.write_area(area, pace, |strip, buffer| {
            let mut frame = Framebuffer::packed(strip.size, ByteOrder::Big, buffer)
                .map_err(|_| Error::Area(strip))?;
            let Ok(_) = scene.draw(&mut frame.translated(-strip.top_left));
            Ok(frame.bytes().len())
        })
        .await
    }
    // ANCHOR_END: flush

    // ANCHOR: show
    /// Sends a framebuffer that is already drawn, with its top left corner at `at`
    /// on the panel: each strip's rows are copied into the DMA buffer, in the
    /// panel's byte order.
    pub async fn show(
        &mut self,
        at: Point,
        frame: &Framebuffer<'_>,
        pace: Pace,
    ) -> Result<(), Error> {
        let order = frame.order();
        self.write_area(Rectangle::new(at, frame.size()), pace, |strip, buffer| {
            let rows = frame.rows(strip.translate(-at)).ok_or(Error::Area(strip))?;
            let mut len = 0;
            for row in rows {
                let out = buffer
                    .get_mut(len..len + row.len())
                    .ok_or(Error::Area(strip))?;
                match order {
                    ByteOrder::Big => out.copy_from_slice(row),
                    ByteOrder::Little => {
                        let pairs = out.as_chunks_mut::<2>().0.iter_mut();
                        for (pair, &[low, high]) in pairs.zip(row.as_chunks::<2>().0) {
                            *pair = [high, low];
                        }
                    }
                }
                len += row.len();
            }
            Ok(len)
        })
        .await
    }
    // ANCHOR_END: show

    // ANCHOR: write
    /// Sends pixels that are already rendered: `pixels` holds `area`'s rows one
    /// after the other, high byte first, as the panel takes them. This is what a
    /// GUI toolkit that renders its own strips needs (Chapter 16).
    pub async fn write(
        &mut self,
        area: Rectangle,
        pixels: &[u8],
        pace: Pace,
    ) -> Result<(), Error> {
        let mut rest = pixels;
        self.write_area(area, pace, |strip, buffer| {
            let len =
                Framebuffer::bytes_for(strip.size, Framebuffer::row_bytes(strip.size));
            let (now, later) = rest.split_at_checked(len).ok_or(Error::Area(strip))?;
            buffer
                .get_mut(..len)
                .ok_or(Error::Area(strip))?
                .copy_from_slice(now);
            rest = later;
            Ok(len)
        })
        .await
    }
    // ANCHOR_END: write

    // ANCHOR: write_area
    /// Opens a window on `area`, waits for TE if asked, then sends the area strip by
    /// strip: `fill` writes each strip's pixels into the DMA buffer and returns how
    /// many bytes it wrote. A strip is as many whole rows as fit in the buffer.
    async fn write_area<F>(
        &mut self,
        area: Rectangle,
        pace: Pace,
        mut fill: F,
    ) -> Result<(), Error>
    where
        F: FnMut(Rectangle, &mut [u8]) -> Result<usize, Error>,
    {
        let (columns, rows) = self.geometry.window(&area).ok_or(Error::Area(area))?;
        let capacity = self.strip.as_ref().ok_or(Error::Lost)?.capacity();
        let row = Framebuffer::row_bytes(area.size);
        let lines = u32::try_from(capacity / row.max(1)).unwrap_or(u32::MAX);
        if lines == 0 {
            return Err(Error::Area(area));
        }
        self.command(COLUMNS, &columns).await?;
        self.command(ROWS, &rows).await?;
        if pace == Pace::Te {
            self.wait_for_te().await;
        }
        for (index, strip) in strips(area, lines).enumerate() {
            let buffer = self.strip.as_mut().ok_or(Error::Lost)?;
            let len = fill(strip, buffer.as_mut_slice())?;
            buffer.set_length(len);
            let command = if index == 0 {
                MEMORY_WRITE
            } else {
                MEMORY_WRITE_CONTINUE
            };
            self.send_strip(command).await?;
        }
        Ok(())
    }
    // ANCHOR_END: write_area

    /// Sends a command and its arguments on one line.
    async fn command(&mut self, command: u8, args: &[u8]) -> Result<(), Error> {
        let spi = self.spi.as_mut().ok_or(Error::Lost)?;
        spi.half_duplex_write_async(
            DataMode::Single,
            Command::_8Bit(u16::from(WRITE_REGISTER), DataMode::Single),
            address(command),
            0,
            args,
        )
        .await?;
        Ok(())
    }

    /// Sends the strip buffer, as far as its length, after `command`, on four lines.
    async fn send_strip(&mut self, command: u8) -> Result<(), Error> {
        // Only a transfer takes the two out, and it takes both: either both are here,
        // or a dropped transfer took both and there is nothing to put back.
        let (Some(spi), Some(strip)) = (self.spi.take(), self.strip.take()) else {
            return Err(Error::Lost);
        };
        let len = strip.len();
        let mut transfer = match spi.half_duplex_write_buffer(
            DataMode::Quad,
            Command::_8Bit(u16::from(WRITE_PIXELS), DataMode::Single),
            address(command),
            0,
            len,
            strip,
        ) {
            Ok(transfer) => transfer,
            Err((error, spi, strip)) => {
                self.spi = Some(spi);
                self.strip = Some(strip);
                return Err(Error::Spi(error));
            }
        };
        transfer.wait_for_done().await;
        let (spi, strip) = transfer.wait();
        self.spi = Some(spi);
        self.strip = Some(strip);
        self.pixel_bytes += u64::try_from(len).unwrap_or(u64::MAX);
        Ok(())
    }
}
