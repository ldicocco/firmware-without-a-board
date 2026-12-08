//! Chapter 17: the Lab Monitor's dashboard in a window on your computer. LVGL draws
//! through its SDL2 backend and the mouse is the finger. One thread plays the lab
//! task, a minute of the lab each second, round and round; another plays the
//! thermal sensor. The dashboard is the firmware's own, from `ch17-lab-ui`.
//!
//! From `code/desktop`: `cargo run -p ch17-desktop`

use std::thread;
use std::time::{Duration, Instant};

use ch17_lab_model::{Bench, History, scene};
use ch17_lab_ui::{
    CommandChannel, CommandReceiver, Dashboard, Links, PoolSignal, ReadingChannel,
    ReadingSender, StateSignal, ThermalSignal,
};
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use oxivgl::driver::LvglDriver;
use oxivgl::view::{View, register_view_events};
use oxivgl::widgets::{Obj, Screen, WidgetError};

/// The firmware's settings: the same lab, the alarm above 28 °C, armed.
const SEED: u32 = 17;
const LIMIT: i32 = 2800;
const ARMED: bool = true;
/// A minute of the lab each second; the thermal sensor's frames, five a second.
const MINUTE: Duration = Duration::from_secs(1);
const FRAME: Duration = Duration::from_millis(200);
/// How often the lab looks for the panel's commands between two minutes.
const POLL: Duration = Duration::from_millis(20);

/// The longest LVGL waits between two runs of its timers: its refresh period.
const LONGEST_WAIT_MS: u32 = 33;

static READINGS: ReadingChannel = Channel::new();
static STATE: StateSignal = Signal::new();
static THERMAL: ThermalSignal = Signal::new();
static COMMANDS: CommandChannel = Channel::new();
static POOL: PoolSignal = Signal::new();

// ANCHOR: lab
/// The firmware's lab task, as a thread: each minute the readings and the alarms'
/// changes; between minutes, the panel's commands, applied as they come.
fn lab(mut bench: Bench, readings: ReadingSender, commands: CommandReceiver) {
    let mut due = Instant::now() + MINUTE;
    loop {
        while let Ok(command) = commands.try_receive() {
            if bench.apply(command) {
                println!("lab: {command}");
                STATE.signal(bench.state());
            }
        }
        if Instant::now() >= due {
            due += MINUTE;
            let (sample, events) = bench.tick();
            for event in &events {
                println!("lab: {event}");
            }
            // The window may be held still while it is dragged: a missed
            // minute is a gap in the chart, not a stalled lab.
            let _ = readings.try_send(sample);
            if !events.is_empty() {
                STATE.signal(bench.state());
            }
        }
        thread::sleep(POLL);
    }
}

/// The thermal sensor: a new frame five times a second.
fn thermal() {
    let start = Instant::now();
    loop {
        let at_ms = u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX);
        THERMAL.signal(scene(at_ms));
        thread::sleep(FRAME);
    }
}
// ANCHOR_END: lab

// ANCHOR: main
fn main() -> Result<(), WidgetError> {
    let lvgl = LvglDriver::sdl(480, 480)
        .title(c"Lab Monitor: dashboard")
        .build();

    let mut bench = Bench::new(SEED, LIMIT, ARMED);
    let mut history = History::new();
    bench.backfill(&mut history);
    let initial = bench.state();
    thread::spawn(move || lab(bench, READINGS.sender(), COMMANDS.receiver()));
    thread::spawn(thermal);

    // What `Ui::run` does on the chip, as in Chapter 16's desktop program.
    let mut dashboard = Dashboard::new(Links {
        readings: READINGS.receiver(),
        state: &STATE,
        thermal: &THERMAL,
        commands: COMMANDS.sender(),
        pool: &POOL,
        history,
        initial,
    });
    let screen = Screen::active().expect("the SDL backend made a screen");
    let container = Obj::from_raw_non_owning(screen.handle());
    dashboard.create(&container)?;
    register_view_events(&mut dashboard, &container);
    loop {
        dashboard.update()?;
        let wait = lvgl.timer_handler().clamp(1, LONGEST_WAIT_MS);
        thread::sleep(Duration::from_millis(u64::from(wait)));
    }
}
// ANCHOR_END: main
