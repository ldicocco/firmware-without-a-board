// harness: emulate chips=s3 exit-on="ch13_alarm_tone: done" max-seconds=10 args="--board atech14"
//! Chapter 13: the Lab Monitor's alarm, out loud. I2S0 streams 16-bit stereo at
//! 16 kHz through DMA to the `atech14`'s MAX98357A amplifier, without a break: a
//! chime when Chapter 6's heater raises or clears the alarm, silence in between.
//! `--wav FILE` saves what the amplifier received.
//!
//! From the repository's root, on the S3:
//! `tools/fw.py s3 run -p ch13-adc-i2s --bin ch13_alarm_tone -- --board atech14
//! --wav alarm.wav --max-seconds 10`

#![no_std]
#![no_main]

use ch06_sensor_pipeline_logic::{
    HEATER_PROFILE, MovingAverage, Reading, SimulatedSensor, Temperature, Threshold,
    Transition,
};
use ch13_adc_i2s_logic::{Chime, Sound, write_stereo16};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Sender};
use embassy_time::{Duration, Instant, Ticker};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::dma_tx_stream_buffer;
use esp_hal::i2s::master::{Channels, DataFormat, I2s, TdmConfig};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the speaker plays, silence included.
const RUN_TIME: Duration = Duration::from_millis(7_500);
/// The sample rate, and the chimes' peak: a quarter of full scale.
const RATE_HZ: u32 = 16_000;
const VOLUME: i16 = 8192;
/// Four bytes a frame: 16-bit left and right.
const FRAME_BYTES: usize = 4;

/// Chapter 6's alarm, sensor and sampling period.
const RAISE_ABOVE: Temperature = Temperature::from_centi(2800);
const CLEAR_BELOW: Temperature = Temperature::from_centi(2700);
const SENSOR_NOISE: i32 = 30;
const SENSOR_SEED: u32 = 6;
const PERIOD_MS: u32 = 100;

type Chimes = Sender<'static, CriticalSectionRawMutex, Chime, 4>;
static CHIMES: Channel<CriticalSectionRawMutex, Chime, 4> = Channel::new();

/// Chapter 6's heater through the filter and the threshold; each alarm transition
/// becomes a chime.
#[embassy_executor::task]
async fn sampler(
    mut sensor: SimulatedSensor,
    mut threshold: Threshold,
    chimes: Chimes,
) {
    let mut average = MovingAverage::<4>::new();
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
    let mut at_ms = 0;
    loop {
        ticker.next().await;
        at_ms += PERIOD_MS;
        let value = average.push(sensor.read(at_ms));
        if let Some(transition) = threshold.update(value) {
            let what = match transition {
                Transition::Raised => "raised",
                Transition::Cleared => "cleared",
            };
            println!("sampler: alarm {what} at {}", Reading { at_ms, value });
            chimes.send(Chime::from(transition)).await;
        }
    }
}

// ANCHOR: fill
/// Fills `out` with whole frames: the chime's samples while it lasts, silence
/// after. The stream never runs dry, so the amplifier never hears a gap.
/// Returns the bytes written and whether the chime ended.
fn fill(out: &mut [u8], sound: &mut Option<Sound>) -> (usize, bool) {
    let whole = out.len() - out.len() % FRAME_BYTES;
    let out = &mut out[..whole];
    let played = sound.as_mut().map_or(0, |sound| write_stereo16(sound, out));
    out[played..].fill(0);
    let ended = sound.is_some() && played < whole;
    if ended {
        *sound = None;
    }
    (whole, ended)
}
// ANCHOR_END: fill

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch13_alarm_tone: on the {}", esp_hal::chip!());

    let threshold = Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
    let sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
    spawner.spawn(sampler(sensor, threshold, CHIMES.sender()).expect("one sampler"));

    // ANCHOR: i2s
    let config = TdmConfig::new_tdm_philips()
        .with_sample_rate(Rate::from_hz(RATE_HZ))
        .with_data_format(DataFormat::Data16Channel16)
        .with_channels(Channels::STEREO);
    let i2s = I2s::new(peripherals.I2S0, peripherals.DMA_CH0, config)
        .expect("16 kHz, 16-bit stereo")
        .into_async();
    let speaker = i2s
        .i2s_tx
        .with_bclk(peripherals.GPIO12)
        .with_ws(peripherals.GPIO13)
        .with_dout(peripherals.GPIO10)
        .build();
    // 8,000 bytes in eight descriptors: 2,000 frames, 125 ms of sound queued.
    let mut buffer = dma_tx_stream_buffer!(8000, 1000);
    // ANCHOR_END: i2s

    // ANCHOR: stream
    let mut sound: Option<Sound> = None;
    let mut queued = buffer.push_with(|out| fill(out, &mut sound).0);
    let mut stream = match speaker.write(buffer) {
        Ok(stream) => stream,
        Err((error, ..)) => panic!("the stream did not start: {error:?}"),
    };
    let deadline = Instant::now() + RUN_TIME;
    while Instant::now() < deadline {
        if let Err(error) = stream.wait_for_available_async().await {
            println!("speaker: {error:?}");
            break;
        }
        if sound.is_none()
            && let Ok(chime) = CHIMES.try_receive()
        {
            println!("speaker: {chime:?}, {} ms", chime.duration_ms());
            sound = Some(Sound::chime(chime, RATE_HZ, VOLUME));
        }
        let mut ended = false;
        queued += stream.push_with(|out| {
            let (written, done) = fill(out, &mut sound);
            ended = done;
            written
        });
        if ended {
            println!("speaker: chime queued");
        }
    }
    let _ = stream.stop();
    // ANCHOR_END: stream
    println!("speaker: {} frames queued", queued / FRAME_BYTES);
    println!("ch13_alarm_tone: done");
}
