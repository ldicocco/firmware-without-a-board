// harness: emulate chips=s3 exit-on="t10: done" max-seconds=6 args="--board atech14 --i2s-tone 1:440:0.5"
//! Trial T10, I²S part (ESP32-S3): esp-hal 1.2.3's I²S master with DMA stream
//! buffers. I2S0 plays a 1 kHz sine at 16 kHz, 16-bit stereo, to the `atech14`'s
//! MAX98357A pins for half a second (`--wav` captures it); then I2S1 records 100 ms of
//! `--i2s-tone 1:440:0.5` and reports its peak and frequency.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::i2s::master::{Channels, DataFormat, I2s, TdmConfig};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_hal::{dma_rx_stream_buffer, dma_tx_stream_buffer};
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

const RATE_HZ: u32 = 16_000;
/// One period of a 1 kHz sine at 16 kHz, at half scale.
const SINE: [i16; 16] = [
    0, 6270, 11585, 15137, 16383, 15137, 11585, 6270, 0, -6270, -11585, -15137, -16383,
    -15137, -11585, -6270,
];

/// Writes whole stereo frames of the sine into `out`; returns the bytes written.
fn fill(out: &mut [u8], phase: &mut usize) -> usize {
    let (frames, _) = out.as_chunks_mut::<4>();
    for frame in frames.iter_mut() {
        let [l0, l1] = SINE[*phase % SINE.len()].to_le_bytes();
        *frame = [l0, l1, l0, l1];
        *phase += 1;
    }
    frames.len() * 4
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t10: on the {}", esp_hal::chip!());

    let config = TdmConfig::new_tdm_philips()
        .with_sample_rate(Rate::from_hz(RATE_HZ))
        .with_data_format(DataFormat::Data16Channel16)
        .with_channels(Channels::STEREO);

    // TX on I2S0.
    let i2s0 = I2s::new(peripherals.I2S0, peripherals.DMA_CH0, config)
        .expect("I2S0 config")
        .into_async();
    let tx = i2s0
        .i2s_tx
        .with_bclk(peripherals.GPIO12)
        .with_ws(peripherals.GPIO13)
        .with_dout(peripherals.GPIO10)
        .build();
    let mut buffer = dma_tx_stream_buffer!(8000, 1000);
    let mut phase = 0;
    buffer.push_with(|out| fill(out, &mut phase));
    let start = Instant::now();
    let mut transfer = match tx.write(buffer) {
        Ok(transfer) => transfer,
        Err((error, ..)) => panic!("tx: {error:?}"),
    };
    while start.elapsed() < Duration::from_millis(500) {
        if let Err(error) = transfer.wait_for_available_async().await {
            println!("t10: tx error {error:?}");
            break;
        }
        transfer.push_with(|out| fill(out, &mut phase));
    }
    let elapsed = start.elapsed().as_micros();
    let _ = transfer.stop();
    println!("t10: tx pushed {phase} frames in {elapsed} us");

    // RX on I2S1.
    let i2s1 = I2s::new(peripherals.I2S1, peripherals.DMA_CH1, config)
        .expect("I2S1 config")
        .into_async();
    let rx = i2s1
        .i2s_rx
        .with_bclk(peripherals.GPIO15)
        .with_ws(peripherals.GPIO18)
        .with_din(peripherals.GPIO21)
        .build();
    let buffer = dma_rx_stream_buffer!(8000, 1000);
    let mut transfer = match rx.read(buffer) {
        Ok(transfer) => transfer,
        Err((error, ..)) => panic!("rx: {error:?}"),
    };
    let start = Instant::now();
    let (mut frames, mut peak, mut crossings, mut last) = (0_u32, 0_i16, 0_u32, 0_i16);
    let mut bytes = [0_u8; 1000];
    while frames < RATE_HZ / 10 {
        if let Err(error) = transfer.wait_for_available_async().await {
            println!("t10: rx error {error:?}");
            break;
        }
        let got = transfer.pop(&mut bytes);
        let (chunks, _) = bytes[..got].as_chunks::<4>();
        for &[l0, l1, _, _] in chunks {
            let left = i16::from_le_bytes([l0, l1]);
            peak = peak.max(left.saturating_abs());
            if last < 0 && left >= 0 {
                crossings += 1;
            }
            last = left;
            frames += 1;
        }
    }
    let elapsed = start.elapsed().as_micros();
    let _ = transfer.stop();
    println!(
        "t10: rx {frames} frames in {elapsed} us, peak {peak}, {crossings} rising zero crossings"
    );
    println!("t10: done");
}
