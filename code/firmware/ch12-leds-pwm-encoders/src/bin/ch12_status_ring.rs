// harness: emulate chips=s3 exit-on="ch12_status_ring: done" max-seconds=10 args="--board atech14 --script code/firmware/ch12-leds-pwm-encoders/scripts/status_ring.txt --pwm 14"
//! Chapter 12: the Lab Monitor's status ring on the `atech14` board (ESP32-S3). The
//! knob, decoded by PCNT, steps through four pages, and the ring of twelve WS2812
//! LEDs, driven by RMT, lights the page's quarter in the status color: green, amber
//! near the alarm, red while it is raised. The first button dims the ring and fades
//! an LEDC output, the stand-in for a display's backlight, in hardware. Chapter 6's
//! simulated heater provides the status.
//!
//! From the repository's root:
//! `tools/fw.py s3 run -p ch12-leds-pwm-encoders --bin ch12_status_ring -- --board
//! atech14 --script code/firmware/ch12-leds-pwm-encoders/scripts/status_ring.txt
//! --pwm 14 --max-seconds 10`

#![no_std]
#![no_main]

use ch06_sensor_pipeline_logic::{
    HEATER_PROFILE, MovingAverage, Reading, SimulatedSensor, Temperature, Threshold,
};
use ch12_leds_pwm_encoders_logic::ws2812::{Timing, pulses};
use ch12_leds_pwm_encoders_logic::{
    Detents, Lightness, Page, RING_LEDS, Rgb, Status, in_chain_order, ring,
};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{self, Channel};
use embassy_time::{Duration, Instant, Ticker, Timer, with_deadline};
use esp_backtrace as _;
use esp_hal::Async;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{DriveMode, Input, InputConfig, Level, Pull};
use esp_hal::ledc::channel::{self as ledc_channel, ChannelIFace};
use esp_hal::ledc::timer::{self as ledc_timer, TimerIFace};
use esp_hal::ledc::{LSGlobalClkSource, Ledc, LowSpeed};
use esp_hal::pcnt::channel::{CtrlMode, EdgeMode};
use esp_hal::pcnt::unit::Unit;
use esp_hal::rmt::{PulseCode, Rmt, RmtConfig, TxChannel, TxConfig, TxError};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the ring follows the knob, the button and the heater.
const RUN_TIME: Duration = Duration::from_millis(7_500);

/// Chapter 6's alarm, sensor and sampling period.
const RAISE_ABOVE: Temperature = Temperature::from_centi(2800);
const CLEAR_BELOW: Temperature = Temperature::from_centi(2700);
const SENSOR_NOISE: i32 = 30;
const SENSOR_SEED: u32 = 6;
const PERIOD_MS: u32 = 100;

/// The knob gives four counts per click when PCNT counts every edge of both lines.
const COUNTS_PER_DETENT: i16 = 4;

/// The two lightness levels the button switches between, and the fade between them.
const BRIGHT: Lightness = Lightness::FULL;
const DIM: Lightness = match Lightness::new(30) {
    Some(lightness) => lightness,
    None => Lightness::FULL,
};
const FADE_MS: u16 = 400;
const DEBOUNCE: Duration = Duration::from_millis(30);

/// The RMT channel's tick rate: 80 MHz, so a tick is 12.5 ns.
const RMT_MHZ: u32 = 80;
/// One pulse code per bit, and one for the reset that ends the frame.
const CODES: usize = RING_LEDS * 24 + 1;
/// The RAM blocks of channels 0 to 6, 48 codes each: room for the whole frame, so
/// the driver never has to refill the channel's RAM while it plays.
const RMT_BLOCKS: usize = 7;
const _: () = assert!(CODES < RMT_BLOCKS * 48);

// ANCHOR: changes
/// What changed, from the task that saw it to the task that owns the ring.
#[derive(Clone, Copy, Debug)]
enum Change {
    Page(Page),
    Status(Status),
    Lightness(Lightness),
}

type Shared = CriticalSectionRawMutex;
static CHANGES: Channel<Shared, Change, 8> = Channel::new();
type ChangeSender = channel::Sender<'static, Shared, Change, 8>;
// ANCHOR_END: changes

// ANCHOR: knob
/// Reads the pulse counter a hundred times a second and turns its counts into
/// pages. PCNT counts every edge in hardware, so a late read misses nothing: the
/// counts wait in the counter.
#[embassy_executor::task]
async fn knob(unit: Unit<'static>, _pins: [Input<'static>; 2], changes: ChangeSender) {
    let Some(mut detents) = Detents::new(COUNTS_PER_DETENT, unit.value()) else {
        return;
    };
    let mut turned = 0;
    let mut ticker = Ticker::every(Duration::from_millis(10));
    loop {
        ticker.next().await;
        let moved = detents.update(unit.value());
        if moved != 0 {
            turned += moved;
            let page = Page::after(turned);
            println!("knob: {moved:+} to {page}");
            changes.send(Change::Page(page)).await;
        }
    }
}
// ANCHOR_END: knob

// ANCHOR: button
/// Switches between bright and dim at each press: the ring through a change, the
/// backlight through an LEDC fade that runs in hardware.
#[embassy_executor::task]
async fn button(
    mut button: Input<'static>,
    backlight: ledc_channel::Channel<'static, LowSpeed>,
    changes: ChangeSender,
) {
    let mut lightness = BRIGHT;
    loop {
        button.wait_for_falling_edge().await;
        let from = lightness;
        lightness = if lightness == BRIGHT { DIM } else { BRIGHT };
        let fade = backlight.start_duty_fade(
            from.duty_percent(),
            lightness.duty_percent(),
            FADE_MS,
        );
        if let Err(error) = fade {
            println!("button: no fade: {error:?}");
        }
        println!(
            "button: lightness {} %, backlight duty {} %",
            lightness.percent(),
            lightness.duty_percent()
        );
        changes.send(Change::Lightness(lightness)).await;
        // Ignore the contact's bounce, then wait for the release.
        Timer::after(DEBOUNCE).await;
        button.wait_for_high().await;
    }
}
// ANCHOR_END: button

/// Chapter 6's heater through the filter and the threshold, ten times a second; sends
/// the status whenever it changes.
#[embassy_executor::task]
async fn sampler(
    mut sensor: SimulatedSensor,
    mut threshold: Threshold,
    changes: ChangeSender,
) {
    let mut average = MovingAverage::<4>::new();
    let mut shown = Status::Normal;
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
    let mut at_ms = 0;
    loop {
        ticker.next().await;
        at_ms += PERIOD_MS;
        let value = average.push(sensor.read(at_ms));
        threshold.update(value);
        let status = Status::of(value, &threshold);
        if status != shown {
            shown = status;
            println!("status: {status} at {}", Reading { at_ms, value });
            changes.send(Change::Status(status)).await;
        }
    }
}

// ANCHOR: show
/// Sends twelve colors, given clockwise from 12 o'clock, to the ring: 24 pulses per
/// LED in the chain's order, then the reset. The task sleeps until the RMT's
/// end-of-transmission interrupt.
async fn show(
    ring: &mut TxChannel<'_, Async>,
    timing: &Timing,
    clockwise: &[Rgb; RING_LEDS],
) -> Result<(), TxError> {
    let chain = in_chain_order(clockwise);
    let mut codes = [PulseCode::end_marker(); CODES];
    for (code, pulse) in codes.iter_mut().zip(pulses(&chain, timing)) {
        *code = PulseCode::new(Level::High, pulse.high, Level::Low, pulse.low);
    }
    // Low for the reset time. The driver ends the frame with its end marker.
    codes[CODES - 1] = PulseCode::new(Level::Low, timing.reset, Level::Low, 0);
    ring.transmit_async(&codes).await
}
// ANCHOR_END: show

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("ch12_status_ring: on the {}", esp_hal::chip!());

    // ANCHOR: rmt
    let rmt = Rmt::new(peripherals.RMT, RmtConfig::default())
        .expect("the RMT's own clock")
        .into_async();
    let channel = (
        peripherals.RMT_CH0,
        peripherals.RMT_CH1,
        peripherals.RMT_CH2,
        peripherals.RMT_CH3,
        peripherals.RMT_CH4,
        peripherals.RMT_CH5,
        peripherals.RMT_CH6,
    );
    let mut ring_leds = rmt
        .async_tx_channel(
            channel,
            TxConfig::default()
                .with_tick_rate(Rate::from_mhz(RMT_MHZ))
                .with_idle_level(Level::Low),
        )
        .expect("80 MHz ticks on channel 0")
        .with_pin(peripherals.GPIO8);
    let timing = Timing::at_mhz(RMT_MHZ).expect("80 MHz ticks fit the RMT");
    // ANCHOR_END: rmt

    // ANCHOR: ledc
    let mut ledc = Ledc::new(peripherals.LEDC);
    ledc.set_global_slow_clock(LSGlobalClkSource::APBClk);
    static TIMER: StaticCell<ledc_timer::Timer<'static, LowSpeed>> = StaticCell::new();
    let timer = TIMER.init(ledc.timer::<LowSpeed>(ledc_timer::Number::Timer0));
    timer
        .configure(ledc_timer::config::Config {
            duty: ledc_timer::config::Duty::Duty10Bit,
            clock_source: ledc_timer::LSClockSource::APBClk,
            frequency: Rate::from_khz(1),
        })
        .expect("1 kHz fits 10 bits of the 80 MHz APB clock");
    let mut backlight =
        ledc.channel(ledc_channel::Number::Channel0, peripherals.GPIO14);
    backlight
        .configure(ledc_channel::config::Config {
            timer,
            duty_pct: BRIGHT.duty_percent(),
            drive_mode: DriveMode::PushPull,
        })
        .expect("channel 0 on timer 0");
    // ANCHOR_END: ledc

    // ANCHOR: pcnt
    let unit = Unit::new(peripherals.PCNT0_UNIT0);
    let pull_up = InputConfig::default().with_pull(Pull::Up);
    let clk = Input::new(peripherals.GPIO5, pull_up);
    let dt = Input::new(peripherals.GPIO4, pull_up);
    // Channel 0 counts DT's edges, in a direction set by CLK's level; channel 1
    // the other way round. Together they count all four edges of a quadrature cycle.
    let channel0 = &unit.channel0;
    channel0.set_edge_signal(dt.peripheral_input());
    channel0.set_ctrl_signal(clk.peripheral_input());
    channel0.set_ctrl_mode(CtrlMode::Reverse, CtrlMode::Keep);
    channel0.set_input_mode(EdgeMode::Decrement, EdgeMode::Increment);
    let channel1 = &unit.channel1;
    channel1.set_edge_signal(clk.peripheral_input());
    channel1.set_ctrl_signal(dt.peripheral_input());
    channel1.set_ctrl_mode(CtrlMode::Reverse, CtrlMode::Keep);
    channel1.set_input_mode(EdgeMode::Increment, EdgeMode::Decrement);
    unit.clear();
    unit.resume();
    // ANCHOR_END: pcnt

    let threshold = Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
    let sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
    let button_1 = Input::new(peripherals.GPIO17, pull_up);
    spawner.spawn(knob(unit, [clk, dt], CHANGES.sender()).expect("one knob"));
    spawner.spawn(button(button_1, backlight, CHANGES.sender()).expect("one button"));
    spawner.spawn(sampler(sensor, threshold, CHANGES.sender()).expect("one sampler"));

    // ANCHOR: ring
    let (mut page, mut status, mut lightness) =
        (Page::Readings, Status::Normal, BRIGHT);
    let mut frames = 0_u32;
    let deadline = Instant::now() + RUN_TIME;
    loop {
        match show(&mut ring_leds, &timing, &ring(page, status, lightness)).await {
            Ok(()) => frames += 1,
            Err(error) => println!("ring: not sent: {error:?}"),
        }
        let Ok(change) = with_deadline(deadline, CHANGES.receive()).await else {
            break;
        };
        match change {
            Change::Page(new) => page = new,
            Change::Status(new) => status = new,
            Change::Lightness(new) => lightness = new,
        }
    }
    // ANCHOR_END: ring
    println!("ring: {frames} frames, page {page}, status {status}");
    println!("ch12_status_ring: done");
}
