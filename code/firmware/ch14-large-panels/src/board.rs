//! What each board wires where. The panel drivers take buses and pins; these types
//! name the pins a board uses, and the `amoled` functions build the QSPI bus for the
//! CO5300 the way each board needs it.

use ch14_large_panels_logic::PanelGeometry;
use embedded_graphics::prelude::Size;
use esp_hal::gpio::{Input, InputConfig};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config, Spi};
use esp_hal::time::Rate;

use crate::Error;
use crate::co5300::Co5300;

/// The largest strip the CO5300 driver sends in one transfer: sixteen rows of the
/// widest panel, 480 pixels. Narrower areas get more rows in the same buffer.
pub const STRIP_BYTES: usize = 480 * 16 * 2;

/// The QSPI clock. Both panels take more on silicon; esp32sim's SPI model does not
/// take wire time at any clock.
const QSPI_CLOCK: Rate = Rate::from_mhz(40);

// ANCHOR: amoled_s3
#[cfg(feature = "s3")]
mod amoled_board {
    use super::*;
    use esp_hal::peripherals::{
        DMA_CH0, GPIO4, GPIO5, GPIO6, GPIO7, GPIO11, GPIO12, GPIO13, SPI2,
    };

    /// The Waveshare ESP32-S3-Touch-AMOLED-1.8 V2: 368 × 448 pixels of glass from
    /// column 16 of the CO5300's memory.
    pub const GEOMETRY: PanelGeometry = PanelGeometry {
        size: Size::new(368, 448),
        column_offset: 16,
    };

    /// The pins and peripherals the panel takes on this board. Its reset and supply
    /// come from the board's TCA9554 and AXP2101, which esp32sim does not model.
    pub struct AmoledParts {
        pub spi: SPI2<'static>,
        pub dma: DMA_CH0<'static>,
        pub sclk: GPIO11<'static>,
        pub cs: GPIO12<'static>,
        pub sio0: GPIO4<'static>,
        pub sio1: GPIO5<'static>,
        pub sio2: GPIO6<'static>,
        pub sio3: GPIO7<'static>,
        pub te: GPIO13<'static>,
    }

    /// The panel, ready to draw on.
    pub struct Amoled {
        pub panel: Co5300,
    }

    /// Sets up SPI2 in quad mode with DMA and wakes the panel. Call it once: its
    /// buffers are static.
    pub async fn amoled(parts: AmoledParts) -> Result<Amoled, Error> {
        let spi = Spi::new(parts.spi, spi_config())
            .map_err(|_| Error::Config)?
            .with_sck(parts.sclk)
            .with_cs(parts.cs)
            .with_sio0(parts.sio0)
            .with_sio1(parts.sio1)
            .with_sio2(parts.sio2)
            .with_sio3(parts.sio3)
            .with_dma(parts.dma)
            .with_buffers(
                esp_hal::dma_rx_buffer!(64).map_err(|_| Error::Config)?,
                esp_hal::dma_tx_buffer!(64).map_err(|_| Error::Config)?,
            )
            .into_async();
        let strip = esp_hal::dma_tx_buffer!(STRIP_BYTES).map_err(|_| Error::Config)?;
        let te = Input::new(parts.te, InputConfig::default());
        let panel = Co5300::new(spi, te, GEOMETRY, strip).await?;
        Ok(Amoled { panel })
    }
}
// ANCHOR_END: amoled_s3

// ANCHOR: amoled_s31
#[cfg(feature = "s31")]
mod amoled_board {
    use super::*;
    use embassy_time::{Duration, Timer};
    use esp_hal::gpio::{Level, Output, OutputConfig};
    use esp_hal::peripherals::{
        DMA_AXI_CH0, GPIO9, GPIO35, GPIO36, GPIO42, GPIO43, GPIO44, GPIO50, GPIO51,
        GPIO60, SPI2,
    };

    /// The ESP-Mosaico: a round 480 × 480 panel, from column 0.
    pub const GEOMETRY: PanelGeometry = PanelGeometry {
        size: Size::new(480, 480),
        column_offset: 0,
    };

    /// The pins and peripherals the panel takes on this board.
    pub struct AmoledParts {
        pub spi: SPI2<'static>,
        pub dma: DMA_AXI_CH0<'static>,
        pub sclk: GPIO42<'static>,
        pub cs: GPIO50<'static>,
        pub sio0: GPIO36<'static>,
        pub sio1: GPIO51<'static>,
        pub sio2: GPIO35<'static>,
        pub sio3: GPIO9<'static>,
        pub te: GPIO43<'static>,
        pub reset: GPIO44<'static>,
        /// The panel's supply, on while the pin is low.
        pub power: GPIO60<'static>,
    }

    /// The panel, ready to draw on, and the two pins that keep it powered and out
    /// of reset for as long as this lives.
    pub struct Amoled {
        pub panel: Co5300,
        _power: Output<'static>,
        _reset: Output<'static>,
    }

    /// Powers the panel, resets it, sets up SPI2 in quad mode with DMA and wakes
    /// the panel. Call it once: its buffers are static.
    pub async fn amoled(parts: AmoledParts) -> Result<Amoled, Error> {
        let power = Output::new(parts.power, Level::Low, OutputConfig::default());
        let mut reset = Output::new(parts.reset, Level::Low, OutputConfig::default());
        Timer::after(Duration::from_millis(10)).await;
        reset.set_high();
        Timer::after(Duration::from_millis(120)).await;

        let spi = Spi::new(parts.spi, spi_config())
            .map_err(|_| Error::Config)?
            .with_sck(parts.sclk)
            .with_cs(parts.cs)
            .with_sio0(parts.sio0)
            .with_sio1(parts.sio1)
            .with_sio2(parts.sio2)
            .with_sio3(parts.sio3)
            .with_dma(parts.dma)
            .with_buffers(
                esp_hal::dma_rx_buffer!(64).map_err(|_| Error::Config)?,
                esp_hal::dma_tx_buffer!(64).map_err(|_| Error::Config)?,
            )
            .into_async();
        let strip = esp_hal::dma_tx_buffer!(STRIP_BYTES).map_err(|_| Error::Config)?;
        let te = Input::new(parts.te, InputConfig::default());
        let panel = Co5300::new(spi, te, GEOMETRY, strip).await?;
        Ok(Amoled {
            panel,
            _power: power,
            _reset: reset,
        })
    }
}
// ANCHOR_END: amoled_s31

pub use amoled_board::{Amoled, AmoledParts, GEOMETRY as AMOLED_GEOMETRY, amoled};

// ANCHOR: psram
/// The board's PSRAM, as Chapter 8 set it up: the S3's size is read from the chip,
/// the ESP-Mosaico's 16 MiB are named, because esp32sim's S31 reports less.
pub fn psram_config() -> esp_hal::psram::PsramConfig {
    #[cfg(feature = "s3")]
    let size = esp_hal::psram::PsramSize::AutoDetect;
    #[cfg(feature = "s31")]
    let size = esp_hal::psram::PsramSize::Size(16 * 1024 * 1024);
    esp_hal::psram::PsramConfig {
        size,
        ..esp_hal::psram::PsramConfig::default()
    }
}
// ANCHOR_END: psram

fn spi_config() -> Config {
    Config::default()
        .with_frequency(QSPI_CLOCK)
        .with_mode(Mode::_0)
}

// ANCHOR: lcd4b_parts
/// The Waveshare ESP32-S3-Touch-LCD-4B's RGB panel: the I²C bus to its TCA9554, and
/// LCD_CAM's sixteen data lines and four control lines. Data line `n` carries bit
/// `n` of each 16-bit pixel: blue on 0 to 4, green on 5 to 10, red on 11 to 15.
/// The pins come from the GPIO matrix of a firmware that runs on the board.
#[cfg(feature = "s3")]
pub struct Lcd4bParts {
    pub i2c: esp_hal::peripherals::I2C0<'static>,
    pub sda: esp_hal::peripherals::GPIO47<'static>,
    pub scl: esp_hal::peripherals::GPIO48<'static>,
    pub lcd_cam: esp_hal::peripherals::LCD_CAM<'static>,
    pub dma: esp_hal::peripherals::DMA_CH0<'static>,
    pub pclk: esp_hal::peripherals::GPIO9<'static>,
    pub hsync: esp_hal::peripherals::GPIO46<'static>,
    pub vsync: esp_hal::peripherals::GPIO3<'static>,
    pub de: esp_hal::peripherals::GPIO17<'static>,
    pub blue: (
        esp_hal::peripherals::GPIO40<'static>,
        esp_hal::peripherals::GPIO41<'static>,
        esp_hal::peripherals::GPIO42<'static>,
        esp_hal::peripherals::GPIO2<'static>,
        esp_hal::peripherals::GPIO1<'static>,
    ),
    pub green: (
        esp_hal::peripherals::GPIO21<'static>,
        esp_hal::peripherals::GPIO8<'static>,
        esp_hal::peripherals::GPIO18<'static>,
        esp_hal::peripherals::GPIO45<'static>,
        esp_hal::peripherals::GPIO38<'static>,
        esp_hal::peripherals::GPIO39<'static>,
    ),
    pub red: (
        esp_hal::peripherals::GPIO10<'static>,
        esp_hal::peripherals::GPIO11<'static>,
        esp_hal::peripherals::GPIO12<'static>,
        esp_hal::peripherals::GPIO13<'static>,
        esp_hal::peripherals::GPIO14<'static>,
    ),
}
// ANCHOR_END: lcd4b_parts

// ANCHOR: lcd4b_macro
/// Moves the Waveshare ESP32-S3-Touch-LCD-4B's display pins out of esp-hal's
/// `Peripherals` into an [`Lcd4bParts`]: a macro, so that the program's other
/// peripherals stay where they are.
#[cfg(feature = "s3")]
#[macro_export]
macro_rules! lcd4b_parts {
    ($peripherals:ident) => {
        $crate::board::Lcd4bParts {
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO47,
            scl: $peripherals.GPIO48,
            lcd_cam: $peripherals.LCD_CAM,
            dma: $peripherals.DMA_CH0,
            pclk: $peripherals.GPIO9,
            hsync: $peripherals.GPIO46,
            vsync: $peripherals.GPIO3,
            de: $peripherals.GPIO17,
            blue: (
                $peripherals.GPIO40,
                $peripherals.GPIO41,
                $peripherals.GPIO42,
                $peripherals.GPIO2,
                $peripherals.GPIO1,
            ),
            green: (
                $peripherals.GPIO21,
                $peripherals.GPIO8,
                $peripherals.GPIO18,
                $peripherals.GPIO45,
                $peripherals.GPIO38,
                $peripherals.GPIO39,
            ),
            red: (
                $peripherals.GPIO10,
                $peripherals.GPIO11,
                $peripherals.GPIO12,
                $peripherals.GPIO13,
                $peripherals.GPIO14,
            ),
        }
    };
}
// ANCHOR_END: lcd4b_macro
