// harness: emulate exit-on="fetch: done" max-seconds=30 args="--wifi ssid=lab,psk=lab-pass-2026 --net none,epoch=1796083200"
//! Fetches the lab's profile, a small JSON document, from the lab's server
//! twice: over plain HTTP with reqwless, then over HTTPS, TLS 1.3 with
//! embedded-tls, checking the server's certificate against the lab's CA. It
//! prints what the handshake cost: time, stack, and how late it made a ticker
//! on the same executor.

#![no_std]
#![no_main]

extern crate alloc;

use core::fmt;
use core::sync::atomic::{AtomicU32, Ordering};

use embassy_executor::Spawner;
use embassy_net::dns::{self, DnsQueryType, DnsSocket};
use embassy_net::tcp::client::{TcpClient, TcpClientState};
use embassy_net::tcp::{ConnectError, TcpSocket};
use embassy_net::{Stack, StackResources};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embedded_tls::{Aes128GcmSha256, TlsConfig, TlsConnection, TlsContext, TlsError};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::{Interface, WifiController};
use reqwless::client::HttpClient;
use reqwless::request::{Method, Request, RequestBuilder};
use reqwless::response::Response;
use static_cell::{ConstStaticCell, StaticCell};

use ch18_wifi::link::{self, LINK, Network, millis};
use ch18_wifi::{settings as wifi, time};
use ch19_protocols::settings::{HTTP_PORT, HTTPS_PORT, SERVER};
use ch19_protocols::stack;
use ch19_protocols::tls::{ChipRng, LabTrust, WallTime};
use ch19_protocols_logic::Profile;

esp_bootloader_esp_idf::esp_app_desc!();

/// The profile's path on the server.
const PROFILE: &str = "/profile.json";

/// Why a fetch failed.
#[derive(Debug)]
enum FetchError {
    Dns(dns::Error),
    Connect(ConnectError),
    Http(reqwless::Error),
    Tls(TlsError),
    Status(u16),
    Json(serde_json_core::de::Error),
    Timeout,
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dns(error) => write!(f, "DNS: {error:?}"),
            Self::Connect(error) => write!(f, "connecting: {error:?}"),
            Self::Http(error) => write!(f, "HTTP: {error:?}"),
            Self::Tls(error) => write!(f, "TLS: {error:?}"),
            Self::Status(status) => write!(f, "the server answered {status}"),
            Self::Json(error) => write!(f, "JSON: {error}"),
            Self::Timeout => f.write_str("no answer in time"),
        }
    }
}

impl core::error::Error for FetchError {}

impl From<dns::Error> for FetchError {
    fn from(error: dns::Error) -> Self {
        Self::Dns(error)
    }
}

impl From<ConnectError> for FetchError {
    fn from(error: ConnectError) -> Self {
        Self::Connect(error)
    }
}

impl From<reqwless::Error> for FetchError {
    fn from(error: reqwless::Error) -> Self {
        Self::Http(error)
    }
}

impl From<TlsError> for FetchError {
    fn from(error: TlsError) -> Self {
        Self::Tls(error)
    }
}

impl From<serde_json_core::de::Error> for FetchError {
    fn from(error: serde_json_core::de::Error) -> Self {
        Self::Json(error)
    }
}

/// Reads a profile's JSON and prints it.
fn show(how: &str, body: &[u8]) -> Result<(), FetchError> {
    let (profile, _) = serde_json_core::from_slice::<Profile>(body)?;
    println!(
        "fetch: {how}: {} in {}, UTC{:+} min",
        profile.name, profile.timezone, profile.utc_offset_minutes
    );
    Ok(())
}

// ANCHOR: http
/// The profile over plain HTTP: reqwless resolves the name, connects, sends
/// the request and reads the answer's head into `buffer`, then the body.
async fn over_http(stack: Stack<'static>) -> Result<(), FetchError> {
    // One connection at a time, with 1 KiB each way.
    static STATE: StaticCell<TcpClientState<1, 1024, 1024>> = StaticCell::new();
    let state = STATE.init(TcpClientState::new());
    let tcp = TcpClient::new(stack, state);
    let dns = DnsSocket::new(stack);
    let mut client = HttpClient::new(&tcp, &dns);

    let mut url = heapless::String::<64>::new();
    fmt::write(
        &mut url,
        format_args!("http://{SERVER}:{HTTP_PORT}{PROFILE}"),
    )
    .expect("the URL fits");
    let mut buffer = [0; 1024];
    let mut request = client.request(Method::GET, &url).await?;
    let response = request.send(&mut buffer).await?;
    if !response.status.is_successful() {
        return Err(FetchError::Status(response.status.0));
    }
    let body = response.body().read_to_end().await?;
    show("over HTTP", body)
}
// ANCHOR_END: http

// ANCHOR: buffers
/// TLS's record buffers. A record from the server may be the largest TLS
/// allows, 16 KiB of data and 256 bytes of overhead, and must fit whole to be
/// decrypted; the device's own records are small.
static RECORD_READ: ConstStaticCell<[u8; 16_640]> = ConstStaticCell::new([0; 16_640]);
static RECORD_WRITE: ConstStaticCell<[u8; 4096]> = ConstStaticCell::new([0; 4096]);
// ANCHOR_END: buffers

// ANCHOR: https
/// The profile over HTTPS: a TCP connection, TLS 1.3 on it, and reqwless's
/// request and response over the TLS connection.
async fn over_https(stack: Stack<'static>) -> Result<(), FetchError> {
    let address = stack
        .dns_query(SERVER, DnsQueryType::A)
        .await?
        .first()
        .copied()
        .ok_or(FetchError::Dns(dns::Error::Failed))?;
    let (mut rx, mut tx) = ([0; 1024], [0; 1024]);
    let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
    socket.set_timeout(Some(Duration::from_secs(10)));
    socket.connect((address, HTTPS_PORT)).await?;

    // TLS borrows the socket, so that the socket is still ours afterwards.
    let mut tls = TlsConnection::<_, Aes128GcmSha256>::new(
        &mut socket,
        RECORD_READ.take(),
        RECORD_WRITE.take(),
    );
    let result = fetch_over_tls(&mut tls).await;
    match result {
        // TLS's close_notify, then TCP's FIN.
        Ok(()) => {
            let _ = tls.close().await;
            socket.close();
        }
        // A socket that is dropped sends nothing at all: end it with a reset,
        // or the server keeps a half-open connection until it times out.
        Err(_) => socket.abort(),
    }
    let _ = with_timeout(Duration::from_secs(1), socket.flush()).await;
    result
}

/// The handshake, then one request and its response.
async fn fetch_over_tls(
    tls: &mut TlsConnection<'_, &mut TcpSocket<'_>, Aes128GcmSha256>,
) -> Result<(), FetchError> {
    // The name the certificate must carry, and which the server is told.
    let config = TlsConfig::new().with_server_name(SERVER);
    let trust = LabTrust::new(ChipRng::new());

    stack::paint();
    LATEST.store(0, Ordering::Relaxed);
    let started = Instant::now();
    tls.open(TlsContext::new(&config, trust)).await?;
    println!(
        "fetch: TLS 1.3 with {SERVER} after {} ms; stack {} of {} bytes; \
         a 10 ms ticker was up to {} ms late",
        started.elapsed().as_millis(),
        stack::deepest(),
        stack::size(),
        LATEST.load(Ordering::Relaxed) / 1000,
    );

    let request = Request::get(PROFILE).host(SERVER).build();
    request.write_header(tls).await?;
    tls.flush().await?;
    let mut head = [0; 1024];
    let response = Response::read(tls, Method::GET, &mut head).await?;
    if !response.status.is_successful() {
        return Err(FetchError::Status(response.status.0));
    }
    // The TLS connection is not one reqwless can borrow a buffer from, so the
    // body is read into one of ours.
    let mut body = [0; 512];
    let len = response.body().reader().read_to_end(&mut body).await?;
    show("over HTTPS", &body[..len])
}
// ANCHOR_END: https

// ANCHOR: ticker
/// The most a 10 ms timer has fired late since it was last reset, in µs.
static LATEST: AtomicU32 = AtomicU32::new(0);

/// A task that wants to run every 10 ms, as a display loop would, and records
/// how late it gets to run.
#[embassy_executor::task]
async fn ticker() {
    let period = Duration::from_millis(10);
    loop {
        let due = Instant::now() + period;
        Timer::at(due).await;
        let late = Instant::now().saturating_duration_since(due).as_micros();
        LATEST.fetch_max(u32::try_from(late).unwrap_or(u32::MAX), Ordering::Relaxed);
    }
}
// ANCHOR_END: ticker

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // The radio's heap, as in Chapter 18. TLS allocates nothing: its buffers
    // are the statics above.
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    let controller = WifiController::new(peripherals.WIFI, Default::default())
        .expect("the radio starts");
    // DHCP, DNS, SNTP's socket, and one TCP connection at a time.
    static RESOURCES: StaticCell<StackResources<4>> = StaticCell::new();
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
    spawner.spawn(ticker().expect("one ticker"));

    let mut link = LINK.receiver().expect("a free receiver");
    link.get_and(|state| state.is_online()).await;
    match time::sync(stack, wifi::TIME_SERVER).await {
        Ok(clock) => {
            let now = clock.at(Instant::now().as_micros());
            WallTime::set(now);
            println!("fetch: the time is {now}");
        }
        Err(error) => println!("fetch: no time, so no validity check: {error}"),
    }

    let deadline = Duration::from_secs(10);
    for (scheme, result) in [
        ("http", with_timeout(deadline, over_http(stack)).await),
        ("https", with_timeout(deadline, over_https(stack)).await),
    ] {
        if let Err(error) = result.unwrap_or(Err(FetchError::Timeout)) {
            println!("fetch: {scheme}://{SERVER}{PROFILE}: {error}");
        }
    }
    println!(
        "fetch: heap peak {} bytes at {} ms",
        esp_alloc::HEAP.stats().max_usage,
        millis()
    );
    println!("fetch: done");
    Timer::after(Duration::from_millis(100)).await;
}
// ANCHOR_END: main
