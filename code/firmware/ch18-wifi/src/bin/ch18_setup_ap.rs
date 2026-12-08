// harness: emulate exit-on="setup: acknowledged" max-seconds=30 args="--wifi-sta ssid=LabMonitor-Setup,psk=lab-setup-2026"
//! A Lab Monitor that knows no network opens its own: an access point, a DHCP
//! server for the laptop that joins it, and a page on port 80. Chapter 19
//! turns the page into a form.

#![no_std]
#![no_main]

extern crate alloc;

use core::fmt::Write as _;
use core::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

use edge_dhcp::server::{Server, ServerOptions};
use edge_dhcp::{DhcpOption, MessageType, Packet};
use edge_nal::{UdpBind, UdpReceive, UdpSend};
use edge_nal_embassy::{Udp, UdpBuffers};
use embassy_executor::Spawner;
use embassy_net::tcp::TcpSocket;
use embassy_net::{Ipv4Cidr, Stack, StackResources, StaticConfigV4};
use embassy_time::{Duration, Instant, Timer};
use embedded_io_async::{ErrorType, Write};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::ap::{AccessPointConfig, EventInfo};
use esp_radio::wifi::{AuthenticationMethodConfig, Config, Interface, WifiController};
use static_cell::StaticCell;

use ch18_wifi::link::{self, millis};

esp_bootloader_esp_idf::esp_app_desc!();

const SSID: &str = "LabMonitor-Setup";
const PASSPHRASE: &str = "lab-setup-2026";
/// The device's own address on its network; DHCP leases from .50 up.
const ADDRESS: Ipv4Addr = Ipv4Addr::new(192, 168, 4, 1);

// ANCHOR: logged
/// A UDP socket that prints the DHCP replies it sends, so the run shows the
/// server's side of the exchange: an OFFER, then an ACK.
struct Logged<S>(S);

impl<S: ErrorType> ErrorType for Logged<S> {
    type Error = S::Error;
}

impl<S: UdpReceive> UdpReceive for Logged<S> {
    async fn receive(
        &mut self,
        buffer: &mut [u8],
    ) -> Result<(usize, SocketAddr), S::Error> {
        self.0.receive(buffer).await
    }
}

impl<S: UdpSend> UdpSend for Logged<S> {
    async fn send(&mut self, remote: SocketAddr, data: &[u8]) -> Result<(), S::Error> {
        if let Ok(reply) = Packet::decode(data) {
            let kind = reply.options.iter().find_map(|option| match option {
                DhcpOption::MessageType(MessageType::Offer) => Some("offered"),
                DhcpOption::MessageType(MessageType::Ack) => Some("acknowledged"),
                DhcpOption::MessageType(MessageType::Nak) => Some("refused"),
                _ => None,
            });
            if let Some(kind) = kind {
                println!("setup: {kind} {} after {} ms", reply.yiaddr, millis());
            }
        }
        self.0.send(remote, data).await
    }
}
// ANCHOR_END: logged

// ANCHOR: dhcp
/// The DHCP server: one socket on port 67 and a table of four leases, all
/// static. embassy-net has a DHCP client only; edge-dhcp is the server.
#[embassy_executor::task]
async fn dhcp(stack: Stack<'static>) {
    static BUFFERS: StaticCell<UdpBuffers<1, 600, 600, 2>> = StaticCell::new();
    let udp = Udp::new(stack, BUFFERS.init(UdpBuffers::new()));
    let any = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 67));
    let mut socket = Logged(udp.bind(any).await.expect("port 67 is free"));

    // The gateway a lease names: the device itself, as on a home router.
    let mut gateway = [ADDRESS];
    let options = ServerOptions::new(ADDRESS, Some(&mut gateway));
    let mut leases = Server::<_, 4>::new(|| Instant::now().as_secs(), ADDRESS);
    let mut buffer = [0; 600];
    if let Err(error) =
        edge_dhcp::io::server::run(&mut leases, &options, &mut socket, &mut buffer)
            .await
    {
        println!("setup: the DHCP server stopped: {error:?}");
    }
}
// ANCHOR_END: dhcp

/// Prints the stations that join and leave the access point.
#[embassy_executor::task]
async fn stations(controller: WifiController<'static>) {
    loop {
        match controller
            .wait_for_access_point_connected_event_async()
            .await
        {
            Ok(EventInfo::Connected(info)) => {
                println!("setup: {} joined after {} ms", Mac(info.mac), millis());
            }
            Ok(EventInfo::Disconnected(info)) => {
                println!("setup: {} left: {:?}", Mac(info.mac), info.reason);
            }
            Err(error) => {
                println!("setup: no more station events: {error:?}");
                return;
            }
        }
    }
}

/// A MAC address as six hex pairs.
struct Mac([u8; 6]);

impl core::fmt::Display for Mac {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}")
    }
}

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    let mut controller = WifiController::new(peripherals.WIFI, Default::default())
        .expect("the radio starts");
    let access_point = AccessPointConfig::default()
        .with_ssid(SSID.try_into().expect("a short SSID"))
        .with_channel(6)
        .with_authentication(AuthenticationMethodConfig::Wpa2Personal(
            PASSPHRASE.try_into().expect("8 to 63 characters"),
        ));
    controller
        .set_config(&Config::AccessPoint(access_point))
        .expect("a valid access point");
    println!("setup: {SSID} is on the air after {} ms", millis());

    // A fixed address: the device is the network here, nobody leases it one.
    let config = embassy_net::Config::ipv4_static(StaticConfigV4 {
        address: Ipv4Cidr::new(ADDRESS, 24),
        gateway: None,
        dns_servers: Default::default(),
    });
    // The DHCP server's socket, the page's, and the DNS socket embassy-net
    // keeps whenever its `dns` feature is on.
    static RESOURCES: StaticCell<StackResources<3>> = StaticCell::new();
    let rng = Rng::new();
    let seed = u64::from(rng.random()) << 32 | u64::from(rng.random());
    let (stack, runner) = embassy_net::new(
        Interface::access_point(),
        config,
        RESOURCES.init(StackResources::new()),
        seed,
    );
    spawner.spawn(link::net_task(runner).expect("one network task"));
    spawner.spawn(dhcp(stack).expect("one DHCP server"));
    spawner.spawn(stations(controller).expect("one station watcher"));
    serve(stack).await
}
// ANCHOR_END: main

// ANCHOR: serve
/// Answers every connection to port 80 with a short page, one at a time.
async fn serve(stack: Stack<'static>) -> ! {
    let (mut rx_buffer, mut tx_buffer) = ([0; 512], [0; 512]);
    loop {
        let mut socket = TcpSocket::new(stack, &mut rx_buffer, &mut tx_buffer);
        socket.set_timeout(Some(Duration::from_secs(10)));
        if socket.accept(80).await.is_err() {
            continue;
        }
        let Some(peer) = socket.remote_endpoint() else {
            continue;
        };
        let mut request = [0; 512];
        let mut len = 0;
        // Read the request's head: up to the blank line that ends it.
        while !request[..len].windows(4).any(|w| w == b"\r\n\r\n")
            && len < request.len()
        {
            match socket.read(&mut request[len..]).await {
                Ok(0) | Err(_) => break,
                Ok(read) => len += read,
            }
        }
        let head = core::str::from_utf8(&request[..len]).unwrap_or("");
        let first = head.lines().next().unwrap_or("");
        println!("setup: {peer} asked for {first:?}");

        let body = "Lab Monitor setup\nNo network is configured yet.\n";
        let mut response = heapless::String::<256>::new();
        write!(
            response,
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("the response fits");
        if socket.write_all(response.as_bytes()).await.is_ok() {
            let _ = socket.flush().await;
        }
        socket.close();
        // Give the FIN a moment to leave before the socket is dropped.
        Timer::after(Duration::from_millis(100)).await;
    }
}
// ANCHOR_END: serve
