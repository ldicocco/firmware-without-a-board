// harness: emulate exit-on="t4_lvgl: done" max-seconds=20 screen=t4-lvgl args="--script code/firmware/trials/t4-lvgl/scripts/taps.txt" args-s3="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8" args-s31="--board mosaico"
//! Trial T4, step 2: LVGL on Chapter 15's boards. oxivgl's flush pipeline sends
//! each rendered strip to the panel from a task on an interrupt executor, Chapter
//! 15's touch sampler feeds LVGL's pointer from the same executor, and the main task
//! runs LVGL: a button that counts taps. After three taps, once LVGL has had time to
//! draw the last, it prints its counts.

#![no_std]
#![no_main]

use core::fmt::Write;
use core::sync::atomic::{AtomicU32, Ordering};

#[cfg(feature = "s3")]
use ch14_large_panels_logic::ByteOrder;
#[cfg(feature = "s3")]
use ch15_touch::lcd4b::{self as board, RgbScreen as Screen};
#[cfg(feature = "s31")]
use ch15_touch::mosaico::{self as board};
#[cfg(feature = "s31")]
use ch15_touch::screen::AmoledScreen as Screen;
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_time::{Duration, Instant};
use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::interrupt::Priority;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_rtos::embassy::InterruptExecutor;
use oxivgl::display::{Buffers, COLOR_BUF_LINES, LvglBuffers};
use oxivgl::enums::EventCode;
use oxivgl::event::Event;
use oxivgl::flush_pipeline::{
    DisplayOutput, SemaphoreFlushSync, UiError, flush_frame_buffer, set_flush_sync,
};
use oxivgl::indev::{PointerIndev, PointerState};
use oxivgl::style::{Selector, Style, StyleBuilder};
use oxivgl::view::{NavAction, RenderConfig, Ui, View};
use oxivgl::widgets::{Align, Button, Child, Label, Obj, WidgetError};
use static_cell::{ConstStaticCell, StaticCell};

esp_bootloader_esp_idf::esp_app_desc!();

const WIDTH: u16 = 480;
const HEIGHT: u16 = 480;
const BUFFER_BYTES: usize = WIDTH as usize * COLOR_BUF_LINES * 2;
/// How long after the third tap the program waits before it reports, so that LVGL
/// has drawn the new count and the flush task has sent it (Chapter 16's `SETTLE`).
const SETTLE: Duration = Duration::from_millis(200);

static BUFFERS: ConstStaticCell<LvglBuffers<BUFFER_BYTES>> =
    ConstStaticCell::new(LvglBuffers::new());
static FAST: StaticCell<InterruptExecutor<2>> = StaticCell::new();
static POINTER: PointerState = PointerState::new();
static FLUSHES: AtomicU32 = AtomicU32::new(0);
static FLUSHED_BYTES: AtomicU32 = AtomicU32::new(0);

/// The board's screen as oxivgl's flush pipeline sees it.
struct Panel(Screen);

impl DisplayOutput for Panel {
    async fn show_raw_data(
        &mut self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        data: &[u8],
    ) -> Result<(), UiError> {
        let area = Rectangle::new(
            Point::new(x.into(), y.into()),
            Size::new(w.into(), h.into()),
        );
        FLUSHES.fetch_add(1, Ordering::Relaxed);
        FLUSHED_BYTES
            .fetch_add(u32::try_from(data.len()).unwrap_or(0), Ordering::Relaxed);
        #[cfg(feature = "s3")]
        let written = self.0.write(area, data, ByteOrder::Big);
        #[cfg(feature = "s31")]
        let written = self.0.write(area, data).await;
        written.map_err(|_| UiError::Display)
    }
}

/// Starts the board on the interrupt executor, where its drivers then run: esp-hal's
/// async drivers stay on the executor that made them. Then flushes LVGL's strips
/// and feeds its pointer, both at once.
#[embassy_executor::task]
async fn devices(parts: board::Parts) {
    let board = board::start(parts).await.expect("the board starts");
    println!("touch: {}", board.about);
    join(flush_frame_buffer(Panel(board.screen)), touch(board.touch)).await;
}

async fn touch(mut touch: board::Touch) {
    loop {
        match touch.next().await {
            Ok(report) => match report.points.first() {
                Some(&(_, point)) => {
                    let x = u16::try_from(point.x).unwrap_or(0);
                    let y = u16::try_from(point.y).unwrap_or(0);
                    POINTER.touch(x, y);
                }
                None => POINTER.release(),
            },
            Err(error) => println!("touch: {error}"),
        }
    }
}

#[derive(Default)]
struct Hello {
    button: Option<Button<'static>>,
    count: Option<Label<'static>>,
    taps: u32,
    last_tap: Option<Instant>,
    reported: bool,
    /// Kept so that they live as long as the screen: the title and the style, and
    /// the caption, which the button deletes with itself.
    _title: Option<Label<'static>>,
    _caption: Option<Child<Label<'static>>>,
    _background: Option<Style>,
}

impl View for Hello {
    fn create(&mut self, container: &Obj<'static>) -> Result<(), WidgetError> {
        let mut background = StyleBuilder::new();
        background.bg_color_hex(0x10_20_30).bg_opa(255);
        let background = background.build();
        container.add_style(&background, Selector::DEFAULT);
        self._background = Some(background);
        let title = Label::new(container)?;
        title.text("Trial T4").align(Align::TopMid, 0, 90);
        let button = Button::new(container)?;
        button.size(160, 70).center();
        button.bubble_events();
        let label = Label::new(&button)?;
        label.text("Tap me").center();
        let count = Label::new(container)?;
        count.text("0 taps").align(Align::BottomMid, 0, -110);
        self._title = Some(title);
        self._caption = Some(Child::new(label));
        self.button = Some(button);
        self.count = Some(count);
        Ok(())
    }

    fn on_event(&mut self, event: &Event) -> NavAction {
        if let Some(button) = &self.button
            && event.matches(button, EventCode::CLICKED)
        {
            self.taps += 1;
            self.last_tap = Some(Instant::now());
            println!("ui: tap {}", self.taps);
            let mut text = heapless::String::<16>::new();
            let _ = write!(text, "{} taps", self.taps);
            if let Some(count) = &self.count {
                count.text(&text);
            }
        }
        NavAction::None
    }

    fn update(&mut self) -> Result<NavAction, WidgetError> {
        let settled = self.last_tap.is_some_and(|at| at.elapsed() >= SETTLE);
        if self.taps == 3 && settled && !self.reported {
            self.reported = true;
            let mut monitor = oxivgl_sys::lv_mem_monitor_t::default();
            // SAFETY: called from the LVGL task.
            unsafe { oxivgl_sys::lv_mem_monitor(&mut monitor) };
            println!(
                "lvgl: pool {} bytes, {} used, {} at most",
                monitor.total_size,
                monitor.total_size.saturating_sub(monitor.free_size),
                monitor.max_used
            );
            println!(
                "flush: {} strips, {} bytes",
                FLUSHES.load(Ordering::Relaxed),
                FLUSHED_BYTES.load(Ordering::Relaxed)
            );
            println!("heap: {}", esp_alloc::HEAP.stats());
            println!("t4_lvgl: done");
        }
        Ok(NavAction::None)
    }
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 96 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("t4_lvgl: on the {}", esp_hal::chip!());

    let fast = FAST
        .init(InterruptExecutor::new(peripherals.FROM_CPU_INTR2))
        .start(Priority::Priority2);
    set_flush_sync(SemaphoreFlushSync::leak_isr());
    #[cfg(feature = "s3")]
    let parts = ch15_touch::lcd4b_board!(peripherals);
    #[cfg(feature = "s31")]
    let parts = ch15_touch::mosaico_board!(peripherals);
    fast.spawn(devices(parts).expect("one devices task"));

    let ui = Ui::init(
        i32::from(WIDTH),
        i32::from(HEIGHT),
        Buffers::partial(BUFFERS.take()),
    );
    let _pointer = PointerIndev::new(&POINTER).expect("LVGL has memory for a pointer");
    ui.run(Hello::default(), RenderConfig::default()).await
}
