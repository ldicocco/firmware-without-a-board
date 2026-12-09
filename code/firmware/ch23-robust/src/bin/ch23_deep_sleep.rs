// harness: emulate chips=s3 exit-on="sleep: wake 3" max-seconds=200
//! A battery sensor node's cycle on the S3: wake, measure, report, and sleep
//! a minute in deep sleep, where the chip draws microamps. A counter in RTC
//! fast memory outlives the sleep. esp32sim wakes the emulated S3 from deep
//! sleep on its RTC timer since revision `dbd421ae`; a run stops at the third
//! wake, two minutes of emulated time after the power came on.

#![no_std]
#![no_main]

// ANCHOR: link_hooks
// The crate's panic hooks, which esp-backtrace calls by name: nothing else of
// the library is used here, and without this line it is not linked.
use ch23_robust as _;
// ANCHOR_END: link_hooks
use ch23_robust_logic::power::{Budget, Phase, S3_DEEP_SLEEP_UA};
use esp_backtrace as _;
use esp_hal::rtc_cntl::sleep::{LowPower, RtcSleepConfig};
use esp_hal::rtc_cntl::{SocResetReason, WakeupSource};
use esp_hal::time::{Duration, Instant};
use esp_println::println;
use portable_atomic::{AtomicU32, Ordering};

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the node sleeps between readings.
const SLEEP: Duration = Duration::from_secs(60);

/// What the node draws while awake with the radio on: an assumption, until a
/// meter on the board says otherwise.
const AWAKE_UA: u32 = 100_000;

// ANCHOR: wakes
/// Readings since the power came on, in RTC fast memory. It outlives a deep
/// sleep only if that memory stays powered through it: the first thing to check
/// on a board is that the count grows.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static WAKES: AtomicU32 = AtomicU32::new(0);
// ANCHOR_END: wakes

// ANCHOR: cycle
#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let woke = esp_hal::system::reset_reason() == Some(SocResetReason::CoreDeepSleep);
    if !woke {
        WAKES.store(0, Ordering::Relaxed);
    }
    let wake = WAKES.fetch_add(1, Ordering::Relaxed) + 1;
    let by = match (woke, esp_hal::system::wakeup_cause()) {
        (false, _) => "power-on",
        (true, cause) if cause.contains(WakeupSource::Timer) => "timer",
        (true, _) => "another source",
    };
    println!("sleep: wake {wake} ({by})");

    // The work of the cycle: a reading and a report would go here.
    let awake_ms = Instant::now().duration_since_epoch().as_millis();
    let cycle = [
        Phase {
            name: "awake",
            ms: u32::try_from(awake_ms).unwrap_or(u32::MAX),
            current_ua: AWAKE_UA,
        },
        Phase {
            name: "asleep",
            ms: u32::try_from(SLEEP.as_millis()).unwrap_or(u32::MAX),
            current_ua: S3_DEEP_SLEEP_UA,
        },
    ];
    if let Some(budget) = Budget::of(&cycle) {
        println!(
            "sleep: {budget}: {} h on a 2000 mAh cell",
            budget.hours_on(2000)
        );
    }

    let mut low_power = LowPower::new(peripherals.LPWR);
    low_power.set_wakeup_deadline(Instant::now() + SLEEP);
    low_power.sleep_deep(RtcSleepConfig::deep())
}
// ANCHOR_END: cycle
