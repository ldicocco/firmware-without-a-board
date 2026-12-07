// harness: emulate exit-on="ch07: 12 samples, done" max-seconds=3
//! Chapter 7: `ch07_find_the_bug` with its three bugs fixed: the moving average
//! wraps at the end of its window, the conversion waits with a timer instead of
//! spinning, and the calibration is passed as a struct with named fields.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::sync::atomic::{AtomicI32, Ordering};

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Ticker, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use log::{info, warn};

esp_bootloader_esp_idf::esp_app_desc!();

/// esp-println's `timestamp` feature asks the program for the time, in
/// milliseconds since the chip's timer started, for every log line.
#[unsafe(no_mangle)]
pub extern "Rust" fn _esp_println_timestamp() -> u64 {
    esp_hal::time::Instant::now()
        .duration_since_epoch()
        .as_millis()
}

/// The probe's raw readings in millidegrees Celsius, one per sample, repeated.
const PROBE: [i32; 6] = [21_400, 21_650, 21_900, 22_300, 22_050, 21_800];
/// How many samples the program takes before it reports and stops.
const SAMPLES: u32 = 12;
/// How long the probe needs to convert a reading.
const CONVERSION_MS: u32 = 75;
/// What the reference thermometer reads while the probe reads `PROBE[0]`.
const REFERENCE: i32 = 21_750;
/// Averages above this many millidegrees raise an alarm.
const ALARM_LIMIT_MC: i32 = 30_000;

/// The probe's calibration offset, added to every reading.
static OFFSET: AtomicI32 = AtomicI32::new(0);
/// The alarm threshold for the moving average.
static ALARM_LIMIT: AtomicI32 = AtomicI32::new(ALARM_LIMIT_MC);

// ANCHOR: average
/// How many readings the moving average covers.
const WINDOW: usize = 8;

/// The mean of the last `WINDOW` readings.
struct MovingAverage {
    samples: [i32; WINDOW],
    next: usize,
    filled: bool,
}

impl MovingAverage {
    const fn new() -> Self {
        Self {
            samples: [0; WINDOW],
            next: 0,
            filled: false,
        }
    }

    // ANCHOR: push
    fn push(&mut self, sample: i32) {
        self.samples[self.next] = sample;
        self.next = (self.next + 1) % WINDOW;
        self.filled |= self.next == 0;
    }
    // ANCHOR_END: push

    fn mean(&self) -> i32 {
        let window = if self.filled {
            &self.samples[..]
        } else {
            &self.samples[..self.next]
        };
        let len = i32::try_from(window.len()).expect("the window holds 8 readings");
        window.iter().sum::<i32>() / len.max(1)
    }
}
// ANCHOR_END: average

// ANCHOR: calibration
/// What a calibration against the reference thermometer found.
struct Calibration {
    /// Added to every raw reading, in millidegrees Celsius.
    offset: i32,
    /// Averages above this many millidegrees raise an alarm.
    alarm_limit: i32,
}

/// Stores what a calibration found.
fn apply_calibration(calibration: &Calibration) {
    OFFSET.store(calibration.offset, Ordering::Relaxed);
    ALARM_LIMIT.store(calibration.alarm_limit, Ordering::Relaxed);
}
// ANCHOR_END: calibration

// ANCHOR: convert
/// Starts a conversion on the probe, waits for it, and returns the reading
/// corrected by the calibration offset.
async fn convert(raw: i32) -> i32 {
    Timer::after_millis(u64::from(CONVERSION_MS)).await;
    raw + OFFSET.load(Ordering::Relaxed)
}
// ANCHOR_END: convert

#[embassy_executor::task]
async fn sampler() {
    let mut average = MovingAverage::new();
    let mut ticker = Ticker::every(Duration::from_millis(100));
    for (n, &raw) in (1..=SAMPLES).zip(PROBE.iter().cycle()) {
        ticker.next().await;
        let reading = convert(raw).await;
        average.push(reading);
        let mean = average.mean();
        info!("sample {n}: {reading} m°C, mean {mean} m°C");
        let limit = ALARM_LIMIT.load(Ordering::Relaxed);
        if mean > limit {
            warn!("alarm: mean {mean} m°C above the limit of {limit} m°C");
        }
    }
    info!("ch07: {SAMPLES} samples, done");
}

/// How often the heartbeat task wakes up.
const HEARTBEAT: Duration = Duration::from_millis(250);
/// How many beats it gives: one second's worth.
const BEATS: u32 = 4;

#[embassy_executor::task]
async fn heartbeat() {
    let start = Instant::now();
    let mut ticker = Ticker::every(HEARTBEAT);
    for beat in 1..=BEATS {
        ticker.next().await;
        let due = HEARTBEAT * beat;
        let late = start
            .elapsed()
            .checked_sub(due)
            .unwrap_or_default()
            .as_millis();
        if late > 1 {
            warn!("heartbeat {beat}: {late} ms late");
        } else {
            info!("heartbeat {beat}");
        }
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_println::logger::init_logger_from_env();
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    info!("ch07: monitoring a probe on the {}", esp_hal::chip!());

    // ANCHOR: calibrate
    let offset = REFERENCE - PROBE[0];
    apply_calibration(&Calibration {
        offset,
        alarm_limit: ALARM_LIMIT_MC,
    });
    // ANCHOR_END: calibrate

    spawner.spawn(heartbeat().expect("the heartbeat task is spawned once"));
    spawner.spawn(sampler().expect("the sampler task is spawned once"));
}
