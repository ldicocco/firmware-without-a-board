// harness: emulate exit-on="ch06_sensor_pipeline: done" max-seconds=15
//! Chapter 6: the Lab Monitor's first pipeline. Five tasks pass messages: a sampler
//! reads a simulated sensor into a channel, a filter smooths the samples and
//! publishes the latest value in a watch, a checker raises and clears an alarm on a
//! publish-subscribe channel and asks the sampler, through a signal, to sample
//! faster while the alarm lasts, and a reporter and a status light both receive
//! every alarm.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch06-sensor-pipeline --bin ch06_sensor_pipeline --
//! --exit-on "ch06_sensor_pipeline: done" --max-seconds 15` (or `s31` for the
//! ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use ch06_sensor_pipeline_logic::{
    Alarm, HEATER_PROFILE, MovingAverage, Reading, SampleRate, SimulatedSensor,
    Temperature, Threshold, Transition,
};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{self, Channel};
use embassy_sync::pubsub::{self, PubSubChannel, WaitResult};
use embassy_sync::signal::Signal;
use embassy_sync::watch::{self, Watch};
use embassy_time::{Duration, Ticker, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the program runs before it prints its last line.
const RUN_TIME: Duration = Duration::from_millis(9_500);

/// The alarm: raised above 28 °C, cleared below 27 °C.
const RAISE_ABOVE: Temperature = Temperature::from_centi(2800);
const CLEAR_BELOW: Temperature = Temperature::from_centi(2700);

/// The simulated sensor's noise, up to 0.30 °C either way, and its generator's seed.
const SENSOR_NOISE: i32 = 30;
const SENSOR_SEED: u32 = 6;

// ANCHOR: wiring
/// The lock every primitive below uses for its own state: a critical section,
/// safe whichever task, interrupt handler or core touches it.
type Shared = CriticalSectionRawMutex;

/// Raw samples, queued in order, from the sampler to the filter.
const SAMPLE_QUEUE: usize = 8;
static SAMPLES: Channel<Shared, Reading, SAMPLE_QUEUE> = Channel::new();

/// The latest filtered reading, for the checker and the reporter.
const READING_RECEIVERS: usize = 2;
static FILTERED: Watch<Shared, Reading, READING_RECEIVERS> = Watch::new();

/// Alarms, each delivered to every subscriber: the reporter and the status light.
const ALARM_QUEUE: usize = 4;
const ALARM_SUBSCRIBERS: usize = 2;
const ALARM_PUBLISHERS: usize = 1;
static ALARMS: PubSubChannel<
    Shared,
    Alarm,
    ALARM_QUEUE,
    ALARM_SUBSCRIBERS,
    ALARM_PUBLISHERS,
> = PubSubChannel::new();

/// The rate the sampler should switch to: only the latest request matters.
static RATE: Signal<Shared, SampleRate> = Signal::new();
// ANCHOR_END: wiring

// ANCHOR: handles
type SampleSender = channel::Sender<'static, Shared, Reading, SAMPLE_QUEUE>;
type SampleReceiver = channel::Receiver<'static, Shared, Reading, SAMPLE_QUEUE>;
type ReadingSender = watch::Sender<'static, Shared, Reading, READING_RECEIVERS>;
type ReadingReceiver = watch::Receiver<'static, Shared, Reading, READING_RECEIVERS>;
type AlarmPublisher = pubsub::Publisher<
    'static,
    Shared,
    Alarm,
    ALARM_QUEUE,
    ALARM_SUBSCRIBERS,
    ALARM_PUBLISHERS,
>;
type AlarmSubscriber = pubsub::Subscriber<
    'static,
    Shared,
    Alarm,
    ALARM_QUEUE,
    ALARM_SUBSCRIBERS,
    ALARM_PUBLISHERS,
>;
type RateSignal = &'static Signal<Shared, SampleRate>;
// ANCHOR_END: handles

// ANCHOR: sampler
/// Reads the sensor on every tick and queues the sample for the filter. A new rate
/// from the checker restarts the ticker with the new period.
#[embassy_executor::task]
async fn sampler(mut sensor: SimulatedSensor, samples: SampleSender, rate: RateSignal) {
    let mut period_ms = SampleRate::Normal.period_ms();
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(period_ms)));
    let mut at_ms = 0;
    loop {
        // `select` polls in order: the rare rate change first, so that a ticker
        // that is always ready cannot hide it.
        match select(rate.wait(), ticker.next()).await {
            Either::First(new_rate) => {
                period_ms = new_rate.period_ms();
                ticker = Ticker::every(Duration::from_millis(u64::from(period_ms)));
                println!("sampler: every {period_ms} ms after {at_ms} ms");
            }
            Either::Second(()) => {
                at_ms += period_ms;
                let sample = Reading {
                    at_ms,
                    value: sensor.read(at_ms),
                };
                // Waits while the queue is full: backpressure from the filter.
                samples.send(sample).await;
            }
        }
    }
}
// ANCHOR_END: sampler

// ANCHOR: filter
/// Smooths every sample and publishes the result as the latest reading.
#[embassy_executor::task]
async fn filter(samples: SampleReceiver, filtered: ReadingSender) {
    let mut average = MovingAverage::<4>::new();
    loop {
        let sample = samples.receive().await;
        let value = average.push(sample.value);
        filtered.send(Reading { value, ..sample });
    }
}
// ANCHOR_END: filter

// ANCHOR: checker
/// Watches the filtered value, publishes every alarm transition, and asks the
/// sampler to sample faster while an alarm is raised.
#[embassy_executor::task]
async fn checker(
    mut threshold: Threshold,
    mut filtered: ReadingReceiver,
    alarms: AlarmPublisher,
    rate: RateSignal,
) {
    loop {
        let reading = filtered.changed().await;
        if let Some(transition) = threshold.update(reading.value) {
            rate.signal(SampleRate::from(transition));
            // An alarm must not be lost: wait for room rather than drop it.
            alarms
                .publish(Alarm {
                    transition,
                    reading,
                })
                .await;
        }
    }
}
// ANCHOR_END: checker

// ANCHOR: reporter
/// Once a second, prints the latest reading; in between, prints every alarm as it
/// arrives, and says so if it missed any.
#[embassy_executor::task]
async fn reporter(mut filtered: ReadingReceiver, mut alarms: AlarmSubscriber) {
    let mut ticker = Ticker::every(Duration::from_secs(1));
    loop {
        match select(ticker.next(), alarms.next_message()).await {
            Either::First(()) => match filtered.try_changed() {
                Some(reading) => println!("reporter: {reading}"),
                None => println!("reporter: no new reading"),
            },
            Either::Second(WaitResult::Message(alarm)) => println!("reporter: {alarm}"),
            Either::Second(WaitResult::Lagged(missed)) => {
                println!("reporter: missed {missed} alarms");
            }
        }
    }
}
// ANCHOR_END: reporter

// ANCHOR: status
/// A stand-in for the Lab Monitor's status light (Chapter 12): it only needs to know
/// whether an alarm is raised.
#[embassy_executor::task]
async fn status_light(mut alarms: AlarmSubscriber) {
    loop {
        let alarm = alarms.next_message_pure().await;
        let color = match alarm.transition {
            Transition::Raised => "red",
            Transition::Cleared => "green",
        };
        println!("status: {color}");
    }
}
// ANCHOR_END: status

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // ANCHOR: spawn
    let threshold = Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
    println!(
        "ch06_sensor_pipeline on the {}: alarm above {}, cleared below {}",
        esp_hal::chip!(),
        threshold.raise_above(),
        threshold.clear_below()
    );

    // Every receiving end exists before the first message is sent: a subscriber
    // sees only what is published after it subscribed.
    let reading_to_checker = FILTERED.receiver().expect("a slot for the checker");
    let reading_to_reporter = FILTERED.receiver().expect("a slot for the reporter");
    let alarms_out = ALARMS.publisher().expect("one publisher slot");
    let alarms_to_reporter = ALARMS.subscriber().expect("a slot for the reporter");
    let alarms_to_status = ALARMS.subscriber().expect("a slot for the status light");

    let sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
    spawner.spawn(sampler(sensor, SAMPLES.sender(), &RATE).expect("one sampler"));
    spawner.spawn(filter(SAMPLES.receiver(), FILTERED.sender()).expect("one filter"));
    spawner.spawn(
        checker(threshold, reading_to_checker, alarms_out, &RATE).expect("one checker"),
    );
    spawner.spawn(
        reporter(reading_to_reporter, alarms_to_reporter).expect("one reporter"),
    );
    spawner.spawn(status_light(alarms_to_status).expect("one status light"));
    // ANCHOR_END: spawn

    Timer::after(RUN_TIME).await;
    println!("ch06_sensor_pipeline: done");
}
