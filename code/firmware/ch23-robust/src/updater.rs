//! The updater: one program in three builds (`ch23_ota` 1.0.0, `ch23_ota_v2`
//! 2.0.0, `ch23_ota_broken` 2.0.1), which differ in their version and their
//! self-test. Each boot it settles the OTA slots first: a new image goes on
//! trial and confirms itself once its self-test passes and the network comes
//! up; an image that was on trial and did not confirm is rolled back. Then it
//! asks the update server for an image and installs it if it is wanted.

use core::fmt;

use ch23_robust_logic::AtBoot;
use embassy_executor::Spawner;
use embassy_net::StackResources;
use embassy_time::{Duration, Timer, with_timeout};
use esp_bootloader_esp_idf::ota::OtaImageState;
use esp_bootloader_esp_idf::partitions::FlashStorage;
use esp_hal::clock::CpuClock;
use esp_hal::flash::{Config, Flash};
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::{Interface, WifiController};
use static_cell::StaticCell;

use ch18_wifi::link::{self, LINK, Network};

use crate::ota::{self, Slots};

/// How long a new image has to reach the network before it counts as broken.
const ONLINE_WITHIN: Duration = Duration::from_secs(20);

// ANCHOR: self_test
/// A self-test that found a fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelfTestFailed(pub &'static str);

impl fmt::Display for SelfTestFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl core::error::Error for SelfTestFailed {}

/// What a build checks before it confirms itself, besides the network.
pub type SelfTest = fn() -> Result<(), SelfTestFailed>;
// ANCHOR_END: self_test

/// Prints an error and stops the program, which then idles.
macro_rules! or_stop {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => {
                println!("ota: {error}");
                return;
            }
        }
    };
}

/// Marks the running image invalid and restarts: the bootloader skips it.
fn roll_back(flash: &mut FlashStorage<'static>) -> ! {
    if let Err(error) = ota::mark(flash, OtaImageState::Invalid) {
        println!("ota: {error}");
    }
    esp_hal::system::software_reset()
}

// ANCHOR: run
/// The program, after `main` has named its self-test.
pub async fn run(spawner: Spawner, self_test: SelfTest) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    let mut flash = or_stop!(Flash::new(peripherals.FLASH, Config::default()));
    let slots = or_stop!(Slots::read(&mut flash));
    println!(
        "ota: {} {} in {:?}: {}",
        slots.info.project, slots.info.version, slots.running, slots.at_boot
    );
    match slots.at_boot {
        AtBoot::RollBack => roll_back(&mut flash),
        AtBoot::Trial => {
            or_stop!(ota::mark(&mut flash, OtaImageState::PendingVerify));
            if let Err(failed) = self_test() {
                println!("ota: self-test failed: {failed}; rolling back");
                roll_back(&mut flash);
            }
        }
        AtBoot::RolledBack => {
            if let Some(failed) = &slots.rolled_back {
                println!(
                    "ota: {} failed its trial; it will not be taken again",
                    failed.version
                );
            }
        }
        AtBoot::Settled => {}
    }
    // ANCHOR_END: run

    // ANCHOR: network
    let controller = WifiController::new(peripherals.WIFI, Default::default())
        .expect("the radio starts");
    static RESOURCES: StaticCell<StackResources<3>> = StaticCell::new();
    let rng = Rng::new();
    let seed = u64::from(rng.random()) << 32 | u64::from(rng.random());
    let (stack, runner) = embassy_net::new(
        Interface::station(),
        embassy_net::Config::dhcpv4(Default::default()),
        RESOURCES.init(StackResources::new()),
        seed,
    );
    spawner.spawn(link::net_task(runner).expect("one network task"));
    let network = Network::from_settings();
    spawner
        .spawn(link::connection(controller, stack, network).expect("one connection"));
    let mut link = LINK.receiver().expect("a free receiver");
    let online =
        with_timeout(ONLINE_WITHIN, link.get_and(|state| state.is_online())).await;
    // ANCHOR_END: network

    // ANCHOR: confirm
    match (slots.at_boot, online) {
        (AtBoot::Trial, Ok(_)) => {
            or_stop!(ota::mark(&mut flash, OtaImageState::Valid));
            println!(
                "ota: self-test passed and online: {} confirmed",
                slots.info.version
            );
        }
        (AtBoot::Trial, Err(_)) => {
            println!(
                "ota: not online within {} s; rolling back",
                ONLINE_WITHIN.as_secs()
            );
            roll_back(&mut flash);
        }
        (_, Err(_)) => {
            println!("ota: not online; no update this time");
            return;
        }
        (_, Ok(_)) => {}
    }
    // ANCHOR_END: confirm

    // ANCHOR: update
    let running = or_stop!(slots.running());
    match ota::install(stack, &mut flash, &running).await {
        Ok(installed) => {
            println!(
                "ota: {} written to {:?}, {} bytes in {} ms, read back and \
                 selected; restarting",
                installed.version, installed.slot, installed.len, installed.millis
            );
            Timer::after(Duration::from_millis(100)).await;
            esp_hal::system::software_reset();
        }
        Err(error) => println!("ota: no update: {error}"),
    }
    println!("ota: done");
    // ANCHOR_END: update
}
