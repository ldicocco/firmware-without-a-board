// harness: emulate chips=s3 exit-on="t11: done" max-seconds=6 args="--board atech14 --script code/firmware/trials/t11-t12-atech14/scripts/knob.txt --pwm 14"
//! Trials T11 and T12 on the `atech14` board (ESP32-S3): esp-hal 1.2.3's RMT driving
//! the WS2812 ring on GPIO 8, PCNT decoding the encoder on GPIO 5 and 4, and LEDC
//! fading a PWM output on GPIO 14.

#![no_std]
#![no_main]

use ch12_leds_pwm_encoders_logic::ws2812::{Timing, pulses};
use ch12_leds_pwm_encoders_logic::{RING_LEDS, Rgb};
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{DriveMode, Input, InputConfig, Level, Pull};
use esp_hal::ledc::channel::{self, ChannelIFace};
use esp_hal::ledc::timer::{self, TimerIFace};
use esp_hal::ledc::{LSGlobalClkSource, Ledc, LowSpeed};
use esp_hal::pcnt::{Pcnt, channel as pcnt_channel};
use esp_hal::rmt::{PulseCode, Rmt, TxChannelConfig, TxChannelCreator};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t11: on the {}", esp_hal::chip!());

    // T11: RMT at 80 MHz, channel 0 on the ring's GPIO 8.
    let rmt = Rmt::new(peripherals.RMT, Rate::from_mhz(80))
        .expect("80 MHz")
        .into_async();
    let mut ring = rmt
        .channel0
        .configure_tx(
            &TxChannelConfig::default()
                .with_clk_divider(1)
                .with_idle_output(true)
                .with_idle_output_level(Level::Low),
        )
        .expect("channel 0")
        .with_pin(peripherals.GPIO8);
    let timing = Timing::at_mhz(80).expect("fits");
    let colors: [Rgb; RING_LEDS] = core::array::from_fn(|i| match i % 3 {
        0 => Rgb::new(255, 0, 0),
        1 => Rgb::new(0, 255, 0),
        _ => Rgb::new(0, 0, 255),
    });
    let mut codes = [PulseCode::end_marker(); RING_LEDS * 24 + 1];
    for (code, pulse) in codes.iter_mut().zip(pulses(&colors, &timing)) {
        *code = PulseCode::new(Level::High, pulse.high, Level::Low, pulse.low);
    }
    codes[RING_LEDS * 24] = PulseCode::new(Level::Low, timing.reset, Level::Low, 0);
    let start = Instant::now();
    match ring.transmit(&codes).await {
        Ok(()) => println!("t11: ring sent in {} us", start.elapsed().as_micros()),
        Err(error) => println!("t11: ring failed: {error:?}"),
    }

    // LEDC: 1 kHz, 10 bits, on GPIO 14; 25 %, then a fade to 75 % over 500 ms.
    let mut ledc = Ledc::new(peripherals.LEDC);
    ledc.set_global_slow_clock(LSGlobalClkSource::APBClk);
    let mut lstimer0 = ledc.timer::<LowSpeed>(timer::Number::Timer0);
    lstimer0
        .configure(timer::config::Config {
            duty: timer::config::Duty::Duty10Bit,
            clock_source: timer::LSClockSource::APBClk,
            frequency: Rate::from_khz(1),
        })
        .expect("1 kHz at 10 bits");
    let mut backlight = ledc.channel(channel::Number::Channel0, peripherals.GPIO14);
    backlight
        .configure(channel::config::Config {
            timer: &lstimer0,
            duty_pct: 25,
            drive_mode: DriveMode::PushPull,
        })
        .expect("channel 0");
    backlight.start_duty_fade(25, 75, 500).expect("fade");

    // T12: PCNT unit 0 decoding CLK (GPIO 5) and DT (GPIO 4) on every edge.
    let pcnt = Pcnt::new(peripherals.PCNT);
    let unit = pcnt.unit0;
    let config = InputConfig::default().with_pull(Pull::Up);
    let clk = Input::new(peripherals.GPIO5, config);
    let dt = Input::new(peripherals.GPIO4, config);
    let (clk, dt) = (clk.peripheral_input(), dt.peripheral_input());
    let ch0 = &unit.channel0;
    ch0.set_ctrl_signal(clk.clone());
    ch0.set_edge_signal(dt.clone());
    ch0.set_ctrl_mode(
        pcnt_channel::CtrlMode::Reverse,
        pcnt_channel::CtrlMode::Keep,
    );
    ch0.set_input_mode(
        pcnt_channel::EdgeMode::Increment,
        pcnt_channel::EdgeMode::Decrement,
    );
    let ch1 = &unit.channel1;
    ch1.set_ctrl_signal(dt);
    ch1.set_edge_signal(clk);
    ch1.set_ctrl_mode(
        pcnt_channel::CtrlMode::Reverse,
        pcnt_channel::CtrlMode::Keep,
    );
    ch1.set_input_mode(
        pcnt_channel::EdgeMode::Decrement,
        pcnt_channel::EdgeMode::Increment,
    );
    unit.clear();
    unit.resume();

    let mut button = Input::new(peripherals.GPIO17, config);
    let mut last = unit.value();
    let end = Instant::now() + Duration::from_millis(3_500);
    while Instant::now() < end {
        Timer::after(Duration::from_millis(20)).await;
        let now = unit.value();
        if now != last {
            println!("t12: count {now} at {} ms", Instant::now().as_millis());
            last = now;
        }
        if button.is_low() {
            println!("t12: button down at {} ms", Instant::now().as_millis());
            button.wait_for_high().await;
        }
    }
    println!("t11: fade running: {}", backlight.is_duty_fade_running());
    println!("t11: done");
}
