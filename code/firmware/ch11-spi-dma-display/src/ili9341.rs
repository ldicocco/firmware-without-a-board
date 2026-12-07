//! The S3's panel: an ILI9341 on esp32sim's `custom` board (`--device
//! 12:11:10:9:ili9341`), driven by `mipidsi` over SPI2 with DMA.

use ch11_spi_dma_display_logic::{BusCounter, Canvas, CountingDevice, Traffic};
use core::convert::Infallible;
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use embedded_hal_bus::spi::{DeviceError, ExclusiveDevice};
use esp_hal::Blocking;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::peripherals::{DMA_CH0, GPIO9, GPIO10, GPIO11, GPIO12, SPI2};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config, Spi, SpiDma};
use esp_hal::time::Rate;
use mipidsi::interface::{SpiError, SpiInterface};
use mipidsi::models::ILI9341Rgb565;
use mipidsi::options::ColorOrder;
use mipidsi::{Builder, Display, InitError, NoResetPin};
use static_cell::StaticCell;

use crate::{Error, PIXEL_BUFFER};

// ANCHOR: types
/// SPI2 with a DMA channel, wrapped as a device with its own chip select, counted.
type Device = CountingDevice<
    'static,
    ExclusiveDevice<SpiDma<'static, Blocking>, Output<'static>, Delay>,
>;

/// `mipidsi`'s driver for the ILI9341 on that device, with GPIO9 as D/C.
pub type Ili9341 =
    Display<SpiInterface<'static, Device, Output<'static>>, ILI9341Rgb565, NoResetPin>;
// ANCHOR_END: types

/// The peripherals the panel takes: SPI2, a DMA channel, and SPI2's default pins on
/// the S3, as esp32sim's `custom` board wires the ILI9341.
pub struct PanelParts {
    pub spi: SPI2<'static>,
    pub dma: DMA_CH0<'static>,
    pub sclk: GPIO12<'static>,
    pub mosi: GPIO11<'static>,
    pub cs: GPIO10<'static>,
    pub dc: GPIO9<'static>,
}

/// The ILI9341, portrait, 240 × 320.
pub struct Panel {
    display: Ili9341,
    pixels: &'static mut [u8; PIXEL_BUFFER],
    counter: &'static BusCounter,
}

impl Panel {
    /// Sets up SPI2 and the panel. Call it once: its buffers are static.
    pub async fn new(parts: PanelParts) -> Result<Self, Error> {
        // ANCHOR: spi
        let config = Config::default()
            .with_frequency(Rate::from_mhz(40))
            .with_mode(Mode::_0);
        let spi = Spi::new(parts.spi, config)
            .map_err(|_| Error::Config)?
            .with_sck(parts.sclk)
            .with_mosi(parts.mosi)
            .with_dma(parts.dma)
            // Copy buffers, for data the DMA cannot read where it is (flash).
            .with_buffers(
                esp_hal::dma_rx_buffer!(4092).map_err(|_| Error::Config)?,
                esp_hal::dma_tx_buffer!(4092).map_err(|_| Error::Config)?,
            );
        // ANCHOR_END: spi

        // ANCHOR: device
        let cs = Output::new(parts.cs, Level::High, OutputConfig::default());
        let dc = Output::new(parts.dc, Level::Low, OutputConfig::default());
        let device =
            ExclusiveDevice::new(spi, cs, Delay::new()).map_err(|_| Error::Config)?;

        static COUNTER: StaticCell<BusCounter> = StaticCell::new();
        let counter = &*COUNTER.init(BusCounter::new());
        let device = CountingDevice::new(device, counter);
        // ANCHOR_END: device

        // ANCHOR: mipidsi
        // `mipidsi` copies pixels into this buffer and sends it whenever it is full.
        static INTERFACE: StaticCell<[u8; 4096]> = StaticCell::new();
        let interface = SpiInterface::new(device, dc, INTERFACE.init([0; 4096]));

        let display = Builder::new(ILI9341Rgb565, interface)
            .color_order(ColorOrder::Bgr)
            .init(&mut Delay::new())?;
        // ANCHOR_END: mipidsi

        static PIXELS: StaticCell<[u8; PIXEL_BUFFER]> = StaticCell::new();
        Ok(Self {
            display,
            pixels: PIXELS.init([0; PIXEL_BUFFER]),
            counter,
        })
    }

    /// The panel's size in pixels.
    pub fn size(&self) -> Size {
        self.display.bounding_box().size
    }

    /// What went over the bus since power-on.
    pub fn traffic(&self) -> Traffic {
        self.counter.traffic()
    }

    /// Fills the whole panel with `color`.
    pub async fn clear(&mut self, color: Rgb565) -> Result<(), Error> {
        Ok(self.display.clear(color)?)
    }

    // ANCHOR: draw
    /// Draws `item` on a canvas the size of `area`, then sends the canvas to that
    /// area of the panel: one window and one memory write.
    pub async fn draw<T>(&mut self, area: Rectangle, item: &T) -> Result<(), Error>
    where
        T: Drawable<Color = Rgb565>,
    {
        let mut canvas = Canvas::new(area.size, self.pixels.as_mut_slice())
            .ok_or(Error::Area(area))?;
        let Ok(_) = item.draw(&mut canvas);
        Ok(self.display.fill_contiguous(&area, canvas.colors())?)
    }
    // ANCHOR_END: draw

    /// `mipidsi`'s driver itself, to draw on the panel directly.
    pub fn direct(&mut self) -> &mut Ili9341 {
        &mut self.display
    }
}

type InterfaceError =
    SpiError<DeviceError<esp_hal::spi::Error, Infallible>, Infallible>;

impl From<InterfaceError> for Error {
    fn from(error: InterfaceError) -> Self {
        match error {
            SpiError::Spi(DeviceError::Spi(error)) => Error::Spi(error),
            SpiError::Spi(DeviceError::Cs(never)) | SpiError::Dc(never) => {
                match never {}
            }
        }
    }
}

impl From<InitError<InterfaceError, Infallible>> for Error {
    fn from(error: InitError<InterfaceError, Infallible>) -> Self {
        match error {
            InitError::Interface(error) => Error::from(error),
            InitError::ResetPin(never) => match never {},
            InitError::InvalidConfiguration(_) => Error::Config,
        }
    }
}
