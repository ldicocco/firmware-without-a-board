// harness: emulate exit-on="t1: done" max-seconds=5
//! Trial T1: Embassy's executor and timers on esp-rtos, and a heap from
//! esp-alloc, on both chips. Two tasks tick at different rates; the main task
//! fills a `Vec` on the heap and reports the heap's use.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

extern crate alloc;

use alloc::vec::Vec;
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Ticker, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[embassy_executor::task(pool_size = 2)]
async fn ticker(name: &'static str, period: Duration, ticks: u32) {
    let mut ticker = Ticker::every(period);
    for n in 1..=ticks {
        ticker.next().await;
        println!("{name}: tick {n} at {} ms", Instant::now().as_millis());
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 32 * 1024);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t1: Embassy on the {}", esp_hal::chip!());

    let tickers = [
        ("fast", Duration::from_millis(100), 5),
        ("slow", Duration::from_millis(250), 2),
    ];
    for (name, period, ticks) in tickers {
        // A task function returns an error when its pool is full; this one holds two.
        spawner.spawn(ticker(name, period, ticks).expect("the pool holds two tickers"));
    }

    let squares: Vec<u32> = (0..1000).map(|n| n * n).collect();
    println!(
        "t1: {} squares on the heap, last {}; {}",
        squares.len(),
        squares.last().copied().unwrap_or_default(),
        esp_alloc::HEAP.stats()
    );

    Timer::after(Duration::from_millis(600)).await;
    println!("t1: done at {} ms", Instant::now().as_millis());
}
