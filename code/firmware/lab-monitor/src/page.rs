//! Chapter 19's configuration page, in the product: the page, the settings as
//! JSON, the form that changes them, and a WebSocket with every reading. The
//! form's commands join the panel's and MQTT's on the way to the lab task,
//! which checks, saves and announces them whichever way they came.

use core::fmt::Write as _;

use ch18_wifi_logic::WallClock;
use ch19_protocols_logic::{Report, Settings, SettingsForm};
use embassy_executor::Spawner;
use embassy_net::Stack;
use embassy_time::Instant;
use esp_println::println;
use picoserve::futures::Either;
use picoserve::io::{Read, Write};
use picoserve::response::ws::{Message, SocketRx, SocketTx, WebSocketCallback};
use picoserve::response::{
    File, IntoResponse, Redirect, Response, StatusCode, WebSocketUpgrade,
};
use picoserve::routing::{PathRouter, get, get_service, post};
use picoserve::{Config, Router};

use crate::links::{COMMANDS, LIVE, SHOWN};
use crate::net::CLOCK;

/// HTTP's port.
pub const PORT: u16 = 80;

/// Chapter 19's page, unchanged: the product serves the same settings.
const PAGE: &str = include_str!("../../ch19-protocols/page/index.html");

// ANCHOR: server
/// How many connections the page serves at once. Chapter 19 had three; the
/// product has two, to keep internal RAM for the main stack: the live view
/// keeps one for as long as the page is open, and the page and its settings
/// take turns on the other.
pub const WEB_TASKS: usize = 2;

/// Each connection's buffers, in bytes: what TCP has received and not read,
/// what it has to send, and picoserve's for a request's head. A browser's
/// request fits in 1 KiB, and the page goes out in pieces.
const RX: usize = 512;
const TX: usize = 512;
const HTTP: usize = 1024;

/// picoserve's defaults: 5 s for a request to start, one request a
/// connection.
static CONFIG: Config = Config::const_default();

/// Starts the page's servers on `stack`.
pub fn start(spawner: Spawner, stack: Stack<'static>) {
    for id in 0..WEB_TASKS {
        spawner.spawn(web(id, stack).expect("a free server task"));
    }
}

/// One server: a connection at a time on `PORT`.
#[embassy_executor::task(pool_size = WEB_TASKS)]
async fn web(id: usize, stack: Stack<'static>) -> ! {
    let app = router();
    let (mut rx, mut tx, mut http) = ([0; RX], [0; TX], [0; HTTP]);
    picoserve::Server::new(&app, &CONFIG, &mut http)
        .listen_and_serve(id, stack, PORT, &mut rx, &mut tx)
        .await
        .into_never()
}
// ANCHOR_END: server

/// What the server answers, by path and method (Chapter 19's router).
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

// ANCHOR: handlers
/// `GET /api/settings`: what the lab task last announced,
/// `{"limit":30.0,"armed":true}`; 503 before the lab task has started.
async fn settings() -> Result<impl IntoResponse, (StatusCode, &'static str)> {
    let shown: Settings = SHOWN
        .try_get()
        .ok_or((StatusCode::SERVICE_UNAVAILABLE, "starting\n"))?;
    let json: heapless::String<64> =
        serde_json_core::to_string(&shown).expect("settings fit 64 bytes");
    Ok(Response::ok(json).with_content_type("application/json"))
}

/// `POST /settings` from the page's form: the commands go to the lab task,
/// like the panel's and MQTT's, and the browser back to the page. A limit
/// out of range is refused with 400.
async fn save(
    picoserve::extract::Form(form): picoserve::extract::Form<SettingsForm>,
) -> Result<Redirect, (StatusCode, heapless::String<64>)> {
    let commands = form.commands().map_err(|error| {
        let mut text = heapless::String::new();
        let _ = writeln!(text, "limit: {error}");
        (StatusCode::BAD_REQUEST, text)
    })?;
    println!("page: new settings from the form");
    for command in commands {
        COMMANDS.send(command).await;
    }
    Ok(Redirect::to("/"))
}
// ANCHOR_END: handlers

/// The report of `values`, measured now, as JSON.
fn report(
    clock: WallClock,
    values: &ch17_lab_model::Readings,
) -> heapless::String<128> {
    let report = Report::new(clock.at(Instant::now().as_micros()), values);
    serde_json_core::to_string(&report).expect("a report fits 128 bytes")
}

/// `GET /live`, upgraded to a WebSocket: each reading as a JSON text message,
/// as in Chapter 19. It answers pings and a close.
struct Live;

impl WebSocketCallback for Live {
    async fn run<R: Read, W: Write<Error = R::Error>>(
        self,
        mut rx: SocketRx<R>,
        mut tx: SocketTx<W>,
    ) -> Result<(), W::Error> {
        // As many viewers as the channel has subscribers; 1013 is WebSocket's
        // "try again later".
        let Ok(mut readings) = LIVE.subscriber() else {
            return tx.close((1013, "too many viewers")).await;
        };
        let clock = *CLOCK.get().await;
        println!("page: a viewer connected");
        let mut buffer = [0; 128];
        let reason = loop {
            let next = rx.next_message(&mut buffer, readings.next_message_pure());
            match next.await? {
                Either::First(Ok(Message::Ping(data))) => tx.send_pong(data).await?,
                Either::First(Ok(Message::Close(_))) => break None,
                Either::First(Ok(_)) => {}
                Either::First(Err(error)) => break Some((error.code(), "")),
                Either::Second(values) => tx.send_text(&report(clock, &values)).await?,
            }
        };
        println!("page: the viewer left");
        tx.close(reason).await
    }
}
