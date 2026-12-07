// harness: emulate chips=s3 exit-on="t3: done" max-seconds=5 args="--board custom --device 12:11:10:9:ili9341"
//! Trial T3: esp-hal 1.2.3's SPI2 with DMA, `embedded-hal-bus`'s `ExclusiveDevice`
//! and `mipidsi` 0.10.0 driving esp32sim's ILI9341 on the `custom` board.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");

use embassy_executor::Spawner;
use embassy_time::Instant;
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::ascii::FONT_10X20;
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use embedded_graphics::text::Text;
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config, Spi};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use mipidsi::Builder;
use mipidsi::interface::SpiInterface;
use mipidsi::models::ILI9341Rgb565;
use mipidsi::options::{ColorOrder, Orientation, Rotation};

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t3: on the {}", esp_hal::chip!());

    let config = Config::default()
        .with_frequency(Rate::from_mhz(40))
        .with_mode(Mode::_0);
    let spi = Spi::new(peripherals.SPI2, config)
        .expect("40 MHz is a valid frequency")
        .with_sck(peripherals.GPIO12)
        .with_mosi(peripherals.GPIO11)
        .with_dma(peripherals.DMA_CH0)
        // Copy buffers, for data the DMA cannot read where it is (constants in flash).
        .with_buffers(
            esp_hal::dma_rx_buffer!(4092).expect("a DMA buffer"),
            esp_hal::dma_tx_buffer!(4092).expect("a DMA buffer"),
        );
    let cs = Output::new(peripherals.GPIO10, Level::High, OutputConfig::default());
    let dc = Output::new(peripherals.GPIO9, Level::Low, OutputConfig::default());
    let device = ExclusiveDevice::new(spi, cs, Delay::new()).expect("CS is a GPIO");
    let mut buffer = [0_u8; 4096];
    let interface = SpiInterface::new(device, dc, &mut buffer);

    let start = Instant::now();
    let mut display = Builder::new(ILI9341Rgb565, interface)
        .orientation(Orientation::new().rotate(Rotation::Deg90))
        .color_order(ColorOrder::Bgr)
        .init(&mut Delay::new())
        .expect("the panel initializes");
    println!("t3: init in {} us", start.elapsed().as_micros());

    let start = Instant::now();
    display.clear(Rgb565::BLACK).expect("clear");
    println!("t3: clear in {} us", start.elapsed().as_micros());

    let start = Instant::now();
    Rectangle::new(Point::new(0, 0), Size::new(320, 40))
        .into_styled(PrimitiveStyle::with_fill(Rgb565::CSS_STEEL_BLUE))
        .draw(&mut display)
        .expect("bar");
    Rectangle::new(Point::new(20, 80), Size::new(120, 80))
        .into_styled(PrimitiveStyle::with_fill(Rgb565::RED))
        .draw(&mut display)
        .expect("red");
    Rectangle::new(Point::new(180, 80), Size::new(120, 80))
        .into_styled(PrimitiveStyle::with_fill(Rgb565::GREEN))
        .draw(&mut display)
        .expect("green");
    Text::new(
        "Lab Monitor",
        Point::new(10, 28),
        MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE),
    )
    .draw(&mut display)
    .expect("text");
    println!("t3: drawn in {} us", start.elapsed().as_micros());
    println!("t3: done");
}
