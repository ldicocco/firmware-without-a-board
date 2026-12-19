//! The Lab Monitor's board support for Waveshare's ESP32-S3-Touch-LCD-4B
//! (Chapter 25): what the S3's firmware has that the S31's does not.
//!
//! - The 480 × 480 RGB panel through LCD_CAM, scanned out of a framebuffer in
//!   PSRAM (Chapter 14), with LVGL's strips copied into it (Chapter 16).
//! - The GT911 and the sensor board on one I²C bus, I2C0 on GPIO 47 and 48,
//!   shared through a mutex inside the board's one task, with the product's
//!   tilt sensor, an MPU-6500, beside them.
//! - The alarm's chimes (Chapter 13) through I²S0 and the board's ES8311
//!   codec, which the task brings up over the same bus.
//! - The status ring: twelve WS2812s on GPIO 15, driven by the RMT as in
//!   Chapter 12.
//!
//! `start` runs all of it on an interrupt executor of the core that calls it,
//! and returns LVGL, ready for the Lab Monitor's view. `bsp-mosaico` has the
//! same items for the ESP-Mosaico; the firmware picks one with its feature.

#![no_std]

#[cfg(not(feature = "s3"))]
compile_error!("bsp-lcd4b is the ESP32-S3's board: enable its feature `s3`");

use allocator_api2::vec::Vec;
use ch12_leds_pwm_encoders_logic::Rgb;
use ch12_leds_pwm_encoders_logic::ws2812::{Timing, pulses};
use ch13_adc_i2s_logic::{Sound, write_stereo16};
use ch14_large_panels::board::Lcd4bParts;
use ch14_large_panels::rgb::{
    self, BLOCK_BYTES, BOUNCE_DESCRIPTORS, Block, FRAME_BYTES, Scanout,
};
use ch14_large_panels_logic::ByteOrder;
use ch15_touch::sampler::{Sampler, Wake};
use ch15_touch_logic::gt911::{Address, Gt911};
use ch15_touch_logic::{TouchController, Transform};
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_futures::join::join5;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Duration, Ticker};
use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;
use esp_alloc::ExternalMemory;
use esp_hal::Async;
use esp_hal::dma::DmaDescriptor;
use esp_hal::dma_tx_stream_buffer;
use esp_hal::gpio::Level;
use esp_hal::i2c::master::I2c;
use esp_hal::i2s::master::{Channels, DataFormat, I2s, TdmConfig};
use esp_hal::interrupt::Priority;
use esp_hal::peripherals::{
    DMA_CH1, FROM_CPU_INTR2, GPIO5, GPIO6, GPIO7, GPIO15, GPIO16, I2S0, PSRAM, RMT,
    RMT_CH0, RMT_CH1, RMT_CH2, RMT_CH3, RMT_CH4, RMT_CH5, RMT_CH6,
};
use esp_hal::psram::{Psram, PsramConfig};
use esp_hal::rmt::{PulseCode, Rmt, RmtConfig, TxChannel, TxConfig, TxError};
use esp_hal::time::Rate;
use esp_println::println;
use esp_rtos::embassy::InterruptExecutor;
use lab_core::board::{CODEC, RING, TILT};
use lab_core::links::{CueChannel, RingSignal};
use lab_core::wiring::LCD4B;
use lab_core::{BoardInfo, Extras, Ring, Shape, Tilt, thermal};
use lab_drivers::{Es8311, Mpu6500, SensorBoard};
use lab_ui::BoardLinks;
use oxivgl::display::{Buffers, COLOR_BUF_LINES, LvglBuffers};
use oxivgl::flush_pipeline::{
    DisplayOutput, SemaphoreFlushSync, UiError, flush_frame_buffer, set_flush_sync,
};
use oxivgl::indev::{PointerIndev, PointerState};
use oxivgl::view::Ui;
use oxivgl::widgets::WidgetError;
use static_cell::{ConstStaticCell, StaticCell};

#[doc(hidden)]
pub use ch14_large_panels;

// ANCHOR: board
/// What this board has, for the parts of the firmware that do not care which
/// board it is.
pub const BOARD: BoardInfo = BoardInfo {
    name: "waveshare-lcd4b",
    chip: "esp32s3",
    shape: Shape::Square,
    ble: true,
    carrier: LCD4B,
    extras: Extras::LCD4B,
};

/// The panel, in pixels.
pub const SIZE: (i32, i32) = (480, 480);
// ANCHOR_END: board

// ANCHOR: heap
/// The heap in internal RAM, in bytes: all of the RAM the second-stage
/// bootloader used (64 KiB of its 64.02), and none of the main RAM, which
/// LVGL's pool and the main stack need. The main stack is what the main RAM
/// leaves over, and LVGL draws on it: with 16 KiB of heap there, 19 KiB of
/// stack was too little, and the overflow wrote into Wi-Fi's state below.
pub const RECLAIMED_HEAP: usize = 64 * 1024;
pub const DRAM_HEAP: usize = 0;
// ANCHOR_END: heap

// ANCHOR: parts
/// The peripherals and pins the board's task takes: the panel's and the
/// touch's (Chapter 15's), PSRAM for the framebuffer, the speaker's and the
/// ring's.
pub struct Parts {
    pub display: Lcd4bParts,
    pub psram: PSRAM<'static>,
    pub speaker: SpeakerParts,
    pub rmt: RMT<'static>,
    pub rmt_channel: RingChannel,
    pub ring: GPIO15<'static>,
}

/// The ring's RMT channel, 0, with the RAM blocks of channels 1 to 6: 336 codes,
/// room for a whole frame, so the driver never refills the channel's RAM while it
/// plays. A refill comes from the ring's task, and the executor it shares with
/// LVGL and Wi-Fi is too busy to make one every 30 µs.
pub type RingChannel = (
    RMT_CH0<'static>,
    RMT_CH1<'static>,
    RMT_CH2<'static>,
    RMT_CH3<'static>,
    RMT_CH4<'static>,
    RMT_CH5<'static>,
    RMT_CH6<'static>,
);

/// I²S0 and its pins, as the board wires them to the ES8311; the panel's
/// DMA has channel 0, so the speaker's has channel 1.
pub struct SpeakerParts {
    pub i2s: I2S0<'static>,
    pub dma: DMA_CH1<'static>,
    pub mclk: GPIO5<'static>,
    pub bclk: GPIO16<'static>,
    pub ws: GPIO7<'static>,
    pub dout: GPIO6<'static>,
}

/// Moves the board's peripherals out of esp-hal's `Peripherals`.
#[macro_export]
macro_rules! board_parts {
    ($peripherals:ident) => {
        $crate::Parts {
            display: $crate::ch14_large_panels::lcd4b_parts!($peripherals),
            psram: $peripherals.PSRAM,
            speaker: $crate::SpeakerParts {
                i2s: $peripherals.I2S0,
                dma: $peripherals.DMA_CH1,
                mclk: $peripherals.GPIO5,
                bclk: $peripherals.GPIO16,
                ws: $peripherals.GPIO7,
                dout: $peripherals.GPIO6,
            },
            rmt: $peripherals.RMT,
            rmt_channel: (
                $peripherals.RMT_CH0,
                $peripherals.RMT_CH1,
                $peripherals.RMT_CH2,
                $peripherals.RMT_CH3,
                $peripherals.RMT_CH4,
                $peripherals.RMT_CH5,
                $peripherals.RMT_CH6,
            ),
            ring: $peripherals.GPIO15,
        }
    };
}
// ANCHOR_END: parts

/// LVGL, ready to run a view, and its pointer device, which LVGL forgets
/// when it is dropped.
pub struct Lvgl {
    pub ui: Ui,
    pub pointer: PointerIndev,
}

/// One sample a second, a minute of the lab's clock.
const SAMPLE_PERIOD: Duration = Duration::from_secs(1);
/// The speaker's stream, as in Chapter 13: 16-bit stereo at 16 kHz, the
/// chimes' peak a quarter of full scale, and the codec at 70 % volume.
const RATE_HZ: u32 = 16_000;
const VOLUME: i16 = 8192;
const CODEC_VOLUME: u8 = 70;
const AUDIO_FRAME_BYTES: usize = 4;
/// The RMT's clock, and the ring's frame: 24 pulses an LED, then the reset.
const RMT_MHZ: u32 = 80;
const CODES: usize = RING.count * 24 + 1;
const _: () = assert!(CODES < 7 * 48, "the frame fits the RingChannel's RAM");
type Bus = Mutex<CriticalSectionRawMutex, I2c<'static, Async>>;
type Device = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;

static BUS: StaticCell<Bus> = StaticCell::new();
static DESCRIPTORS: ConstStaticCell<[DmaDescriptor; BOUNCE_DESCRIPTORS]> =
    ConstStaticCell::new([DmaDescriptor::EMPTY; BOUNCE_DESCRIPTORS]);
static BLOCKS: ConstStaticCell<[Block; 2]> =
    ConstStaticCell::new([Block([0; BLOCK_BYTES]), Block([0; BLOCK_BYTES])]);

/// LVGL's two draw buffers in internal RAM: 40 rows each, or 20 in the
/// Bluetooth LE build, whose controller and host need the other half.
const ROWS: usize = if cfg!(feature = "ble") {
    COLOR_BUF_LINES / 2
} else {
    COLOR_BUF_LINES
};
const BUFFER_BYTES: usize = 480 * ROWS * 2;
static BUFFERS: ConstStaticCell<LvglBuffers<BUFFER_BYTES>> =
    ConstStaticCell::new(LvglBuffers::new());
static POINTER: PointerState = PointerState::new();
static DEVICES: StaticCell<InterruptExecutor<2>> = StaticCell::new();

// ANCHOR: start
/// Starts the board's task on an interrupt executor at priority 2, on the
/// core that calls this, then LVGL on the calling task, which from then on
/// is the only one that may call it. Call it once: its buffers are static.
pub fn start(
    parts: Parts,
    interrupt: FROM_CPU_INTR2<'static>,
    links: BoardLinks,
) -> Result<Lvgl, WidgetError> {
    let executor = DEVICES
        .init(InterruptExecutor::new(interrupt))
        .start(Priority::Priority2);
    set_flush_sync(SemaphoreFlushSync::leak_isr());
    executor.spawn(board(parts, links).expect("one board task"));
    let ui = Ui::init(SIZE.0, SIZE.1, Buffers::partial(BUFFERS.take()));
    let pointer = PointerIndev::new(&POINTER)?;
    Ok(Lvgl { ui, pointer })
}
// ANCHOR_END: start

// ANCHOR: board_task
/// The board: the panel and the bus first, then the touch on the bus; then
/// LVGL's strips, the touch, the sensors, the speaker and the ring, all at
/// once, forever. esp-hal's async drivers stay on the executor that made
/// them, so they are all made here.
#[embassy_executor::task]
async fn board(parts: Parts, links: BoardLinks) {
    let display = match rgb::lcd4b(parts.display) {
        Ok(display) => display,
        Err(error) => {
            println!("board: panel: {error}");
            return;
        }
    };
    let i2c = match rgb::panel_on(display.i2c).await {
        Ok((i2c, _)) => i2c,
        Err(error) => {
            println!("board: panel: {error}");
            return;
        }
    };
    let psram = Psram::new(parts.psram, PsramConfig::default());
    esp_alloc::psram_allocator!(&psram);
    let scanout = match Scanout::start(
        display.dpi,
        DESCRIPTORS.take(),
        BLOCKS.take(),
        framebuffer(),
    ) {
        Ok(scanout) => scanout,
        Err(error) => {
            println!("board: panel: {error}");
            return;
        }
    };
    let bus: &'static Bus = BUS.init(Mutex::new(i2c));

    let touch = match Gt911::new(I2cDevice::new(bus), Address::IntHigh).await {
        Ok(gt911) => {
            let size = Size::new(480, 480);
            let transform = Transform::new(gt911.resolution(), size);
            println!("board: touch GT911, firmware {}", gt911.firmware());
            Some(Sampler::new(gt911, Wake::poll(), transform))
        }
        Err(error) => {
            println!("board: touch: {error}");
            None
        }
    };
    join5(
        flush_frame_buffer(Panel(scanout)),
        feed_pointer(touch),
        sense(bus, &links),
        speak(parts.speaker, bus, links.cues),
        glow(parts.rmt, parts.rmt_channel, parts.ring, links.ring),
    )
    .await;
}
// ANCHOR_END: board_task

/// A framebuffer in PSRAM for the whole run, black.
fn framebuffer() -> &'static mut [u8] {
    let mut frame: Vec<u8, _> = Vec::with_capacity_in(FRAME_BYTES, ExternalMemory);
    frame.resize(FRAME_BYTES, 0);
    frame.leak()
}

/// The panel as oxivgl's flush task sees it: each strip is copied into the
/// framebuffer LCD_CAM scans out, low byte first.
struct Panel(Scanout);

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
        self.0
            .write_front(area, data, ByteOrder::Big)
            .map_err(|_| UiError::Display)
    }
}

/// Reports each touch's first finger to LVGL, and its lifting.
async fn feed_pointer(touch: Option<Sampler<Gt911<Device>>>) {
    let Some(mut touch) = touch else {
        return;
    };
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

// ANCHOR: sense
/// Starts the sensor board and the tilt sensor on the shared bus and samples
/// them once a second: each sample to the lab task, each thermal frame and
/// each tilt to the dashboard.
async fn sense(bus: &'static Bus, links: &BoardLinks) {
    if !links.sense {
        println!("sensors: off in safe mode");
        return;
    }
    let (mut sensors, found) = SensorBoard::start(|| I2cDevice::new(bus), Delay).await;
    for found in &found {
        println!("{found}");
    }
    links.present.signal(sensors.present());
    let mut tilt = match Mpu6500::new(I2cDevice::new(bus), TILT.address).await {
        Ok(mpu6500) => Some(Bench::new(mpu6500)),
        Err(error) => {
            println!("tilt: {} at {:#04x}: {error}", TILT.name, TILT.address);
            None
        }
    };
    if sensors.is_empty() && tilt.is_none() {
        println!("no sensors: is the sensor board plugged in?");
        return;
    }
    let mut ticker = Ticker::every(SAMPLE_PERIOD);
    loop {
        ticker.next().await;
        if let Some(bench) = &mut tilt {
            bench.check(links).await;
        }
        if sensors.is_empty() {
            continue;
        }
        let (sample, frame) = sensors.sample().await;
        if let Some(frame) = frame {
            links.thermal.signal(thermal(&frame));
        }
        // A full channel drops the newest: the lab task is behind.
        let _ = links.samples.try_send(sample);
    }
}
// ANCHOR_END: sense

// ANCHOR: bench
/// The tilt sensor, and whether the bench was level at the last reading.
struct Bench {
    mpu6500: Mpu6500<Device>,
    level: Option<bool>,
}

impl Bench {
    fn new(mpu6500: Mpu6500<Device>) -> Self {
        Self {
            mpu6500,
            level: None,
        }
    }

    /// Reads the tilt, sends it to the panel, and prints it when the bench
    /// goes from level to tilted or back.
    async fn check(&mut self, links: &BoardLinks) {
        let acceleration = match self.mpu6500.acceleration().await {
            Ok(acceleration) => acceleration,
            Err(error) => {
                println!("tilt: {error:?}");
                return;
            }
        };
        let Some(tilt) = Tilt::of(acceleration) else {
            return;
        };
        links.tilt.signal(tilt);
        if self.level.replace(tilt.is_level()) != Some(tilt.is_level()) {
            println!("bench: {tilt}");
        }
    }
}
// ANCHOR_END: bench

// ANCHOR: speak
/// The speaker: Chapter 13's stream on I²S0, with the master clock the codec
/// runs from; then the codec, once that clock runs; then a chime for each cue,
/// and silence between them, forever.
async fn speak(parts: SpeakerParts, bus: &'static Bus, cues: &'static CueChannel) {
    let config = TdmConfig::new_tdm_philips()
        .with_sample_rate(Rate::from_hz(RATE_HZ))
        .with_data_format(DataFormat::Data16Channel16)
        .with_channels(Channels::STEREO);
    let i2s = match I2s::new(parts.i2s, parts.dma, config) {
        Ok(i2s) => i2s.with_mclk(parts.mclk).into_async(),
        Err(error) => {
            println!("speaker: I2S0: {error:?}");
            return;
        }
    };
    let speaker = i2s
        .i2s_tx
        .with_bclk(parts.bclk)
        .with_ws(parts.ws)
        .with_dout(parts.dout)
        .build();
    let mut buffer = dma_tx_stream_buffer!(8000, 1000);
    let mut sound: Option<Sound> = None;
    buffer.push_with(|out| fill(out, &mut sound));
    let mut stream = match speaker.write(buffer) {
        Ok(stream) => stream,
        Err((error, ..)) => {
            println!("speaker: {error:?}");
            return;
        }
    };
    let mut codec = Es8311::new(I2cDevice::new(bus), CODEC.address);
    let started = match codec.start(&mut Delay).await {
        Ok(()) => codec.play_at(CODEC_VOLUME).await,
        Err(error) => Err(error),
    };
    match started {
        Ok(()) => println!("speaker: {} ready, {} kHz", CODEC.name, RATE_HZ / 1000),
        Err(error) => println!("speaker: {}: {error}", CODEC.name),
    }
    loop {
        if let Err(error) = stream.wait_for_available_async().await {
            println!("speaker: {error:?}");
            return;
        }
        if sound.is_none()
            && let Ok(cue) = cues.try_receive()
        {
            println!("speaker: {cue:?}");
            sound = Some(Sound::chime(cue.into(), RATE_HZ, VOLUME));
        }
        stream.push_with(|out| fill(out, &mut sound));
    }
}

/// Fills `out` with whole frames: the chime while it lasts, silence after,
/// so the codec never hears a gap. Returns the bytes written.
fn fill(out: &mut [u8], sound: &mut Option<Sound>) -> usize {
    let whole = out.len() - out.len() % AUDIO_FRAME_BYTES;
    let out = &mut out[..whole];
    let played = sound.as_mut().map_or(0, |sound| write_stereo16(sound, out));
    out[played..].fill(0);
    if played < whole {
        *sound = None;
    }
    whole
}
// ANCHOR_END: speak

// ANCHOR: glow
/// The status ring: every LED in the ring's color, sent again each time the
/// lab task signals one.
async fn glow(
    rmt: RMT<'static>,
    channel: RingChannel,
    pin: GPIO15<'static>,
    colors: &'static RingSignal,
) {
    let rmt = match Rmt::new(rmt, RmtConfig::default()) {
        Ok(rmt) => rmt.into_async(),
        Err(error) => {
            println!("ring: RMT: {error:?}");
            return;
        }
    };
    let config = TxConfig::default()
        .with_tick_rate(Rate::from_mhz(RMT_MHZ))
        .with_idle_level(Level::Low);
    let mut leds = match rmt.async_tx_channel(channel, config) {
        Ok(channel) => channel.with_pin(pin),
        Err(error) => {
            println!("ring: RMT: {error:?}");
            return;
        }
    };
    let Some(timing) = Timing::at_mhz(RMT_MHZ) else {
        println!("ring: the RMT's clock does not fit a WS2812's timing");
        return;
    };
    loop {
        let ring = colors.wait().await;
        if let Err(error) = show(&mut leds, &timing, ring).await {
            println!("ring: {error:?}");
        }
    }
}

/// Sends one color to every LED of the ring, then the reset.
async fn show(
    leds: &mut TxChannel<'_, Async>,
    timing: &Timing,
    ring: Ring,
) -> Result<(), TxError> {
    let [r, g, b] = ring.led();
    let chain = [Rgb { r, g, b }; RING.count];
    let mut codes = [PulseCode::end_marker(); CODES];
    for (code, pulse) in codes.iter_mut().zip(pulses(&chain, timing)) {
        *code = PulseCode::new(Level::High, pulse.high, Level::Low, pulse.low);
    }
    codes[CODES - 1] = PulseCode::new(Level::Low, timing.reset, Level::Low, 0);
    leds.transmit_async(&codes).await
}
// ANCHOR_END: glow
