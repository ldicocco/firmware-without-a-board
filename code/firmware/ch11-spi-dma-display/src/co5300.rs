//! The S31's panel: the ESP-Mosaico's CO5300, a 480 × 480 round AMOLED on SPI2 in
//! quad mode. It has no D/C pin: every transaction starts with a command byte and a
//! 24-bit address that say what follows, and pixels then travel on four data lines.

use core::iter;

use ch11_spi_dma_display_logic::{Canvas, Traffic};
use embassy_time::{Duration, Timer};
use embedded_graphics::pixelcolor::{IntoStorage, Rgb565};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use esp_hal::Async;
use esp_hal::dma::DmaTxBuf;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::peripherals::{
    DMA_AXI_CH0, GPIO9, GPIO35, GPIO36, GPIO42, GPIO44, GPIO50, GPIO51, GPIO60, SPI2,
};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Address, Command, Config, DataMode, Spi, SpiDma};
use esp_hal::time::Rate;

use crate::{Error, PIXEL_BUFFER};

/// The panel's size in pixels: a square, of which the round glass shows a circle.
const SIDE: u16 = 480;
// `u32::from` is not a `const fn`; widening a `u16` loses nothing.
const SIZE: Size = Size::new(SIDE as u32, SIDE as u32);
/// The lines `clear` sends in one transfer.
const BAND_LINES: u16 = 32;

// ANCHOR: framing
/// The first byte of every transaction: a register access on one line, or pixels
/// on four.
const WRITE_REGISTER: u8 = 0x02;
const WRITE_PIXELS: u8 = 0x32;

/// MIPI DCS commands, the same numbers as the ILI9341's.
const SLEEP_OUT: u8 = 0x11;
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

/// The peripherals the panel takes, as the Mosaico wires them.
pub struct PanelParts {
    pub spi: SPI2<'static>,
    pub dma: DMA_AXI_CH0<'static>,
    pub sclk: GPIO42<'static>,
    pub cs: GPIO50<'static>,
    pub sio0: GPIO36<'static>,
    pub sio1: GPIO51<'static>,
    pub sio2: GPIO35<'static>,
    pub sio3: GPIO9<'static>,
    pub reset: GPIO44<'static>,
    /// The panel's supply, on while the pin is low.
    pub power: GPIO60<'static>,
}

// ANCHOR: panel
/// The CO5300. The SPI driver and the pixel buffer each live in an `Option`: a DMA
/// transfer takes both and gives them back when it ends.
pub struct Panel {
    spi: Option<SpiDma<'static, Async>>,
    pixels: Option<DmaTxBuf>,
    traffic: Traffic,
    _power: Output<'static>,
    _reset: Output<'static>,
}
// ANCHOR_END: panel

impl Panel {
    /// Powers the panel, resets it, sets up SPI2 and wakes the panel. Call it once:
    /// its buffers are static.
    pub async fn new(parts: PanelParts) -> Result<Self, Error> {
        let power = Output::new(parts.power, Level::Low, OutputConfig::default());
        let mut reset = Output::new(parts.reset, Level::Low, OutputConfig::default());
        Timer::after(Duration::from_millis(10)).await;
        reset.set_high();
        Timer::after(Duration::from_millis(120)).await;

        // ANCHOR: spi
        let config = Config::default()
            .with_frequency(Rate::from_mhz(40))
            .with_mode(Mode::_0);
        let spi = Spi::new(parts.spi, config)
            .map_err(|_| Error::Config)?
            .with_sck(parts.sclk)
            .with_cs(parts.cs)
            .with_sio0(parts.sio0)
            .with_sio1(parts.sio1)
            .with_sio2(parts.sio2)
            .with_sio3(parts.sio3)
            .with_dma(parts.dma)
            // Small copy buffers, for the commands' arguments.
            .with_buffers(
                esp_hal::dma_rx_buffer!(64).map_err(|_| Error::Config)?,
                esp_hal::dma_tx_buffer!(64).map_err(|_| Error::Config)?,
            )
            .into_async();
        // The pixels' own buffer, in internal RAM, with its DMA descriptors.
        let pixels =
            esp_hal::dma_tx_buffer!(PIXEL_BUFFER).map_err(|_| Error::Config)?;
        // ANCHOR_END: spi

        let mut panel = Self {
            spi: Some(spi),
            pixels: Some(pixels),
            traffic: Traffic::default(),
            _power: power,
            _reset: reset,
        };
        panel.command(SLEEP_OUT, &[]).await?;
        panel.command(PIXEL_FORMAT, &[0x55]).await?; // 16 bits a pixel
        panel.command(DISPLAY_ON, &[]).await?;
        panel.command(BRIGHTNESS, &[0xff]).await?; // 0 at power-on: dark
        Ok(panel)
    }

    /// The panel's size in pixels.
    pub fn size(&self) -> Size {
        SIZE
    }

    /// What went over the bus since power-on, the command and address phases included.
    pub fn traffic(&self) -> Traffic {
        self.traffic
    }

    /// Fills the whole panel with `color`, `BAND_LINES` lines a transfer.
    pub async fn clear(&mut self, color: Rgb565) -> Result<(), Error> {
        let mut pixels = self.pixels.take().ok_or(Error::Lost)?;
        let band = Size::new(SIZE.width, u32::from(BAND_LINES));
        let len = Canvas::len_of(band).unwrap_or(PIXEL_BUFFER);
        let pair = color.into_storage().to_be_bytes();
        pixels.as_mut_slice()[..len]
            .as_chunks_mut::<2>()
            .0
            .fill(pair);
        pixels.set_length(len);
        self.pixels = Some(pixels);

        self.window(&Rectangle::new(Point::zero(), SIZE)).await?;
        // The first band starts the memory write; every other band continues it.
        let commands =
            iter::once(MEMORY_WRITE).chain(iter::repeat(MEMORY_WRITE_CONTINUE));
        for command in commands.take(usize::from(SIDE / BAND_LINES)) {
            self.send_pixels(command).await?;
        }
        Ok(())
    }

    // ANCHOR: draw
    /// Draws `item` on a canvas the size of `area` in the DMA buffer itself, then
    /// sends the buffer to that area of the panel: one window, one transfer, no copy.
    pub async fn draw<T>(&mut self, area: Rectangle, item: &T) -> Result<(), Error>
    where
        T: Drawable<Color = Rgb565>,
    {
        let pixels = self.pixels.as_mut().ok_or(Error::Lost)?;
        let mut canvas =
            Canvas::new(area.size, pixels.as_mut_slice()).ok_or(Error::Area(area))?;
        let Ok(_) = item.draw(&mut canvas);
        let len = canvas.bytes().len();
        pixels.set_length(len);

        self.window(&area).await?;
        self.send_pixels(MEMORY_WRITE).await
    }
    // ANCHOR_END: draw

    /// Sets the area the next memory write fills.
    async fn window(&mut self, area: &Rectangle) -> Result<(), Error> {
        let out_of_range = || Error::Area(*area);
        let end = area.bottom_right().ok_or_else(out_of_range)?;
        let start = area.top_left;
        let [x0, x1, y0, y1] = [start.x, end.x, start.y, end.y]
            .map(|v| u16::try_from(v).ok().filter(|&v| v < SIDE));
        let (Some(x0), Some(x1), Some(y0), Some(y1)) = (x0, x1, y0, y1) else {
            return Err(out_of_range());
        };
        let span = |a: u16, b: u16| {
            let [a_hi, a_lo] = a.to_be_bytes();
            let [b_hi, b_lo] = b.to_be_bytes();
            [a_hi, a_lo, b_hi, b_lo]
        };
        self.command(COLUMNS, &span(x0, x1)).await?;
        self.command(ROWS, &span(y0, y1)).await
    }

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
        self.count(args.len());
        Ok(())
    }

    // ANCHOR: send
    /// Sends the pixel buffer, as far as its length, after `command`, on four lines.
    /// The driver and the buffer move into the transfer; this task sleeps until the
    /// DMA interrupt says it ended, and then takes both back.
    async fn send_pixels(&mut self, command: u8) -> Result<(), Error> {
        let (spi, pixels) = match (self.spi.take(), self.pixels.take()) {
            (Some(spi), Some(pixels)) => (spi, pixels),
            // One of them is missing: put back the other, and fail.
            (spi, pixels) => {
                self.spi = spi;
                self.pixels = pixels;
                return Err(Error::Lost);
            }
        };
        let len = pixels.len();
        let mut transfer = match spi.half_duplex_write_buffer(
            DataMode::Quad,
            Command::_8Bit(u16::from(WRITE_PIXELS), DataMode::Single),
            address(command),
            0,
            len,
            pixels,
        ) {
            Ok(transfer) => transfer,
            Err((error, spi, pixels)) => {
                self.spi = Some(spi);
                self.pixels = Some(pixels);
                return Err(Error::Spi(error));
            }
        };
        transfer.wait_for_done().await;
        let (spi, pixels) = transfer.wait();
        self.spi = Some(spi);
        self.pixels = Some(pixels);
        self.count(len);
        Ok(())
    }
    // ANCHOR_END: send

    /// Counts one transaction: the command byte, the three address bytes and the data.
    fn count(&mut self, data: usize) {
        let bytes = u32::try_from(data).unwrap_or(u32::MAX).saturating_add(4);
        self.traffic = Traffic {
            transactions: self.traffic.transactions.wrapping_add(1),
            bytes: self.traffic.bytes.wrapping_add(bytes),
        };
    }
}
