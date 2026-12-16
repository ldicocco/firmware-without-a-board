// harness: emulate exit-on="ch16_lvgl_hello: done" max-seconds=20 screen=ch16-lvgl-hello args="--script code/firmware/ch16-lvgl/scripts/taps.txt" args-s3="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8" args-s31="--board mosaico"
//! Chapter 16: LVGL's first screen, a title, a button and a counter. Chapter 15's
//! touch sampler feeds LVGL's pointer; each tap on the button counts. After three
//! taps the program reports LVGL's pool, the heap and the strips it sent.
//!
//! From the repository's root, on the ESP-Mosaico (or `s3` and `--board
//! waveshare-lcd4b --flash-mb 16 --psram-mb 8` for the ESP32-S3):
//! `tools/fw.py s31 run -p ch16-lvgl --bin ch16_lvgl_hello -- --board mosaico
//! --script code/firmware/ch16-lvgl/scripts/taps.txt --tft-png hello.png`

#![no_std]
#![no_main]

use core::fmt::Write;

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant};
use esp_alloc::MemoryCapability;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use oxivgl::enums::EventCode;
use oxivgl::event::Event;
use oxivgl::fonts::MONTSERRAT_28;
use oxivgl::style::{Selector, Style, StyleBuilder};
use oxivgl::view::{NavAction, RenderConfig, View};
use oxivgl::widgets::{Align, Button, Child, Label, Obj, WidgetError};

esp_bootloader_esp_idf::esp_app_desc!();

/// The taps the script makes, and how long after the last one the program waits
/// for LVGL to draw it before it reports.
const TAPS: u32 = 3;
const SETTLE: Duration = Duration::from_millis(200);

// ANCHOR: view
/// The screen: a title, a button with a caption, and a counter under it.
#[derive(Default)]
struct Hello {
    widgets: Option<Widgets>,
    taps: u32,
    last_tap: Option<Instant>,
    reported: bool,
}

struct Widgets {
    button: Button<'static>,
    /// The caption belongs to the button, which deletes it: `Child` keeps
    /// oxivgl from deleting it a second time.
    _caption: Child<Label<'static>>,
    count: Label<'static>,
    _title: Label<'static>,
    _large: Style,
}

impl View for Hello {
    fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
        let mut large = StyleBuilder::new();
        large.text_font(MONTSERRAT_28);
        let large = large.build();

        let title = Label::new(screen)?;
        title
            .text("Lab Monitor")
            .add_style(&large, Selector::DEFAULT)
            .align(Align::Center, 0, -120);

        let button = Button::new(screen)?;
        button.size(160, 70).center();
        // Events on the button travel up to the screen, where `on_event` sees them.
        button.bubble_events();
        let caption = Label::new(&button)?;
        caption.text("Count").center();

        let count = Label::new(screen)?;
        count.text("No taps yet").align(Align::Center, 0, 100);

        self.widgets = Some(Widgets {
            button,
            _caption: Child::new(caption),
            count,
            _title: title,
            _large: large,
        });
        Ok(())
    }

    fn on_event(&mut self, event: &Event) -> NavAction {
        let Some(widgets) = &self.widgets else {
            return NavAction::None;
        };
        if event.matches(&widgets.button, EventCode::CLICKED) {
            self.taps += 1;
            self.last_tap = Some(Instant::now());
            println!("ui: tap {}", self.taps);
            let mut text = heapless::String::<16>::new();
            let _ = write!(text, "Taps: {}", self.taps);
            widgets.count.text(&text);
        }
        NavAction::None
    }

    fn update(&mut self) -> Result<NavAction, WidgetError> {
        let settled = self.last_tap.is_some_and(|at| at.elapsed() >= SETTLE);
        if self.taps == TAPS && settled && !self.reported {
            self.reported = true;
            report();
        }
        Ok(NavAction::None)
    }
}
// ANCHOR_END: view

// ANCHOR: report
/// Where the memory went, and what the panel was sent.
fn report() {
    let pool = ch16_lab_ui::pool();
    println!(
        "lvgl: pool {} bytes, {} in use, {} at most",
        pool.size, pool.used, pool.peak
    );
    // The heap's internal RAM: oxivgl's allocations. On the S3, PSRAM holds Chapter
    // 15's two framebuffers, which never change after start-up, so the rest of the
    // heap's peak is internal RAM.
    let heap = esp_alloc::HEAP.stats();
    let (mut size, mut used, mut external) = (0, 0, 0);
    for region in heap.region_stats.iter().flatten() {
        if region.capabilities.contains(MemoryCapability::External) {
            external += region.used;
        } else {
            size += region.size;
            used += region.used;
        }
    }
    let peak = heap.max_usage - external;
    println!("heap: {size} bytes of internal RAM, {used} in use, {peak} at most");
    let (strips, bytes) = ch16_lvgl::strips();
    println!("flush: {strips} strips, {bytes} bytes");
    println!("ch16_lvgl_hello: done");
}
// ANCHOR_END: report

// ANCHOR: main
#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // Internal RAM for oxivgl's own allocations, such as styles and the flush
    // semaphore. LVGL's widgets and its scratch while it renders are in its pool.
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch16_lvgl_hello: on the {}", esp_hal::chip!());

    let parts = ch16_lvgl::board_parts!(peripherals);
    let lvgl =
        ch16_lvgl::start(parts, peripherals.FROM_CPU_INTR1).expect("LVGL starts");
    // Held while the UI runs: dropping it would remove LVGL's input device.
    let _pointer = lvgl.pointer;
    lvgl.ui.run(Hello::default(), RenderConfig::default()).await
}
// ANCHOR_END: main
