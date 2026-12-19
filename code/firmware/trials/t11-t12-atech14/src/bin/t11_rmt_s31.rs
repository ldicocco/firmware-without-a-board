// harness: emulate chips=s31 exit-on="t11: done" max-seconds=3 args="--board mosaico"
//! Trial T11 on the ESP32-S31: esp-hal has an RMT driver for the S31; does
//! esp32sim's S31 model the peripheral? A WS2812 frame on GPIO 20, with a timeout.

#![no_std]
#![no_main]

use ch12_leds_pwm_encoders_logic::ws2812::{Timing, pulses};
use ch12_leds_pwm_encoders_logic::{RING_LEDS, Rgb};
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, with_timeout};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::Level;
use esp_hal::rmt::{PulseCode, Rmt, RmtConfig, TxConfig};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("t11: on the {}", esp_hal::chip!());

    let rmt = match Rmt::new(peripherals.RMT, RmtConfig::default()) {
        Ok(rmt) => rmt.into_async(),
        Err(error) => {
            println!("t11: no RMT: {error:?}");
            println!("t11: done");
            return;
        }
    };
    let mut channel = rmt
        .async_tx_channel(
            peripherals.RMT_CH0,
            TxConfig::default().with_tick_rate(Rate::from_mhz(80)),
        )
        .expect("channel 0 at 80 MHz")
        .with_pin(peripherals.GPIO20);
    let timing = Timing::at_mhz(80).expect("fits");
    let colors = [Rgb::RED; RING_LEDS];
    let mut codes = [PulseCode::end_marker(); RING_LEDS * 24 + 1];
    for (code, pulse) in codes.iter_mut().zip(pulses(&colors, &timing)) {
        *code = PulseCode::new(Level::High, pulse.high, Level::Low, pulse.low);
    }
    let start = Instant::now();
    match with_timeout(Duration::from_millis(500), channel.transmit_async(&codes)).await
    {
        Ok(Ok(())) => println!("t11: sent in {} us", start.elapsed().as_micros()),
        Ok(Err(error)) => println!("t11: failed: {error:?}"),
        Err(_) => println!("t11: no end after 500 ms"),
    }
    println!("t11: done");
}
