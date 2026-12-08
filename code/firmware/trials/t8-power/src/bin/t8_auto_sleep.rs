// harness: emulate chips=s3 exit-on="t8 auto: done" max-seconds=10
//! Trial T8, esp-rtos's automatic light sleep on the S3: the idle hook that
//! sleeps whenever no task is ready, behind the RTC watchdog.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::{Instant, Timer};
use esp_backtrace as _;
use esp_hal::rtc_cntl::{Rtc, RwdtStage};
use esp_hal::time::Duration;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use t8_power as _;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    let sleep = esp_rtos::sleep::configure(peripherals.LPWR);
    esp_rtos::start_with_idle_hook(
        timg0.timer0,
        peripherals.FROM_CPU_INTR0,
        sleep.light_sleep_hook,
    );
    println!("t8 auto: reset {:?}", esp_hal::system::reset_reason());
    if esp_hal::system::reset_reason()
        != Some(esp_hal::rtc_cntl::SocResetReason::ChipPowerOn)
    {
        println!("t8 auto: done");
        return;
    }
    let mut rtc = Rtc::new(peripherals.RTC_TIMER);
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, Duration::from_millis(2000));
    rtc.rwdt.enable();
    for n in 0..5 {
        let start = Instant::now();
        Timer::after_millis(100).await;
        println!("t8 auto: tick {n} after {} ms", start.elapsed().as_millis());
        rtc.rwdt.feed();
    }
    rtc.rwdt.disable();
    println!("t8 auto: done");
}
