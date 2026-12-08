// harness: emulate exit-on="page: serving" max-seconds=20 args="--wifi ssid=lab,psk=lab-pass-2026 --net none,epoch=1796083200"
//! The Lab Monitor's configuration page, served by picoserve on port 80: the
//! page itself, the settings as JSON, a form that changes them, and a
//! WebSocket that pushes each reading as the lab takes it.

#![no_std]
#![no_main]

extern crate alloc;

use core::fmt::Write as _;

use embassy_executor::Spawner;
use embassy_net::{Stack, StackResources};
use embassy_sync::once_lock::OnceLock;
use embassy_time::{Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::{Interface, WifiController};
use picoserve::futures::Either;
use picoserve::io::{Read, Write};
use picoserve::response::ws::{Message, SocketRx, SocketTx, WebSocketCallback};
use picoserve::response::{
    File, IntoResponse, Redirect, Response, StatusCode, WebSocketUpgrade,
};
use picoserve::routing::{PathRouter, get, get_service, post};
use picoserve::{Config, Router};
use static_cell::StaticCell;

use ch18_wifi::link::{self, LINK, Network};
use ch18_wifi::{settings as wifi, time};
use ch18_wifi_logic::{Reading, WallClock};
use ch19_protocols::lab::{self, COMMANDS, READINGS, STATE};
use ch19_protocols_logic::{Report, Settings, SettingsForm};

esp_bootloader_esp_idf::esp_app_desc!();

/// HTTP's port.
const PORT: u16 = 80;

/// The page, built into the firmware.
const PAGE: &str = include_str!("../../page/index.html");

// ANCHOR: router
/// What the server answers, by path and method. A function, not a static:
/// the router's type has closures in it, which stable Rust cannot name, so
/// each server task builds its own.
fn router() -> Router<impl PathRouter> {
    Router::new()
        .route("/", get_service(File::html(PAGE)))
        .route("/api/settings", get(settings))
        .route("/settings", post(save))
        .route(
            "/live",
            get(|upgrade: WebSocketUpgrade| async move { upgrade.on_upgrade(Live) }),
        )
}
// ANCHOR_END: router

// ANCHOR: handlers
/// `GET /api/settings`: `{"limit":28.0,"armed":true}`.
async fn settings() -> impl IntoResponse {
    let state = STATE.try_get().unwrap_or_default();
    let json: heapless::String<64> =
        serde_json_core::to_string(&Settings::from(&state))
            .expect("settings fit 64 bytes");
    Response::ok(json).with_content_type("application/json")
}

/// `POST /settings` from the page's form: the lab task gets the commands, the
/// browser goes back to the page. A limit out of range is refused with 400.
async fn save(
    picoserve::extract::Form(form): picoserve::extract::Form<SettingsForm>,
) -> Result<Redirect, (StatusCode, heapless::String<64>)> {
    let commands = form.commands().map_err(|error| {
        let mut text = heapless::String::new();
        let _ = writeln!(text, "limit: {error}");
        (StatusCode::BAD_REQUEST, text)
    })?;
    for command in commands {
        COMMANDS.send(command).await;
    }
    Ok(Redirect::to("/"))
}
// ANCHOR_END: handlers

/// The wall clock, once SNTP has set it.
static CLOCK: OnceLock<WallClock> = OnceLock::new();

/// The report of `reading` as JSON.
fn report(clock: WallClock, reading: &Reading) -> heapless::String<128> {
    let report = Report::new(clock.at(reading.uptime), &reading.values);
    serde_json_core::to_string(&report).expect("a report fits 128 bytes")
}

// ANCHOR: live
/// `GET /live`, upgraded to a WebSocket: each reading as a JSON text message.
/// It answers pings and a close; the page sends nothing else.
struct Live;

impl WebSocketCallback for Live {
    async fn run<R: Read, W: Write<Error = R::Error>>(
        self,
        mut rx: SocketRx<R>,
        mut tx: SocketTx<W>,
    ) -> Result<(), W::Error> {
        // As many viewers as the readings channel has subscribers; 1013 is
        // WebSocket's "try again later".
        let Ok(mut readings) = READINGS.subscriber() else {
            return tx.close((1013, "too many viewers")).await;
        };
        let clock = *CLOCK.get().await;
        println!("page: a viewer connected");
        let mut buffer = [0; 128];
        let reason = loop {
            // Waits for a message from the browser or the next reading,
            // whichever comes first: the subscriber's wait is safe to cancel.
            let next = rx.next_message(&mut buffer, readings.next_message_pure());
            match next.await? {
                Either::First(Ok(Message::Ping(data))) => tx.send_pong(data).await?,
                Either::First(Ok(Message::Close(_))) => break None,
                Either::First(Ok(_)) => {}
                Either::First(Err(error)) => break Some((error.code(), "")),
                Either::Second(reading) => {
                    tx.send_text(&report(clock, &reading)).await?
                }
            }
        };
        println!("page: the viewer left");
        tx.close(reason).await
    }
}
// ANCHOR_END: live

// ANCHOR: server
/// How many connections the page serves at once: the page, its settings and
/// its WebSocket, which keeps one for as long as the page is open.
const WEB_TASKS: usize = 3;

/// picoserve's defaults: 5 s for a request to start, and one request a
/// connection.
static CONFIG: Config = Config::const_default();

/// One server: a connection at a time on `PORT`, with its own buffers.
#[embassy_executor::task(pool_size = WEB_TASKS)]
async fn web(id: usize, stack: Stack<'static>) -> ! {
    let app = router();
    let (mut rx, mut tx, mut http) = ([0; 1024], [0; 1024], [0; 2048]);
    picoserve::Server::new(&app, &CONFIG, &mut http)
        .listen_and_serve(id, stack, PORT, &mut rx, &mut tx)
        .await
        .into_never()
}
// ANCHOR_END: server

// ANCHOR: mac
/// A locally administered address (bit 1 of the first byte set), for a chip
/// whose eFuse holds none.
const FALLBACK_MAC: [u8; 6] = [0x02, 0x4c, 0x41, 0x42, 0x00, 0x03];

/// Gives the radio an address if the eFuse has none, before the radio starts.
/// A chip from the factory always has one, and this leaves it alone; the
/// emulated S31 without a board has none, and without one esp32sim's NAT
/// cannot bring it a connection.
fn ensure_mac() {
    use esp_hal::efuse::{self, MacAddress};
    if efuse::base_mac_address().as_bytes() == [0; 6] {
        let mac = MacAddress::new_eui48(FALLBACK_MAC);
        efuse::override_mac_address(mac).expect("the only override");
        println!("page: no MAC address in eFuse; using {mac}");
    }
}
// ANCHOR_END: mac

// ANCHOR: main
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    ensure_mac();
    let controller = WifiController::new(peripherals.WIFI, Default::default())
        .expect("the radio starts");
    // DHCP, DNS, SNTP's socket, and a TCP socket for each server task.
    static RESOURCES: StaticCell<StackResources<{ 3 + WEB_TASKS }>> = StaticCell::new();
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
    spawner.spawn(lab::lab(u32::MAX).expect("one lab"));

    let mut link = LINK.receiver().expect("a free receiver");
    link.get_and(|state| state.is_online()).await;
    let clock = loop {
        match time::sync(stack, wifi::TIME_SERVER).await {
            Ok(clock) => break clock,
            Err(error) => println!("page: no time yet: {error}"),
        }
        Timer::after(Duration::from_secs(2)).await;
    };
    let _ = CLOCK.init(clock);
    println!("page: the time is {}", clock.at(Instant::now().as_micros()));

    for id in 0..WEB_TASKS {
        spawner.spawn(web(id, stack).expect("a free server task"));
    }
    let address = stack.config_v4().map(|config| config.address.address());
    match address {
        Some(address) => println!("page: serving on http://{address}/"),
        None => println!("page: serving, with no address yet"),
    }
    core::future::pending::<()>().await;
}
// ANCHOR_END: main
