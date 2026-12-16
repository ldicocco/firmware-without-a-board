// harness: emulate chips=s3 exit-on="ch13_adc_logger: done" max-seconds=8 args="--board atech14 --script code/firmware/ch13-adc-i2s/scripts/supply.txt --adc 3"
//! Chapter 13: the bench supply's voltage, through a 100 kΩ / 20 kΩ divider on GPIO 3
//! (ADC1), sampled a hundred times a second. A median of three removes single
//! spikes, an exponential moving average the noise, and every quarter of a second
//! the program prints the filtered voltage next to the raw extremes the filters hid.
//!
//! From the repository's root, on the S3:
//! `tools/fw.py s3 run -p ch13-adc-i2s --bin ch13_adc_logger -- --board atech14
//! --script code/firmware/ch13-adc-i2s/scripts/supply.txt --adc 3 --max-seconds 8`

#![no_std]
#![no_main]

use ch13_adc_i2s_logic::{
    BENCH_DIVIDER, BENCH_SUPPLY, Ema, Median3, Millivolts, Summary, SupplyState, Window,
};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Sender};
use embassy_time::{Duration, Instant, Ticker, with_deadline};
use esp_backtrace as _;
use esp_hal::Async;
use esp_hal::analog::adc::{Adc, AdcCalCurve, AdcConfig, AdcPin, Attenuation};
use esp_hal::clock::CpuClock;
use esp_hal::peripherals::{ADC1, GPIO3};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the logger runs.
const RUN_TIME: Duration = Duration::from_millis(4_000);
/// A sample every 10 ms, a report every 25 samples.
const PERIOD: Duration = Duration::from_millis(10);
const SAMPLES_PER_REPORT: u32 = 25;
/// Each sample moves the average an eighth of the way: a time constant of about
/// eight samples, 80 ms.
const EMA_SHIFT: u32 = 3;

// ANCHOR: types
type Adc1 = Adc<'static, ADC1<'static>, Async>;
/// GPIO 3 on ADC1, read through the curve-fitting calibration: in millivolts.
type SupplyPad = AdcPin<GPIO3<'static>, ADC1<'static>, AdcCalCurve<ADC1<'static>>>;

/// A quarter of a second of the supply: the filtered value at its end, and the
/// raw samples' extremes.
#[derive(Clone, Copy, Debug)]
struct Report {
    at_ms: u64,
    filtered: Millivolts,
    raw: Summary,
}

type Reports = Sender<'static, CriticalSectionRawMutex, Report, 4>;
static REPORTS: Channel<CriticalSectionRawMutex, Report, 4> = Channel::new();
// ANCHOR_END: types

// ANCHOR: sampler
#[embassy_executor::task]
async fn sampler(mut adc: Adc1, mut pad: SupplyPad, reports: Reports) {
    let mut median = Median3::new();
    let Some(mut average) = Ema::new(EMA_SHIFT) else {
        return;
    };
    let mut raw = Window::new();
    let mut ticker = Ticker::every(PERIOD);
    let mut count = 0_u32;
    loop {
        ticker.next().await;
        let pad_mv = match adc.read_oneshot(&mut pad).await {
            Ok(mv) => mv,
            Err(error) => {
                println!("adc: no sample: {error:?}");
                continue;
            }
        };
        let supply = BENCH_DIVIDER.supply(Millivolts(u32::from(pad_mv)));
        let sample = i32::try_from(supply.0).unwrap_or(i32::MAX);
        raw.push(sample);
        let filtered = average.push(median.push(sample));
        count += 1;
        if count.is_multiple_of(SAMPLES_PER_REPORT)
            && let Some(summary) = raw.take()
        {
            let report = Report {
                at_ms: Instant::now().as_millis(),
                filtered: Millivolts(u32::try_from(filtered).unwrap_or(0)),
                raw: summary,
            };
            reports.send(report).await;
        }
    }
}
// ANCHOR_END: sampler

/// A raw sample, which the sampler keeps as a signed number, as volts.
fn volts(sample: i32) -> Millivolts {
    Millivolts(u32::try_from(sample).unwrap_or(0))
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("ch13_adc_logger: on the {}", esp_hal::chip!());

    // ANCHOR: adc
    let mut config = AdcConfig::new();
    let pad = config
        .enable_pin_with_cal::<_, AdcCalCurve<ADC1<'static>>>(
            peripherals.GPIO3,
            Attenuation::_11dB,
        )
        .expect("GPIO 3 is an ADC1 pad");
    let adc = Adc::new(peripherals.ADC1, config)
        .expect("ADC1 calibrates")
        .into_async();
    // ANCHOR_END: adc
    spawner.spawn(sampler(adc, pad, REPORTS.sender()).expect("one sampler"));

    // ANCHOR: logger
    let deadline = Instant::now() + RUN_TIME;
    let mut state = SupplyState::Good;
    while let Ok(report) = with_deadline(deadline, REPORTS.receive()).await {
        let Report {
            at_ms,
            filtered,
            raw,
        } = report;
        println!(
            "{at_ms:>5} ms: supply {filtered} (raw {} to {})",
            volts(raw.min),
            volts(raw.max)
        );
        let now = BENCH_SUPPLY.state(filtered);
        if now != state {
            state = now;
            println!("{at_ms:>5} ms: supply {state}");
        }
    }
    // ANCHOR_END: logger
    println!("ch13_adc_logger: done");
}
