// harness: emulate exit-on="scan_join: done" max-seconds=20 args="--wifi ssid=lab,psk=lab-pass-2026 --wifi ssid=guest --wifi-nearby ssid=Workshop,chan=11,rssi=-67 --wifi-nearby ssid=Office-2F,chan=1,rssi=-81,secure=1 --net none"
//! Scans for networks, joins the one in the settings and waits for DHCP: the
//! radio and the stack, one step at a time.

#![no_std]
#![no_main]

extern crate alloc;

use embassy_executor::Spawner;
use embassy_net::StackResources;
use embassy_time::{Duration, with_timeout};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::scan::ScanConfig;
use esp_radio::wifi::{AuthenticationMethod, Interface, WifiController};
use static_cell::StaticCell;

use ch18_wifi::link::{self, Network, millis};

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // esp-radio allocates its buffers and the closed libraries' memory on the
    // heap: 64 KiB in RAM the bootloader used, 32 KiB more in ordinary RAM.
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);

    // The radio's driver runs tasks of its own: start the scheduler first.
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    let mut controller = match WifiController::new(peripherals.WIFI, Default::default())
    {
        Ok(controller) => controller,
        Err(error) => {
            println!("scan_join: the radio did not start: {error:?}");
            return;
        }
    };
    println!(
        "scan_join: radio on after {} ms, heap {} bytes",
        millis(),
        esp_alloc::HEAP.used()
    );
    // ANCHOR_END: main

    // ANCHOR: scan
    let mut heard = controller
        .scan_async(&ScanConfig::default())
        .await
        .unwrap_or_default();
    heard.sort_unstable_by_key(|ap| core::cmp::Reverse(ap.signal_strength));
    println!(
        "scan_join: scan done after {} ms, {} heard",
        millis(),
        heard.len()
    );
    for ap in &heard {
        let security = match ap.auth_method {
            None | Some(AuthenticationMethod::None) => "open",
            Some(AuthenticationMethod::Wpa2Personal) => "WPA2",
            Some(_) => "other",
        };
        println!(
            "  {:<12} channel {:>2}  {:>4} dBm  {security}",
            ap.ssid.as_str(),
            ap.channel,
            ap.signal_strength
        );
    }
    // ANCHOR_END: scan

    // ANCHOR: join
    let network = Network::from_settings();
    match link::join(&mut controller, &network).await {
        Ok(info) => println!(
            "scan_join: joined {} on channel {} after {} ms",
            info.ssid.as_str(),
            info.channel,
            millis()
        ),
        Err(error) => {
            println!("scan_join: {}: {error} after {} ms", network.ssid, millis());
            println!("scan_join: done");
            return;
        }
    }
    // ANCHOR_END: join

    // ANCHOR: stack
    // Sockets plus DHCP's and DNS's: three is room enough here.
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

    if with_timeout(Duration::from_secs(10), stack.wait_config_up())
        .await
        .is_err()
    {
        println!("scan_join: no address from DHCP");
        return;
    }
    if let Some(config) = stack.config_v4() {
        println!(
            "scan_join: address {} after {} ms",
            config.address,
            millis()
        );
        println!("scan_join: gateway {:?}", config.gateway);
        println!("scan_join: DNS servers {:?}", config.dns_servers.as_slice());
    }
    // ANCHOR_END: stack
    println!(
        "scan_join: heap {} bytes, peak {}",
        esp_alloc::HEAP.used(),
        esp_alloc::HEAP.stats().max_usage
    );
    println!("scan_join: done");
}
