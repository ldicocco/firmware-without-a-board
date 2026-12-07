// harness: emulate chips=s31 exit-on="t3: done" max-seconds=5 args="--board mosaico"
//! Trial T3: esp-hal 1.2.3's SPI2 in quad mode with DMA driving esp32sim's model of
//! the ESP-Mosaico's CO5300 AMOLED (ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Address, Command, Config, DataMode, Spi};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

const SIZE: u16 = 480;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t3: on the {}", esp_hal::chip!());

    // Supply on (active low), then a reset pulse.
    let _power = Output::new(peripherals.GPIO60, Level::Low, OutputConfig::default());
    let mut reset =
        Output::new(peripherals.GPIO44, Level::Low, OutputConfig::default());
    Timer::after(Duration::from_millis(10)).await;
    reset.set_high();
    Timer::after(Duration::from_millis(120)).await;

    let config = Config::default()
        .with_frequency(Rate::from_mhz(40))
        .with_mode(Mode::_0);
    let mut spi = Spi::new(peripherals.SPI2, config)
        .expect("40 MHz is a valid frequency")
        .with_sck(peripherals.GPIO42)
        .with_cs(peripherals.GPIO50)
        .with_sio0(peripherals.GPIO36)
        .with_sio1(peripherals.GPIO51)
        .with_sio2(peripherals.GPIO35)
        .with_sio3(peripherals.GPIO9)
        .with_dma(peripherals.DMA_AXI_CH0)
        // Copy buffers, for data the DMA cannot read where it is (constants in flash).
        .with_buffers(
            esp_hal::dma_rx_buffer!(4092).expect("a DMA buffer"),
            esp_hal::dma_tx_buffer!(4092).expect("a DMA buffer"),
        );

    let mut command = |cmd: u8, args: &[u8]| {
        spi.half_duplex_write(
            DataMode::Single,
            Command::_8Bit(0x02, DataMode::Single),
            Address::_24Bit(u32::from(cmd) << 8, DataMode::Single),
            0,
            args,
        )
        .expect("a command")
    };
    command(0x11, &[]); // sleep out
    command(0x3a, &[0x55]); // 16 bits per pixel
    command(0x29, &[]); // display on
    let end = (SIZE - 1).to_be_bytes();
    command(0x2a, &[0, 0, end[0], end[1]]);
    command(0x2b, &[0, 0, end[0], end[1]]);

    // A full frame, 480 lines of a colour each, in DMA transfers of 16 lines: the
    // buffer moves into each transfer and comes back when it is done.
    let start = Instant::now();
    let mut tx = esp_hal::dma_tx_buffer!(480 * 2 * 16).expect("a DMA buffer");
    for (band, first) in (0..SIZE).step_by(16).enumerate() {
        let color: u16 = if band % 2 == 0 { 0xf800 } else { 0x001f };
        tx.as_mut_slice()
            .as_chunks_mut::<2>()
            .0
            .fill(color.to_be_bytes());
        let ramwr: u8 = if first == 0 { 0x2c } else { 0x3c };
        let len = tx.len();
        let transfer = spi
            .half_duplex_write_buffer(
                DataMode::Quad,
                Command::_8Bit(0x32, DataMode::Single),
                Address::_24Bit(u32::from(ramwr) << 8, DataMode::Single),
                0,
                len,
                tx,
            )
            .map_err(|(error, _, _)| error)
            .expect("pixels");
        (spi, tx) = transfer.wait();
    }
    println!("t3: frame in {} us", start.elapsed().as_micros());
    println!("t3: done");
}
