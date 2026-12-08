// harness: emulate exit-on="ch06_backpressure: done" max-seconds=10
//! Chapter 6: what each primitive does when a receiver is slower than its sender.
//! Four short experiments, each a fast producer and a slow consumer: a queue that
//! makes the producer wait, a queue that refuses what does not fit, a watch whose
//! slow receiver sees only the latest value, and a publish-subscribe channel whose
//! slow subscriber learns how many messages it missed.
//!
//! From the repository's root:
//! `tools/fw.py s31 run -p ch06-sensor-pipeline --bin ch06_backpressure --
//! --exit-on "ch06_backpressure: done" --max-seconds 10` (or `s3` for the ESP32-S3).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use embassy_executor::Spawner;
use embassy_futures::join::{join, join3};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::channel::{Channel, TrySendError};
use embassy_sync::pubsub::{PubSubChannel, WaitResult};
use embassy_sync::watch::Watch;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long every consumer below takes over one message.
const SLOW: Duration = Duration::from_millis(100);

/// Milliseconds since `start`: the same on both chips, whenever the program started.
fn since(start: Instant) -> u64 {
    start.elapsed().as_millis()
}

// ANCHOR: queued
/// `send` on a full queue waits: the consumer sets the producer's pace.
async fn queued() {
    // Both ends are futures of this one task, so no lock is needed: `NoopRawMutex`.
    let queue = Channel::<NoopRawMutex, u32, 3>::new();
    let start = Instant::now();
    let producer = async {
        for n in 1..=6 {
            queue.send(n).await;
            println!("queued: sent {n} at {} ms", since(start));
        }
    };
    let consumer = async {
        for _ in 1..=6 {
            let n = queue.receive().await;
            println!("queued: received {n} at {} ms", since(start));
            Timer::after(SLOW).await;
        }
    };
    join(producer, consumer).await;
}
// ANCHOR_END: queued

// ANCHOR: dropped
/// `try_send` on a full queue fails at once and hands the message back: the
/// producer keeps its pace and counts what it had to drop.
async fn dropped() {
    let queue = Channel::<NoopRawMutex, u32, 3>::new();
    let start = Instant::now();
    let producer = async {
        let mut refused = 0;
        for n in 1..=8 {
            if let Err(TrySendError::Full(n)) = queue.try_send(n) {
                refused += 1;
                println!(
                    "dropped: {n} refused at {} ms, the queue is full",
                    since(start)
                );
            }
            Timer::after_millis(30).await;
        }
        println!("dropped: {refused} of 8 refused");
    };
    let consumer = async {
        // Stop once nothing has arrived for half a second.
        while let Ok(n) =
            with_timeout(Duration::from_millis(500), queue.receive()).await
        {
            println!("dropped: received {n} at {} ms", since(start));
            Timer::after(SLOW).await;
        }
    };
    join(producer, consumer).await;
}
// ANCHOR_END: dropped

// ANCHOR: latest
/// A watch holds one value: a slow receiver sees the latest and skips the rest.
async fn latest() {
    let watch = Watch::<NoopRawMutex, u32, 1>::new();
    let sender = watch.sender();
    let mut receiver = watch.receiver().expect("one receiver slot");
    let start = Instant::now();
    let producer = async {
        for n in 1..=6 {
            sender.send(n);
            Timer::after_millis(30).await;
        }
    };
    let consumer = async {
        loop {
            let n = receiver.changed().await;
            println!("latest: saw {n} at {} ms", since(start));
            if n == 6 {
                break;
            }
            Timer::after(SLOW).await;
        }
    };
    join(producer, consumer).await;
}
// ANCHOR_END: latest

// ANCHOR: fan_out
/// Every subscriber gets every message, unless it falls behind by more than the
/// queue holds: `publish_immediate` then drops the oldest, and the slow subscriber
/// is told how many it missed.
async fn fan_out() {
    let channel = PubSubChannel::<NoopRawMutex, u32, 2, 2, 1>::new();
    let publisher = channel.publisher().expect("one publisher slot");
    let mut fast = channel.subscriber().expect("two subscriber slots");
    let mut slow = channel.subscriber().expect("two subscriber slots");
    let start = Instant::now();
    let producer = async {
        for n in 1..=6 {
            publisher.publish_immediate(n);
            Timer::after_millis(30).await;
        }
    };
    let fast_reader = async {
        while let WaitResult::Message(n) = fast.next_message().await {
            println!("fan-out: fast got {n} at {} ms", since(start));
            if n == 6 {
                break;
            }
        }
    };
    let slow_reader = async {
        loop {
            match slow.next_message().await {
                WaitResult::Lagged(missed) => {
                    println!("fan-out: slow missed {missed} at {} ms", since(start));
                }
                WaitResult::Message(n) => {
                    println!("fan-out: slow got {n} at {} ms", since(start));
                    if n == 6 {
                        break;
                    }
                    Timer::after(SLOW).await;
                }
            }
        }
    };
    join3(producer, fast_reader, slow_reader).await;
}
// ANCHOR_END: fan_out

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch06_backpressure on the {}", esp_hal::chip!());

    queued().await;
    dropped().await;
    latest().await;
    fan_out().await;
    println!("ch06_backpressure: done");
}
