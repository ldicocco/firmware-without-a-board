//! The start-up, and which task runs where:
//!
//! | Executor | Tasks |
//! | --- | --- |
//! | interrupt, priority 2 (`FROM_CPU_INTR1`) | the board: panel, touch, sensors, speaker, ring |
//! | thread mode | LVGL and the view; lab, keeper, network, MQTT, updater, supervisor |
//!
//! All of it on core 0, as Chapter 17 ran LVGL: the chapter explains why the
//! second core stays idle. esp-radio's own threads run beside the executor,
//! and take the CPU whenever LVGL's render task blocks on a flush.
//!
//! Every program of the crate calls [`run`] with its [`Build`]: its
//! self-test, the faults a test plants, and whether it has Bluetooth LE.

use core::sync::atomic::{AtomicU8, Ordering};

use ch17_lab_model::History;
use ch17_lab_ui::Links;
use ch18_wifi::link::LINK;
use ch21_storage::reset;
use ch21_storage_logic::Stamped;
use ch21_storage_logic::event::Event as Logged;
use ch23_robust::updater::SelfTest;
use ch23_robust::{kept, watchdog};
use ch23_robust_logic::{Boot, Mode, Task};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Timer, with_timeout};
use esp_hal::clock::CpuClock;
use esp_hal::rtc_cntl::{Rtc, Rwdt};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use lab_ui::{BoardLinks, Feeds, LabView};
use oxivgl::view::RenderConfig;
use static_cell::StaticCell;

use crate::bsp;
use crate::flash::{Flash, Shared};
use crate::lab::{self, Lab};
use crate::links::{
    COMMANDS, CUES, POOL, PRESENT, READINGS, RING, SAMPLES, STATE, STATUS, THERMAL,
    TILT,
};
use crate::update::{self, Slots};
use crate::{net, page};

// ANCHOR: build
/// What one program of the crate is.
#[derive(Clone, Copy)]
pub struct Build {
    /// Checked when an update first runs, before it may confirm itself.
    pub self_test: SelfTest,
    /// The fault planted in a task for boot `n` since the power came on: none
    /// in the product, one per boot in the watchdog's test build.
    pub faults: fn(u32) -> Option<(Task, Fault)>,
    /// Bluetooth LE: the S3's `ble` build only.
    pub ble: bool,
}

impl Build {
    /// The product: nothing to check beyond the network and the sensors, and
    /// no faults.
    pub const PRODUCT: Self = Self {
        self_test: || Ok(()),
        faults: |_| None,
        ble: false,
    };
}

/// A fault planted in a task, as Chapter 23's watchdog test planted them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Fault {
    /// Awaits something that never happens.
    Hang = 1,
    /// Loops without yielding.
    Spin,
    /// Unwraps a reading that is not there.
    Panic,
}
// ANCHOR_END: build

/// The tasks the supervisor watches: the lab task, which takes the sensors'
/// samples, and the display. The network's waits take seconds on purpose (a
/// connection's timeout, a DNS query), so its task is not watched; a panic
/// there still restarts the chip and leaves a record.
static WATCHED: [Task; 2] = [Task::Sensors, Task::Display];
/// In safe mode the sensors are off.
static SAFE: [Task; 1] = [Task::Display];
/// The longest the supervisor waits for the panel, then for the link.
const START_UP: Duration = Duration::from_secs(10);
/// When a planted fault strikes: well after the panel's first frame.
const FAULT_AT_MS: u32 = 8_000;

/// The planted fault: its task's number and the fault's, zero for none.
static PLANTED: [AtomicU8; 2] = [AtomicU8::new(0), AtomicU8::new(0)];
/// Raised by the display's first heartbeat: the supervisor starts then.
static DISPLAY_UP: Signal<CriticalSectionRawMutex, ()> = Signal::new();

// ANCHOR: fault_point
/// Runs the fault planted in `task`, once its time has come: a spin or a
/// panic here. A hang is the caller's to do, since only a task can await
/// forever: this returns it.
pub fn fault_point(task: Task) -> Option<Fault> {
    let planted = [Fault::Hang, Fault::Spin, Fault::Panic]
        .into_iter()
        .find(|&fault| PLANTED[1].load(Ordering::Relaxed) == u8::from(fault))
        .filter(|_| PLANTED[0].load(Ordering::Relaxed) == u8::from(task))
        .filter(|_| kept::uptime_ms() >= FAULT_AT_MS)?;
    PLANTED[0].store(0, Ordering::Relaxed);
    println!("faults: the {task} task goes wrong: {planted:?}");
    match planted {
        Fault::Hang => return Some(Fault::Hang),
        Fault::Spin => loop {
            core::hint::spin_loop();
        },
        Fault::Panic => {
            let reading: Option<u16> = core::hint::black_box(None);
            let _ = reading.expect("the lab task found no reading");
        }
    }
    None
}
// ANCHOR_END: fault_point

/// A fault's number in `PLANTED`: its discriminant, from 1.
impl From<Fault> for u8 {
    fn from(fault: Fault) -> Self {
        fault as u8
    }
}

/// The display's heartbeat, from the view's every update.
fn display_beat() {
    watchdog::step(Task::Display);
    let _ = fault_point(Task::Display);
    watchdog::beat(Task::Display);
    DISPLAY_UP.signal(());
}

// ANCHOR: guard
/// Starts the supervisor once the start-up is over: the panel has drawn,
/// so the display has a heartbeat to give, and the first join has ended,
/// whose WPA2 key derivation holds the only core for half a second on the S3.
/// A panel that never draws leaves the lab task watched alone.
#[embassy_executor::task]
async fn guard(spawner: Spawner, rwdt: Rwdt, safe: bool) {
    let up = with_timeout(START_UP, DISPLAY_UP.wait()).await;
    let mut link = LINK.receiver().expect("a free receiver");
    let _ = with_timeout(START_UP, link.get_and(|state| state.is_online())).await;
    let watched: &'static [Task] = match (safe, up) {
        (false, Ok(())) => &WATCHED,
        (true, Ok(())) => &SAFE,
        (false, Err(_)) => &WATCHED[..1],
        (true, Err(_)) => &[],
    };
    spawner.spawn(watchdog::supervise(rwdt, watched).expect("one supervisor"));
    let plural = if watched.len() == 1 { "" } else { "s" };
    println!("supervisor: watching {} task{plural}", watched.len());
}

/// A boot that lasts a minute forgives the crashes before it.
#[embassy_executor::task]
async fn stable(boot: ch23_robust_logic::Memory) {
    Timer::after(Duration::from_millis(ch23_robust_logic::boot::STABLE_MS)).await;
    let mut memory = kept::read().unwrap_or(boot);
    memory.stable();
    kept::write(&memory);
    println!("start: stable for a minute; the crash count starts again");
}
// ANCHOR_END: guard
// ANCHOR: run
/// The firmware: the boot's checks, the tasks, then the panel, all on one
/// core.
pub async fn run(spawner: Spawner, build: Build) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // The board says how much internal RAM the heap may take, and where.
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: bsp::RECLAIMED_HEAP);
    if bsp::DRAM_HEAP != 0 {
        esp_alloc::heap_allocator!(size: bsp::DRAM_HEAP);
    }
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("lab-monitor: {}", bsp::BOARD);

    // Chapter 23: how the last run ended, and whether this one is safe.
    let reset = reset::last();
    let boot = Boot::begin(reset, kept::read(), kept::last_step());
    kept::write(&boot.memory);
    kept::clear_step();
    println!(
        "start: {} after a {reset:?} reset: {}",
        boot.memory.boots, boot.last_end
    );
    let safe = boot.mode == Mode::Safe;
    if safe {
        println!(
            "start: {} crashes in a row: safe mode, sensors off, waiting for an update",
            boot.memory.crashes_in_a_row
        );
    } else if let Some((task, fault)) = (build.faults)(boot.memory.boots) {
        PLANTED[0].store(u8::from(task), Ordering::Relaxed);
        PLANTED[1].store(u8::from(fault), Ordering::Relaxed);
    }

    // The flash: the slots first, which may end this boot.
    let mut flash = match Flash::new(peripherals.FLASH) {
        Ok(flash) => flash,
        Err(error) => {
            println!("flash: {error}");
            return;
        }
    };
    let slots = match Slots::read(&mut flash) {
        Ok(slots) => slots,
        Err(error) => {
            println!("ota: {error}");
            return;
        }
    };
    println!(
        "ota: {} {} in {:?}: {}",
        slots.info.project, slots.info.version, slots.running, slots.at_boot
    );
    if let Some(failed) = &slots.rolled_back {
        println!(
            "ota: {} failed its trial; it will not be taken again",
            failed.version
        );
    }
    update::settle(&mut flash, &slots, build.self_test);
    let settings = match flash.load_settings().await {
        Ok(loaded) => loaded.settings,
        Err(error) => {
            println!("settings: {error}; the defaults");
            Default::default()
        }
    };
    println!("settings: {settings}");
    let boot_number = flash.count_boot().await.unwrap_or(0);
    let booted = Stamped {
        boot: boot_number,
        uptime_ms: kept::uptime_ms(),
        event: Logged::Boot(reset),
    };
    if let Err(error) = flash.append(&booted).await {
        println!("log: {error}");
    }
    static FLASH: StaticCell<Shared> = StaticCell::new();
    let flash: &'static Shared = FLASH.init(Mutex::new(flash));
    println!(
        "memory: {} bytes of internal heap free before the tasks",
        esp_alloc::HEAP.free()
    );
    // ANCHOR_END: run

    // ANCHOR: tasks
    let initial = lab::initial_state(&settings);
    let lab = Lab {
        board: &bsp::BOARD,
        settings,
        sense: !safe,
        safe_mode: safe,
    };
    spawner.spawn(lab::lab(lab).expect("one lab task"));
    spawner.spawn(lab::keeper(flash, boot_number).expect("one keeper"));
    if let Some(stack) = net::start(spawner, peripherals.WIFI) {
        spawner.spawn(net::mqtt(stack, initial.clone()).expect("one MQTT task"));
        spawner.spawn(update::updater(flash, stack, slots).expect("one updater"));
        page::start(spawner, stack);
    }
    #[cfg(feature = "ble")]
    if build.ble {
        crate::ble::start(spawner, peripherals.BT);
    }
    let rwdt = Rtc::new(peripherals.RTC_TIMER).rwdt;
    spawner.spawn(guard(spawner, rwdt, safe).expect("one guard"));
    if !safe {
        spawner.spawn(stable(boot.memory).expect("one stable timer"));
    }
    // ANCHOR_END: tasks

    // ANCHOR: panel
    // The board's task on an interrupt executor; LVGL and the view on this
    // one, for good.
    let board = BoardLinks {
        samples: &SAMPLES,
        present: &PRESENT,
        thermal: &THERMAL,
        tilt: &TILT,
        cues: &CUES,
        ring: &RING,
        sense: !safe,
    };
    let parts = bsp::board_parts!(peripherals);
    let lvgl = match bsp::start(parts, peripherals.FROM_CPU_INTR1, board) {
        Ok(lvgl) => lvgl,
        Err(error) => {
            println!("lvgl: {error:?}");
            return;
        }
    };
    let face = Links {
        readings: READINGS.receiver(),
        state: &STATE,
        thermal: &THERMAL,
        commands: COMMANDS.sender(),
        pool: &POOL,
        history: History::new(),
        initial,
    };
    let feeds = Feeds {
        status: &STATUS,
        tilt: &TILT,
        beat: display_beat,
    };
    let view = LabView::new(&bsp::BOARD, bsp::SIZE, face, feeds);
    // Held while the view runs: LVGL forgets a pointer device once it is
    // dropped, and the panel would no longer take touches.
    let _pointer = lvgl.pointer;
    lvgl.ui.run(view, RenderConfig::default()).await
    // ANCHOR_END: panel
}
