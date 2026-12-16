// harness: emulate chips=s31 exit-on="t10: done" max-seconds=2 args="--board mosaico"
//! Trial T10, the S31's ADC: esp-hal 1.2.3 has a one-shot driver for it, esp32sim at
//! `09d66784` has no model: its registers keep what is written, and a conversion never
//! completes. A blocking read would spin forever, so the trial reads through the async
//! driver, with a timeout.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::{Duration, with_timeout};
use esp_backtrace as _;
use esp_hal::analog::adc::{Adc, AdcConfig, Attenuation};
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("t10: on the {}", esp_hal::chip!());

    let mut config = AdcConfig::new();
    let mut pin = config.enable_pin(peripherals.GPIO47, Attenuation::_11dB);
    let mut adc = Adc::new(peripherals.ADC1, config)
        .expect("ADC1")
        .into_async();
    let read =
        with_timeout(Duration::from_millis(500), adc.read_oneshot(&mut pin)).await;
    match read {
        Ok(Ok(value)) => println!("t10: adc1 gpio47 {value}"),
        Ok(Err(error)) => println!("t10: read failed: {error:?}"),
        Err(_) => println!("t10: no conversion after 500 ms"),
    }
    println!("t10: done");
}
