// harness: emulate exit-on="t9: done" max-seconds=20
//! Trial T9: start the second core with an executor, send values across
//! cores, write flash while it runs, and keep a ticker on time with an
//! interrupt executor while thread mode computes.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_time::{Duration, Instant, Ticker, Timer};
use esp_backtrace as _;
use esp_hal::flash::{Config, Flash, MultiCoreStrategy};
use esp_hal::interrupt::Priority;
use esp_hal::system::{Cpu, Stack};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_rtos::embassy::{Executor, InterruptExecutor};
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

static FROM_CORE1: Channel<CriticalSectionRawMutex, (u32, u64), 4> = Channel::new();

#[embassy_executor::task]
async fn counter() {
    println!("t9: counter runs on {:?}", Cpu::current());
    for n in 0..3u32 {
        Timer::after_millis(20).await;
        // Busy work on core 1, to see both cores advance.
        let mut x: u64 = 1;
        for i in 0..20_000u64 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(i);
        }
        FROM_CORE1.send((n, x)).await;
    }
}

#[embassy_executor::task(pool_size = 2)]
async fn ticker(name: &'static str, period_ms: u64, count: u32) {
    let mut ticker = Ticker::every(Duration::from_millis(period_ms));
    let mut due = Instant::now() + Duration::from_millis(period_ms);
    let mut worst = Duration::from_ticks(0);
    for _ in 0..count {
        ticker.next().await;
        let late = Instant::now().saturating_duration_since(due);
        worst = worst.max(late);
        due += Duration::from_millis(period_ms);
    }
    println!(
        "t9: {name} on {:?}: worst lateness {} us",
        Cpu::current(),
        worst.as_micros()
    );
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!(
        "t9: two cores on the {}, main on {:?}",
        esp_hal::chip!(),
        Cpu::current()
    );

    // Flash before the second core starts, then while it runs: first with the
    // strategy that refuses while the other core runs, then with auto-park.
    // SAFETY (each write): 0x3f_0000 lies past the image, in flash that
    // nothing maps or reads.
    let strict = Config::default().with_multi_core_strategy(MultiCoreStrategy::Error);
    let mut flash = Flash::new(peripherals.FLASH, strict).unwrap();
    let word = [0x5a5a_5a5a];
    println!("t9: write with one core: {:?}", unsafe {
        flash.write(0x3f_0000, &word)
    });

    static STACK: StaticCell<Stack<8192>> = StaticCell::new();
    let stack = STACK.init(Stack::new());
    esp_rtos::start_second_core(peripherals.CPU_CTRL, stack, || {
        static EXECUTOR: StaticCell<Executor> = StaticCell::new();
        EXECUTOR.init(Executor::new()).run(|spawner| {
            spawner.spawn(counter().unwrap());
        });
    });
    for _ in 0..3 {
        let (n, x) = FROM_CORE1.receive().await;
        println!(
            "t9: from core 1: {n} ({x:#x}) at {} ms",
            Instant::now().as_millis()
        );
    }
    println!("t9: write with two cores: {:?}", unsafe {
        flash.write(0x3f_0004, &word)
    });
    flash.apply_config(&Config::default()).unwrap();
    println!("t9: write with auto-park: {:?}", unsafe {
        flash.write(0x3f_0008, &word)
    });

    // A 5 ms ticker in thread mode, and one in an interrupt executor, while
    // thread mode computes for 50 ms without yielding.
    static HIGH: StaticCell<InterruptExecutor<2>> = StaticCell::new();
    let high = HIGH.init(InterruptExecutor::new(peripherals.FROM_CPU_INTR2));
    let high_spawner = high.start(Priority::Priority2);
    high_spawner.spawn(ticker("interrupt-mode ticker", 5, 40).unwrap());
    spawner.spawn(ticker("thread-mode ticker", 5, 40).unwrap());
    Timer::after_millis(20).await;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(50) {}
    println!("t9: busy 50 ms done at {} ms", Instant::now().as_millis());
    Timer::after_millis(300).await;
    println!("t9: done");
}
