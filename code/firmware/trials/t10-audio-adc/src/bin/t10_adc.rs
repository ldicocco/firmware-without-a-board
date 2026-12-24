// harness: emulate chips=s3 exit-on="t10: done" max-seconds=6 args="--board atech14 --script code/firmware/trials/t10-audio-adc/scripts/adc.txt --adc 3 --adc 7 --adc 11"
//! Trial T10, ADC part (ESP32-S3): esp-hal's one-shot ADC against esp32sim's
//! ADC1 and ADC2 models. Raw counts on GPIO 3 (ADC1) and GPIO 11 (ADC2), curve-fitted
//! millivolts on GPIO 7 (ADC1), at 11 dB, while a script sets the pads' voltages and
//! then plays a ramp into GPIO 3. Blocking reads first, then the async driver, whose
//! wakeup needs the ADC's done interrupt.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_backtrace as _;
use esp_hal::analog::adc::{Adc, AdcCalCurve, AdcConfig, Attenuation};
use esp_hal::clock::CpuClock;
use esp_hal::peripherals::ADC1;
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

    let mut config1 = AdcConfig::new();
    let mut raw1 = config1.enable_pin(peripherals.GPIO3, Attenuation::_11dB);
    let mut mv1 = config1
        .enable_pin_with_cal::<_, AdcCalCurve<ADC1<'static>>>(
            peripherals.GPIO7,
            Attenuation::_11dB,
        )
        .expect("calibration");
    let mut adc1 = Adc::new(peripherals.ADC1, config1).expect("ADC1");

    let mut config2 = AdcConfig::new();
    let mut raw2 = config2.enable_pin(peripherals.GPIO11, Attenuation::_11dB);
    let mut adc2 = Adc::new(peripherals.ADC2, config2).expect("ADC2");

    for at in [500, 1500] {
        Timer::at(Instant::from_millis(at)).await;
        let a = adc1.read_blocking(&mut raw1).expect("a configured pad");
        let b = adc1.read_blocking(&mut mv1).expect("a configured pad");
        let c = adc2.read_blocking(&mut raw2).expect("a configured pad");
        println!(
            "t10: {at} ms blocking: adc1 gpio3 {a}, adc1 gpio7 {b} mV, adc2 gpio11 {c}"
        );
    }

    // The ramp: 0 to 3 V in 0.1 V steps, 10 ms apart, from 2 s.
    Timer::at(Instant::from_millis(2005)).await;
    let mut ramp = [0_u16; 8];
    for value in &mut ramp {
        *value = adc1.read_blocking(&mut raw1).expect("a configured pad");
        Timer::after(Duration::from_millis(40)).await;
    }
    println!("t10: ramp every 40 ms: {ramp:?}");

    let mut adc1 = adc1.into_async();
    let read =
        with_timeout(Duration::from_millis(100), adc1.read_oneshot(&mut raw1)).await;
    match read {
        Ok(Ok(value)) => println!("t10: async adc1 gpio3 {value}"),
        Ok(Err(error)) => println!("t10: async read failed: {error:?}"),
        Err(_) => println!("t10: async read: no result after 100 ms"),
    }
    println!("t10: done");
}
