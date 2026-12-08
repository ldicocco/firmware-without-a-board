// harness: emulate chips=s3 exit-on="ch13_sound_level: done" max-seconds=6 args="--board atech14 --mic-wav 1:code/firmware/ch13-adc-i2s/scripts/levels.wav"
//! Chapter 13: a sound-level meter. A MEMS microphone of the INMP441 kind sends
//! 24-bit samples in 32-bit I²S words on I2S1; every 100 ms the program prints the
//! block's RMS level in decibels of full scale and its peak. In the emulator the
//! microphone hears `--mic-wav`: a tone at three levels, then silence.
//!
//! From the repository's root, on the S3:
//! `tools/fw.py s3 run -p ch13-adc-i2s --bin ch13_sound_level -- --board atech14
//! --mic-wav 1:code/firmware/ch13-adc-i2s/scripts/levels.wav --max-seconds 6`

#![no_std]
#![no_main]

use ch13_adc_i2s_logic::{Level, mic_samples32};
use embassy_executor::Spawner;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::dma_rx_stream_buffer;
use esp_hal::i2s::master::{Channels, DataFormat, I2s, TdmConfig};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

const RATE_HZ: u32 = 16_000;
/// A level every 100 ms: 1,600 samples.
const BLOCK: usize = 1_600;
/// How many levels to print.
const BLOCKS: u32 = 12;
/// One 32-bit word a sample.
const WORD_BYTES: usize = 4;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch13_sound_level: on the {}", esp_hal::chip!());

    // ANCHOR: i2s
    // The microphone's L/R pin is tied low: it answers in the left slot, and the
    // controller keeps only that one.
    let config = TdmConfig::new_tdm_philips()
        .with_sample_rate(Rate::from_hz(RATE_HZ))
        .with_data_format(DataFormat::Data32Channel32)
        .with_channels(Channels::MONO);
    let i2s = I2s::new(peripherals.I2S1, peripherals.DMA_CH1, config)
        .expect("16 kHz, 32-bit mono")
        .into_async();
    let microphone = i2s
        .i2s_rx
        .with_bclk(peripherals.GPIO15)
        .with_ws(peripherals.GPIO18)
        .with_din(peripherals.GPIO21)
        .build();
    // 8,000 bytes: 2,000 words, 125 ms of sound the task may fall behind by.
    let buffer = dma_rx_stream_buffer!(8000, 1000);
    // ANCHOR_END: i2s

    // ANCHOR: meter
    let mut stream = match microphone.read(buffer) {
        Ok(stream) => stream,
        Err((error, ..)) => panic!("the stream did not start: {error:?}"),
    };
    let mut block = [0_i16; BLOCK];
    let mut filled = 0;
    let mut bytes = [0_u8; 1000];
    let mut printed = 0;
    while printed < BLOCKS {
        if let Err(error) = stream.wait_for_available_async().await {
            println!("meter: {error:?}");
            break;
        }
        let available = stream.available_bytes().min(bytes.len());
        let words = available - available % WORD_BYTES;
        let got = stream.pop(&mut bytes[..words]);
        for sample in mic_samples32(&bytes[..got]) {
            block[filled] = sample;
            filled += 1;
            if filled < BLOCK {
                continue;
            }
            filled = 0;
            printed += 1;
            let ms = printed * 100;
            let Some(level) = Level::of(&block) else {
                continue;
            };
            match level.dbfs() {
                Some(db) => println!("{ms:>5} ms: {db} (peak {})", level.peak),
                None => println!("{ms:>5} ms: silence"),
            }
        }
    }
    let _ = stream.stop();
    // ANCHOR_END: meter
    println!("ch13_sound_level: done");
}
