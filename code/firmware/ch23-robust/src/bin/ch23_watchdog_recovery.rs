// harness: emulate chips=s3 exit-on="recovery: done" max-seconds=30
// harness: build-only chips=s31
//! Three tasks under a supervisor that feeds the RTC watchdog, and a fault planted in
//! each of the first three boots: the sensors task waits forever, the display task
//! spins without yielding, the network task panics. Each boot reads what ended the last
//! one from RTC memory; the fourth, after three crashes in a row, starts in safe mode.
//! S3 only (the S31 just builds it): its emulated RTC watchdog does not run.

#![no_std]
#![no_main]

use core::sync::atomic::{AtomicBool, Ordering};

use ch21_storage::reset;
use ch23_robust::{kept, watchdog};
use ch23_robust_logic::{Boot, Mode, Task};
use embassy_executor::Spawner;
use embassy_time::{Duration, Timer};
use esp_backtrace as _;
use esp_hal::rtc_cntl::Rtc;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: faults
/// A fault planted in a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// Awaits something that never happens, as an I2C read from a sensor
    /// that stopped answering would: the executor runs on, the task is silent.
    Hang,
    /// Polls a flag that nothing sets, without yielding: nothing else runs.
    Spin,
    /// Unwraps a reading that is not there.
    Panic,
}

/// The fault for this boot, 1.5 s into it: one per boot, then none.
fn planted(boot: u32) -> Option<(Task, Fault)> {
    match boot {
        1 => Some((Task::Sensors, Fault::Hang)),
        2 => Some((Task::Display, Fault::Spin)),
        3 => Some((Task::Network, Fault::Panic)),
        _ => None,
    }
}

/// Set by an interrupt that is never configured.
static READY: AtomicBool = AtomicBool::new(false);

/// A step of a task's work that goes wrong.
async fn go_wrong(fault: Fault) {
    match fault {
        Fault::Hang => core::future::pending::<()>().await,
        Fault::Spin => {
            while !READY.load(Ordering::Relaxed) {
                core::hint::spin_loop();
            }
        }
        Fault::Panic => {
            let reading: Option<u16> = core::hint::black_box(None);
            let _ = reading.expect("the network task found no reading to send");
        }
    }
}
// ANCHOR_END: faults

// ANCHOR: worker
/// One of the Lab Monitor's tasks, reduced to its rhythm: a step of work every
/// `period`, a breadcrumb as it starts, a heartbeat when it ends. Between two
/// `.await`s the executor runs nothing else, so the breadcrumb names the task
/// that holds the CPU.
#[embassy_executor::task(pool_size = 3)]
async fn worker(task: Task, period: Duration, fault: Option<Fault>) {
    loop {
        Timer::after(period).await;
        watchdog::step(task);
        if let Some(fault) = fault
            && kept::uptime_ms() >= 1500
        {
            println!("recovery: the {task} task goes wrong: {fault:?}");
            go_wrong(fault).await;
        }
        watchdog::beat(task);
    }
}
// ANCHOR_END: worker

/// Every task in normal mode; in safe mode, the sensors stay off.
static ALL: [Task; 3] = Task::ALL;
static SAFE: [Task; 2] = [Task::Display, Task::Network];

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    let reset = reset::last();
    let boot = Boot::begin(reset, kept::read(), kept::last_step());
    kept::write(&boot.memory);
    println!(
        "recovery: boot {} after a {reset:?} reset: {}",
        boot.memory.boots, boot.last_end
    );

    let (watched, fault): (&'static [Task], _) = match boot.mode {
        Mode::Normal => (&ALL, planted(boot.memory.boots)),
        Mode::Safe => {
            println!(
                "recovery: {} crashes in a row: safe mode, sensors off, \
                 waiting for an update",
                boot.memory.crashes_in_a_row
            );
            (&SAFE, None)
        }
    };
    let rwdt = Rtc::new(peripherals.RTC_TIMER).rwdt;
    spawner.spawn(watchdog::supervise(rwdt, watched).expect("one supervisor"));
    for &task in watched {
        let period = Duration::from_millis(task.limit_ms() / 4);
        let fault = fault.and_then(|(at, fault)| (at == task).then_some(fault));
        spawner.spawn(worker(task, period, fault).expect("a worker for each task"));
    }
    // ANCHOR_END: main

    // ANCHOR: stable
    match boot.mode {
        Mode::Normal => {
            // A boot that lasts a minute forgives the crashes before it.
            Timer::after(Duration::from_millis(ch23_robust_logic::boot::STABLE_MS))
                .await;
            let mut memory = kept::read().unwrap_or(boot.memory);
            memory.stable();
            kept::write(&memory);
            println!("recovery: stable for a minute; the crash count starts again");
        }
        Mode::Safe => {
            Timer::after(Duration::from_secs(3)).await;
            println!("recovery: 3 s in safe mode, every watched task on time");
        }
    }
    println!("recovery: done");
    // ANCHOR_END: stable
}
