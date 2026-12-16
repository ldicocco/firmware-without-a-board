// harness: emulate chips=s3 exit-on="t8 sleep: done" max-seconds=20
//! Trial T8, sleep on the S3: light sleep with a timer wake, then deep sleep
//! with one, each behind the RTC watchdog in case the sleep never ends. The
//! phase in flash says which ran.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::{Instant, Timer};
use esp_backtrace as _;
use esp_hal::flash::{Config, Flash};
use esp_hal::rtc_cntl::sleep::{LowPower, RtcSleepConfig};
use esp_hal::rtc_cntl::{Rtc, RwdtStage};
use esp_hal::time::{Duration, Instant as HalInstant};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use t8_power::Phase;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    let (boots, _) = t8_power::count_boot();
    let mut phase =
        Phase::new(Flash::new(peripherals.FLASH, Config::default()).unwrap());
    let now = phase.get();
    println!(
        "t8 sleep: phase {now:#x}, reset {:?}, wakeup {:?}, boot {boots} in RTC memory",
        esp_hal::system::reset_reason(),
        esp_hal::system::wakeup_cause(),
    );
    let mut rtc = Rtc::new(peripherals.RTC_TIMER);
    let mut low_power = LowPower::new(peripherals.LPWR);
    // The safety net: if a sleep never ends, this resets the chip.
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, Duration::from_millis(2000));
    rtc.rwdt.enable();

    match now {
        u32::MAX => {
            phase.set(1);
            Timer::after_millis(10).await;
            let before = Instant::now();
            low_power
                .set_wakeup_deadline(HalInstant::now() + Duration::from_millis(100));
            println!(
                "t8 sleep: light sleep for 100 ms at {} ms",
                before.as_millis()
            );
            low_power.sleep_light(RtcSleepConfig::default());
            println!(
                "t8 sleep: light sleep returned after {} ms, wakeup {:?}",
                before.elapsed().as_millis(),
                esp_hal::system::wakeup_cause()
            );
            let tick = Instant::now();
            Timer::after_millis(50).await;
            println!(
                "t8 sleep: a 50 ms timer took {} ms",
                tick.elapsed().as_millis()
            );
            deep(&mut low_power, &mut phase);
        }
        1 => {
            println!(
                "t8 sleep: light sleep never returned; the watchdog reset the chip"
            );
            deep(&mut low_power, &mut phase);
        }
        _ => {
            let woke = esp_hal::system::reset_reason()
                == Some(esp_hal::rtc_cntl::SocResetReason::CoreDeepSleep);
            println!("t8 sleep: after deep sleep, woken by its timer: {woke}");
            println!("t8 sleep: done");
        }
    }
    rtc.rwdt.disable();
}

fn deep(low_power: &mut LowPower<'_>, phase: &mut Phase) -> ! {
    low_power.set_wakeup_deadline(HalInstant::now() + Duration::from_millis(200));
    println!(
        "t8 sleep: deep sleep for 200 ms at {} ms",
        Instant::now().as_millis()
    );
    phase.set(3);
    low_power.sleep_deep(RtcSleepConfig::deep())
}
