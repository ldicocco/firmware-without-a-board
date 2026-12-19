// harness: emulate exit-on="t8: done" max-seconds=40
//! Trial T8, watchdogs and resets: the reset reason esp-hal reads after each
//! kind of reset, a counter in RTC fast memory across them, the RTC watchdog's
//! stages, a timer group's watchdog, and esp-backtrace's two hooks. A phase in
//! flash walks the program through one reset after another.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::{Duration as Wait, Instant, Timer};
use esp_backtrace as _;
use esp_hal::flash::{Config, Flash};
use esp_hal::rtc_cntl::{Rtc, RwdtStage, RwdtStageAction};
use esp_hal::time::Duration;
use esp_hal::timer::timg::{MwdtStage, TimerGroup};
use esp_println::println;
use t8_power::Phase;

esp_bootloader_esp_idf::esp_app_desc!();

/// Spins without yielding, as a hung task would, for at most `limit`, and
/// prints the time every 100 ms. Returns if nothing reset the chip.
fn spin(limit: u64) {
    let start = Instant::now();
    let mut next = 100;
    while start.elapsed().as_millis() < limit {
        if start.elapsed().as_millis() >= next {
            println!("t8: spinning, {} ms", start.elapsed().as_millis());
            next += 100;
        }
    }
    println!("t8: nothing reset the chip in {limit} ms");
}

/// A panic, which esp-backtrace's hooks turn into a note and a reset.
fn plant_panic(phase: &mut Phase) {
    println!("t8: a panic next");
    phase.set(6);
    let limit: Option<u32> = core::hint::black_box(None);
    let _ = limit.expect("a planted panic");
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    let (boots, panics) = t8_power::count_boot();
    let mut phase =
        Phase::new(Flash::new(peripherals.FLASH, Config::default()).unwrap());
    let now = phase.get();
    println!(
        "t8: phase {now:#x} on the {}, reset {:?}, RTC memory at {:#x}: boot {boots}, {panics} panics",
        esp_hal::chip!(),
        esp_hal::system::reset_reason(),
        t8_power::rtc_address(),
    );
    let mut rtc = Rtc::new(peripherals.RTC_TIMER);

    match now {
        // A fresh image: a software reset first.
        u32::MAX => {
            phase.set(1);
            println!("t8: software reset");
            esp_hal::system::software_reset();
        }
        // The RTC watchdog's default stage 0, fed five times, then not.
        1 => {
            rtc.rwdt
                .set_timeout(RwdtStage::Stage0, Duration::from_millis(500));
            rtc.rwdt.enable();
            for _ in 0..5 {
                Timer::after(Wait::from_millis(100)).await;
                rtc.rwdt.feed();
            }
            println!(
                "t8: rwdt fed 5 times at {} ms, now it is not",
                Instant::now().as_millis()
            );
            phase.set(2);
            spin(3000);
            rtc.rwdt.disable();
        }
        // Stage 0 interrupts, stage 1 resets the CPU.
        2 => {
            rtc.rwdt
                .set_timeout(RwdtStage::Stage0, Duration::from_millis(200));
            rtc.rwdt
                .set_timeout(RwdtStage::Stage1, Duration::from_millis(300));
            rtc.rwdt.enable();
            rtc.rwdt
                .set_stage_action(RwdtStage::Stage0, RwdtStageAction::Interrupt);
            rtc.rwdt
                .set_stage_action(RwdtStage::Stage1, RwdtStageAction::ResetCpu);
            println!("t8: rwdt interrupt at 200 ms, CPU reset 300 ms later");
            phase.set(3);
            let start = Instant::now();
            let mut seen = false;
            while start.elapsed().as_millis() < 2000 {
                if !seen && rtc.rwdt.is_interrupt_set() {
                    seen = true;
                    println!(
                        "t8: rwdt interrupt status at {} ms",
                        start.elapsed().as_millis()
                    );
                }
            }
            println!("t8: no reset in 2000 ms (interrupt status seen: {seen})");
            rtc.rwdt.disable();
        }
        // Stage 0 resets the core (not the RTC).
        3 => {
            rtc.rwdt
                .set_timeout(RwdtStage::Stage0, Duration::from_millis(250));
            rtc.rwdt.enable();
            rtc.rwdt
                .set_stage_action(RwdtStage::Stage0, RwdtStageAction::ResetCore);
            println!("t8: rwdt core reset at 250 ms");
            phase.set(4);
            spin(2000);
            rtc.rwdt.disable();
        }
        // TIMG1's watchdog, not fed.
        4 => {
            let mut timg1 = TimerGroup::new(peripherals.TIMG1);
            timg1
                .wdt
                .set_timeout(MwdtStage::Stage0, Duration::from_millis(300));
            timg1.wdt.enable();
            println!("t8: timg1 wdt at 300 ms");
            phase.set(5);
            spin(1500);
            timg1.wdt.disable();
            plant_panic(&mut phase);
        }
        // TIMG1's watchdog reset the chip.
        5 => plant_panic(&mut phase),
        // After the panic's reset.
        6 => {
            phase.set(7);
            println!(
                "t8: rtc time since power-up {} ms",
                rtc.time_since_power_up().as_millis()
            );
            println!("t8: done");
        }
        other => {
            println!(
                "t8: done (phase {other}; erase the trial partition to run again)"
            );
        }
    }
    if now != u32::MAX && now < 6 {
        println!("t8: moving on with a software reset");
        esp_hal::system::software_reset();
    }
}
