// harness: emulate chips=s3 exit-on="t3: done" max-seconds=5 args="--board waveshare-amoled18-v2 --flash-mb 16 --psram-mb 8"
//! Trial T3, S3 AMOLED part: esp-hal 1.2.3's SPI2 in quad mode with DMA driving
//! esp32sim's model of the Waveshare ESP32-S3-Touch-AMOLED-1.8 V2 (CO5300, 368 × 448,
//! RAM window from column 16), and the panel's TE signal on GPIO 13 as an async
//! input: how far apart are its rising edges?

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Instant;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Address, Command, Config, DataMode, Spi};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

const WIDTH: u16 = 368;
const HEIGHT: u16 = 448;
const OFFSET: u16 = 16;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t3: on the {}", esp_hal::chip!());

    let mut te = Input::new(peripherals.GPIO13, InputConfig::default());
    let config = Config::default()
        .with_frequency(Rate::from_mhz(40))
        .with_mode(Mode::_0);
    let mut spi = Spi::new(peripherals.SPI2, config)
        .expect("40 MHz is a valid frequency")
        .with_sck(peripherals.GPIO11)
        .with_cs(peripherals.GPIO12)
        .with_sio0(peripherals.GPIO4)
        .with_sio1(peripherals.GPIO5)
        .with_sio2(peripherals.GPIO6)
        .with_sio3(peripherals.GPIO7)
        .with_dma(peripherals.DMA_CH0)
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
    command(0x11, &[]);
    command(0x3a, &[0x55]);
    command(0x35, &[0x00]); // TE on, vertical blanking only
    command(0x29, &[]);
    let [x0h, x0l] = OFFSET.to_be_bytes();
    let [x1h, x1l] = (OFFSET + WIDTH - 1).to_be_bytes();
    let [y1h, y1l] = (HEIGHT - 1).to_be_bytes();
    command(0x2a, &[x0h, x0l, x1h, x1l]);
    command(0x2b, &[0, 0, y1h, y1l]);

    let mut edges = [0_u64; 6];
    for edge in &mut edges {
        te.wait_for_rising_edge().await;
        *edge = Instant::now().as_micros();
    }
    let gaps: [u64; 5] = core::array::from_fn(|i| edges[i + 1] - edges[i]);
    println!("t3: TE rising edges {gaps:?} us apart");

    te.wait_for_rising_edge().await;
    let start = Instant::now();
    let lines = 16_u16;
    let mut tx = esp_hal::dma_tx_buffer!(368 * 2 * 16).expect("a DMA buffer");
    for (band, first) in (0..HEIGHT).step_by(usize::from(lines)).enumerate() {
        let color: u16 = if band % 2 == 0 { 0x07e0 } else { 0xf81f };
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
    println!("t3: frame in {} us after TE", start.elapsed().as_micros());
    println!("t3: done");
}
