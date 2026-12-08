//! Chapter 16: the bench panel in a window on your computer. LVGL draws through
//! its SDL2 backend, the mouse is the finger, and a thread plays the sensor task,
//! going round the heater profile every ten seconds. The panel is the firmware's
//! own, from `ch16-lab-ui`: what you change here, you flash unchanged.
//!
//! From `code/desktop`: `cargo run -p ch16-desktop`

use std::thread;
use std::time::{Duration, Instant};

use ch06_sensor_pipeline_logic::Temperature;
use ch16_lab_ui::{
    Bench, BenchSensor, Links, SettingChannel, SettingReceiver, StatusSignal,
};
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use oxivgl::driver::LvglDriver;
use oxivgl::view::{View, register_view_events};
use oxivgl::widgets::{Obj, Screen, WidgetError};

/// A sample every 100 ms, round a profile that ends at 8 s.
const PERIOD_MS: usize = 100;
const PERIOD: Duration = Duration::from_millis(100);
const CYCLE_MS: u32 = 10_000;

/// The settings the panel starts with: armed, above 28 °C.
const LIMIT: Temperature = Temperature::from_centi(2800);
const ARMED: bool = true;

/// The longest LVGL waits between two runs of its timers: its refresh period.
const LONGEST_WAIT_MS: u32 = 33;

static STATUS: StatusSignal = Signal::new();
static SETTINGS: SettingChannel = Channel::new();

// ANCHOR: sensor
/// The firmware's sensor task, as a thread: the same sensor, the same links.
fn sensor(settings: SettingReceiver) {
    let mut bench = BenchSensor::new(LIMIT, ARMED);
    let mut due = Instant::now();
    for at_ms in (0..CYCLE_MS).step_by(PERIOD_MS).cycle() {
        while let Ok(setting) = settings.try_receive() {
            bench.apply(setting);
            println!("sensor: {setting} at {at_ms} ms");
        }
        let (status, alarm) = bench.sample(at_ms);
        if let Some(alarm) = alarm {
            println!("sensor: {alarm}");
        }
        STATUS.signal(status);
        due += PERIOD;
        thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}
// ANCHOR_END: sensor

// ANCHOR: main
fn main() -> Result<(), WidgetError> {
    let lvgl = LvglDriver::sdl(480, 480)
        .title(c"Lab Monitor: bench")
        .build();
    thread::spawn(|| sensor(SETTINGS.receiver()));

    // What `Ui::run` does on the chip: build the view on the active screen,
    // route its events to it, then run LVGL's timers and the view's updates.
    let mut bench = Bench::new(Links {
        status: &STATUS,
        settings: SETTINGS.sender(),
        limit: LIMIT,
        armed: ARMED,
    });
    let screen = Screen::active().expect("the SDL backend made a screen");
    let container = Obj::from_raw_non_owning(screen.handle());
    bench.create(&container)?;
    register_view_events(&mut bench, &container);
    loop {
        bench.update()?;
        let wait = lvgl.timer_handler().clamp(1, LONGEST_WAIT_MS);
        thread::sleep(Duration::from_millis(u64::from(wait)));
    }
}
// ANCHOR_END: main
