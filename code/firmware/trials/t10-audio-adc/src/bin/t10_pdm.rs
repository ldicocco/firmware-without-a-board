// harness: emulate chips=s3 exit-on="t10: done" max-seconds=6 args="--board atech14 --i2s-tone 0:1000:0.25"
//! Trial T10, PDM part (ESP32-S3): I2S0 as a PDM microphone input with the hardware
//! PDM-to-PCM converter, 16 kHz mono, recording 100 ms of `--i2s-tone 0:1000:0.25`.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Instant;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::dma_rx_stream_buffer;
use esp_hal::i2s::master::{I2s, PdmConfig, PdmRxConfig, PdmSlotMode};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

const RATE_HZ: u32 = 16_000;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t10: on the {}", esp_hal::chip!());

    let config = PdmConfig::rx_only(PdmRxConfig::new_pcm_default(
        Rate::from_hz(RATE_HZ),
        PdmSlotMode::Mono,
    ));
    let i2s = I2s::new_pdm(peripherals.I2S0, peripherals.DMA_CH0, config)
        .expect("PDM config")
        .into_async();
    let rx = i2s
        .i2s_rx
        .with_clk(peripherals.GPIO15)
        .with_din(peripherals.GPIO18)
        .build();
    let buffer = dma_rx_stream_buffer!(8000, 1000);
    let mut transfer = match rx.read(buffer) {
        Ok(transfer) => transfer,
        Err((error, ..)) => panic!("rx: {error:?}"),
    };
    let start = Instant::now();
    let (mut samples, mut peak, mut crossings, mut last) = (0_u32, 0_i16, 0_u32, 0_i16);
    let mut bytes = [0_u8; 1000];
    while samples < RATE_HZ / 10 {
        if let Err(error) = transfer.wait_for_available_async().await {
            println!("t10: pdm error {error:?}");
            break;
        }
        let got = transfer.pop(&mut bytes);
        let (chunks, _) = bytes[..got].as_chunks::<2>();
        for &sample in chunks {
            let value = i16::from_le_bytes(sample);
            peak = peak.max(value.saturating_abs());
            if last < 0 && value >= 0 {
                crossings += 1;
            }
            last = value;
            samples += 1;
        }
    }
    let elapsed = start.elapsed().as_micros();
    let _ = transfer.stop();
    println!(
        "t10: pdm {samples} samples in {elapsed} us, peak {peak}, {crossings} rising zero crossings"
    );
    println!("t10: done");
}
