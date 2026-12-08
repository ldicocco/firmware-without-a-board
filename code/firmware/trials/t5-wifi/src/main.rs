// harness: emulate exit-on="t5: done" max-seconds=30 args="--wifi ssid=lab,psk=lab-pass-2026 --wifi ssid=guest --wifi-nearby ssid=Neighbour,chan=11,rssi=-78 --net none,epoch=1796083200"
//! Trial T5: esp-radio's Wi-Fi with embassy-net, on both chips. Starts the
//! radio, scans, joins `lab`, takes a DHCP lease, resolves a name, asks SNTP
//! for the time and opens a TCP connection, printing what each step gives and
//! how much heap the radio holds.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

extern crate alloc;

use embassy_executor::Spawner;
use embassy_net::dns::DnsQueryType;
use embassy_net::tcp::TcpSocket;
use embassy_net::udp::{PacketMetadata, UdpSocket};
use embassy_net::{IpEndpoint, Ipv4Address, Runner, StackResources};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embedded_io_async::Write;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::scan::ScanConfig;
use esp_radio::wifi::sta::StationConfig;
use esp_radio::wifi::{
    AuthenticationMethodConfig, Config, ConnectionError, Interface, WifiController,
};
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

const SSID: &str = "lab";
const PASSPHRASE: &str = "lab-pass-2026";

#[embassy_executor::task]
async fn net(mut runner: Runner<'static, Interface>) -> ! {
    runner.run().await
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 64 * 1024);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t5: Wi-Fi on the {}", esp_hal::chip!());
    println!("t5: heap before the radio: {}", esp_alloc::HEAP.used());

    let mut controller = match WifiController::new(peripherals.WIFI, Default::default())
    {
        Ok(controller) => controller,
        Err(error) => {
            println!("t5: the radio did not start: {error:?}");
            return;
        }
    };
    println!(
        "t5: radio on at {} ms, heap {}",
        Instant::now().as_millis(),
        esp_alloc::HEAP.used()
    );

    match controller.scan_async(&ScanConfig::default()).await {
        Ok(heard) => {
            for ap in heard {
                println!(
                    "t5: heard {:?} on channel {} at {} dBm, {:?}",
                    ap.ssid.as_str(),
                    ap.channel,
                    ap.signal_strength,
                    ap.auth_method
                );
            }
        }
        Err(error) => println!("t5: scan failed: {error:?}"),
    }
    println!("t5: scan done at {} ms", Instant::now().as_millis());

    let station = StationConfig::default()
        .with_ssid(SSID.try_into().expect("a short SSID"))
        .with_authentication(AuthenticationMethodConfig::Wpa2Personal(
            PASSPHRASE.try_into().expect("8 to 63 characters"),
        ));
    controller
        .set_config(&Config::Station(station))
        .expect("a valid station configuration");
    match controller.connect_async().await {
        Ok(info) => println!(
            "t5: joined {:?} on channel {} at {} ms",
            info.ssid.as_str(),
            info.channel,
            Instant::now().as_millis()
        ),
        Err(ConnectionError::Failed(info)) => {
            println!("t5: refused: {:?}", info.reason);
            return;
        }
        Err(error) => {
            println!("t5: join failed: {error:?}");
            return;
        }
    }

    let rng = Rng::new();
    let seed = u64::from(rng.random()) << 32 | u64::from(rng.random());
    static RESOURCES: StaticCell<StackResources<4>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(
        Interface::station(),
        embassy_net::Config::dhcpv4(Default::default()),
        RESOURCES.init(StackResources::new()),
        seed,
    );
    spawner.spawn(net(runner).expect("one network task"));
    stack.wait_config_up().await;
    if let Some(config) = stack.config_v4() {
        println!(
            "t5: address {} gateway {:?} dns {:?} at {} ms",
            config.address,
            config.gateway,
            config.dns_servers,
            Instant::now().as_millis()
        );
    }
    println!("t5: heap with the network up: {}", esp_alloc::HEAP.used());

    match stack.dns_query("example.com", DnsQueryType::A).await {
        Ok(addresses) => println!("t5: example.com is {addresses:?}"),
        Err(error) => println!("t5: DNS failed: {error:?}"),
    }

    // SNTP: one 48-byte request to the gateway's port 123.
    let mut rx_meta = [PacketMetadata::EMPTY; 2];
    let mut tx_meta = [PacketMetadata::EMPTY; 2];
    let mut rx_buffer = [0; 128];
    let mut tx_buffer = [0; 128];
    let mut udp = UdpSocket::new(
        stack,
        &mut rx_meta,
        &mut rx_buffer,
        &mut tx_meta,
        &mut tx_buffer,
    );
    udp.bind(12_300).expect("a free port");
    let mut request = [0u8; 48];
    request[0] = 0x23; // version 4, client mode
    let server = IpEndpoint::new(Ipv4Address::new(10, 0, 2, 2).into(), 123);
    udp.send_to(&request, server).await.expect("room to send");
    let mut answer = [0u8; 48];
    match with_timeout(Duration::from_secs(2), udp.recv_from(&mut answer)).await {
        Ok(Ok((48, _))) => {
            let seconds =
                u32::from_be_bytes([answer[40], answer[41], answer[42], answer[43]]);
            let unix = u64::from(seconds) - 2_208_988_800;
            println!("t5: SNTP says {unix} s since 1970");
        }
        other => println!("t5: SNTP gave {other:?}"),
    }

    let mut rx = [0; 1024];
    let mut tx = [0; 1024];
    let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
    socket.set_timeout(Some(Duration::from_secs(5)));
    // The collector's address: the gateway unless the build names another
    // (`T5_COLLECTOR=192.168.1.20`).
    let collector: Ipv4Address = option_env!("T5_COLLECTOR")
        .unwrap_or("10.0.2.2")
        .parse()
        .expect("an IPv4 address");
    let collector = IpEndpoint::new(collector.into(), 7878);
    match socket.connect(collector).await {
        Ok(()) => {
            let sent = socket.write_all(b"t5 hello\n").await;
            let mut reply = [0u8; 16];
            let read = embedded_io_async::Read::read(&mut socket, &mut reply).await;
            println!(
                "t5: TCP to {collector} at {} ms, sent {sent:?}, read {read:?} {:?}",
                Instant::now().as_millis(),
                core::str::from_utf8(&reply[..read.unwrap_or(0)])
            );
            socket.close();
        }
        Err(error) => println!("t5: TCP connect: {error:?}"),
    }

    Timer::after(Duration::from_millis(100)).await;
    println!(
        "t5: heap peak {}, now {}",
        esp_alloc::HEAP.stats().max_usage,
        esp_alloc::HEAP.used()
    );
    println!("t5: done at {} ms", Instant::now().as_millis());
}
