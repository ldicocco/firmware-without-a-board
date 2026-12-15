// harness: emulate exit-on="mqtt: done" max-seconds=60 args="--wifi ssid=lab,psk=lab-pass-2026 --net none,epoch=1796083200"
//! The Lab Monitor's telemetry over MQTT 5, with rust-mqtt. Each reading goes
//! out as a JSON report on `lab/<device>/readings` at QoS 1 and leaves the
//! backlog when the broker's PUBACK arrives. `online` is retained on
//! `lab/<device>/status`, with a will that sets `offline` if the device
//! vanishes; the settings are retained on `lab/<device>/settings`; commands
//! arrive on `lab/<device>/set/+`.

#![no_std]
#![no_main]

extern crate alloc;

use core::cell::RefCell;
use core::fmt;
use core::num::NonZero;
use core::sync::atomic::{AtomicU32, Ordering};

use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_futures::select::{Either, Either4, select, select4};
use embassy_net::dns::DnsQueryType;
use embassy_net::tcp::{ConnectError, TcpSocket};
use embassy_net::{Stack, StackResources};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Receiver;
use embassy_time::{Duration, Instant, Ticker, Timer, with_timeout};
use embedded_io_async::ErrorKind;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::{Interface, WifiController};
use rust_mqtt::Bytes;
use rust_mqtt::buffer::AllocBuffer;
use rust_mqtt::client::event::Event;
use rust_mqtt::client::options::{
    ConnectOptions, DisconnectOptions, PublicationOptions, SubscriptionOptions,
    TopicReference, WillOptions,
};
use rust_mqtt::client::{Client, MqttError};
use rust_mqtt::config::{KeepAlive, SessionExpiryInterval};
use rust_mqtt::session::Session;
use rust_mqtt::types::{
    MqttBinary, MqttString, PacketIdentifier, ReasonCode, TopicFilter, TopicName,
};
use static_cell::StaticCell;

use ch17_lab_model::LabState;
use ch18_wifi::link::{self, LINK, Network, millis};
use ch18_wifi::{settings as wifi, time};
use ch18_wifi_logic::{Backlog, Reading, WallClock};
use ch19_protocols::lab::{self, LAST_READING, READINGS, STATE};
use ch19_protocols::settings::{BROKER, DEVICE, MQTT_PORT};
use ch19_protocols_logic::{Report, Settings, Topic, Topics};

esp_bootloader_esp_idf::esp_app_desc!();

/// How many readings the run takes, one a second.
const READINGS_TO_SEND: u32 = 20;

// ANCHOR: client
/// The broker may hear nothing from the device for this long before it
/// counts the device as gone; the device pings at half of it.
const KEEP_ALIVE: NonZero<u16> = NonZero::new(10).expect("not zero");
/// How long the broker keeps the session (the subscription, the message in
/// flight) after the connection ends.
const SESSION: NonZero<u32> = NonZero::new(300).expect("not zero");

/// rust-mqtt's client, with its limits as const generics: one subscription in
/// flight, one QoS 1 message in each direction, no subscription identifiers,
/// one user property, no topic aliases. Each received packet gets a buffer
/// from the heap.
type Mqtt<'c, N> = Client<'c, 'c, N, AllocBuffer, 1, 1, 1, 0, 1, 0, 0>;
/// What the client keeps across connections, with the same limits.
type MqttSession = Session<1, 1, 1, 0, 0>;
// ANCHOR_END: client

// ANCHOR: shared
/// The readings the broker has not acknowledged, oldest first.
static WAITING: Mutex<CriticalSectionRawMutex, RefCell<Backlog<16>>> =
    Mutex::new(RefCell::new(Backlog::new()));
/// Wakes the publisher when a reading arrives.
static NEW_READING: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Tells the publisher to say goodbye and stop.
static STOP: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Readings the broker acknowledged.
static ACKNOWLEDGED: AtomicU32 = AtomicU32::new(0);

/// Moves every reading from the lab into the backlog.
#[embassy_executor::task]
async fn collect() {
    let mut readings = READINGS.subscriber().expect("a free subscriber");
    loop {
        let reading = readings.next_message_pure().await;
        WAITING.lock(|waiting| waiting.borrow_mut().push(reading));
        NEW_READING.signal(());
    }
}
// ANCHOR_END: shared

// ANCHOR: ended
/// Why a session with the broker ended.
#[derive(Debug)]
enum Ended {
    /// The connection failed: reset, closed or silent.
    Network(ErrorKind),
    /// The broker refused the connection, or ended it, with a reason.
    Broker(ReasonCode),
    /// Something else broke MQTT's rules, or a buffer was too small.
    Protocol,
}

impl fmt::Display for Ended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(kind) => write!(f, "network: {kind:?}"),
            Self::Broker(reason) => write!(f, "the broker said {reason:?}"),
            Self::Protocol => f.write_str("a protocol error"),
        }
    }
}

impl core::error::Error for Ended {}

/// rust-mqtt's errors borrow from the client; `Ended` keeps what the program
/// acts on, so that it outlives the connection.
impl<const N: usize> From<MqttError<'_, N>> for Ended {
    fn from(error: MqttError<'_, N>) -> Self {
        match error {
            MqttError::Network(kind) => Self::Network(kind),
            MqttError::Disconnect { reason, .. } => Self::Broker(reason),
            _ => Self::Protocol,
        }
    }
}
// ANCHOR_END: ended

/// A topic name from one of `Topics`'s, which are valid by construction.
fn name(topic: &Topic) -> TopicName<'_> {
    let string = MqttString::from_str(topic).expect("a topic is short UTF-8");
    TopicName::new(string).expect("a topic without wildcards")
}

/// The report of `reading` as JSON.
fn report(clock: WallClock, reading: &Reading) -> heapless::String<128> {
    let report = Report::new(clock.at(reading.uptime), &reading.values);
    serde_json_core::to_string(&report).expect("a report fits 128 bytes")
}

/// The settings as JSON.
fn settings_json(state: &LabState) -> heapless::String<64> {
    serde_json_core::to_string(&Settings::from(state)).expect("settings fit 64 bytes")
}

/// A retained message on `topic` at QoS 0.
fn retained(topic: TopicName<'_>) -> PublicationOptions<'_> {
    PublicationOptions::new(TopicReference::Name(topic)).retain()
}

/// What carries over from one connection to the next.
struct Carry {
    session: MqttSession,
    /// The reading's packet identifier while the broker has not acknowledged
    /// it: the oldest in the backlog.
    in_flight: Option<PacketIdentifier>,
    /// The first connection starts a clean session; the others resume it.
    first: bool,
}

type StateReceiver = Receiver<'static, CriticalSectionRawMutex, LabState, 4>;

// ANCHOR: connect
/// One session with the broker over `socket`, until the connection fails or
/// `STOP` is signaled.
async fn session(
    socket: &mut TcpSocket<'_>,
    clock: WallClock,
    state: &mut StateReceiver,
    carry: &mut Carry,
) -> Result<(), Ended> {
    let topics = Topics::new(DEVICE);
    let (status, settings) = (topics.status(), topics.settings());
    let (readings, commands) = (topics.readings(), topics.commands());
    let mut buffer = AllocBuffer;
    let mut client: Mqtt<'_, _> =
        Client::with_session(carry.session.clone(), &mut buffer);

    // If the connection ends without a DISCONNECT, the broker publishes this.
    let offline = MqttBinary::from_slice(b"offline").expect("short");
    let will = WillOptions::new(name(&status), offline)
        .at_least_once()
        .retain();
    let mut options = ConnectOptions::new()
        .keep_alive(KeepAlive::Seconds(KEEP_ALIVE))
        .session_expiry_interval(SessionExpiryInterval::Seconds(SESSION))
        .will(will);
    if carry.first {
        options = options.clean_start();
    }
    let id = MqttString::from_str(DEVICE).expect("a short name");
    let connected = client.connect(socket, &options, Some(id)).await?;
    carry.first = false;
    println!(
        "mqtt: connected to {BROKER} at {} ms, session {}",
        millis(),
        if connected.session_present {
            "resumed"
        } else {
            "new"
        }
    );
    // ANCHOR_END: connect

    // ANCHOR: announce
    // Status and settings are state, not events: each connection publishes
    // them again, so QoS 0 is enough. Retained, they wait for subscribers.
    client
        .publish(&retained(name(&status)), Bytes::from("online"))
        .await?;
    let json = settings_json(&state.get().await);
    client
        .publish(&retained(name(&settings)), Bytes::from(json.as_str()))
        .await?;

    let filter = TopicFilter::new(MqttString::from_str(&commands).expect("short"))
        .expect("a valid filter");
    client
        .subscribe(filter, &SubscriptionOptions::new().at_least_once())
        .await?;
    // ANCHOR_END: announce

    // ANCHOR: resume
    // A reading sent on the last connection and never acknowledged goes out
    // again with the same packet identifier and the DUP flag, if the broker
    // kept the session; if it did not, the client forgot the identifier too,
    // and the reading goes out as new.
    let at_least_once =
        PublicationOptions::new(TopicReference::Name(name(&readings))).at_least_once();
    if let Some(packet) = carry.in_flight.take()
        && connected.session_present
        && let Some(oldest) = WAITING.lock(|waiting| waiting.borrow().oldest().copied())
    {
        let json = report(clock, &oldest);
        client
            .republish(packet, &at_least_once, Bytes::from(json.as_str()))
            .await?;
        carry.in_flight = Some(packet);
        println!(
            "mqtt: sent the unacknowledged reading again, packet {}",
            packet.get()
        );
    }
    // ANCHOR_END: resume

    // ANCHOR: loop
    let mut ping = Ticker::every(Duration::from_secs(u64::from(KEEP_ALIVE.get()) / 2));
    loop {
        carry.session = client.session().clone();
        // One reading in flight at a time: the oldest, until it is acknowledged.
        if carry.in_flight.is_none()
            && let Some(oldest) =
                WAITING.lock(|waiting| waiting.borrow().oldest().copied())
        {
            let json = report(clock, &oldest);
            let packet = client
                .publish(&at_least_once, Bytes::from(json.as_str()))
                .await?;
            carry.in_flight = packet;
            continue;
        }
        // Only `poll_header` is safe to cancel: the body is read outside the
        // select, once a header has arrived.
        match select4(
            client.poll_header(),
            NEW_READING.wait(),
            state.changed(),
            select(ping.next(), STOP.wait()),
        )
        .await
        {
            Either4::First(header) => match client.poll_body(header?).await? {
                Event::PublishAcknowledged(ack)
                    if Some(ack.packet_identifier) == carry.in_flight =>
                {
                    carry.in_flight = None;
                    WAITING.lock(|waiting| waiting.borrow_mut().sent());
                    ACKNOWLEDGED.fetch_add(1, Ordering::Relaxed);
                }
                Event::Publish(message) => {
                    if let TopicReference::Name(topic)
                    | TopicReference::Mapping(topic, _) = &message.topic
                    {
                        let topic = topic.as_ref().as_str();
                        match topics.command(topic, message.message.as_bytes()) {
                            Ok(command) => lab::COMMANDS.send(command).await,
                            Err(error) => println!("mqtt: {topic}: {error}"),
                        }
                    }
                }
                Event::Suback(_) => println!("mqtt: subscribed to {commands}"),
                _ => {}
            },
            // Back to the top, which sends the new reading if none is in flight.
            Either4::Second(()) => {}
            Either4::Third(state) => {
                let json = settings_json(&state);
                client
                    .publish(&retained(name(&settings)), Bytes::from(json.as_str()))
                    .await?;
            }
            Either4::Fourth(Either::First(())) => client.ping().await?,
            Either4::Fourth(Either::Second(())) => {
                // Goodbye: `offline` by hand, then a DISCONNECT, after which
                // the broker discards the will.
                client
                    .publish(&retained(name(&status)), Bytes::from("offline"))
                    .await?;
                client.disconnect(&DisconnectOptions::new()).await?;
                return Ok(());
            }
        }
    }
    // ANCHOR_END: loop
}

// ANCHOR: publisher
/// Why the publisher cannot reach the broker yet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Waiting {
    /// The name has no address: a network whose DNS does not know it.
    NoAddress,
    /// The broker's computer answered with a reset: nothing listens there.
    Refused,
}

impl fmt::Display for Waiting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAddress => write!(f, "{BROKER} has no address"),
            Self::Refused => write!(f, "{BROKER}:{MQTT_PORT} refused"),
        }
    }
}

/// Says why the readings wait, once for each new reason rather than at every
/// attempt.
fn wait(last: &mut Option<Waiting>, now: Waiting) {
    if last.replace(now) != Some(now) {
        println!("mqtt: {now}; readings wait");
    }
}

/// Keeps a session with the broker until `STOP`, reconnecting after failures.
/// `STOP` may come while there is no session, which the loop checks without
/// taking the signal, or during one, which takes it and says goodbye.
async fn publisher(stack: Stack<'static>, clock: WallClock) {
    let mut state = STATE.receiver().expect("a free receiver");
    let mut carry = Carry {
        session: MqttSession::default(),
        in_flight: None,
        first: true,
    };
    let (mut rx, mut tx) = ([0; 1024], [0; 1024]);
    let mut waiting = None;
    while !STOP.signaled() {
        let answer = stack.dns_query(BROKER, DnsQueryType::A).await;
        let Some(address) = answer.ok().and_then(|found| found.first().copied()) else {
            wait(&mut waiting, Waiting::NoAddress);
            Timer::after(Duration::from_secs(2)).await;
            continue;
        };
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        match with_timeout(Duration::from_secs(5), socket.connect((address, MQTT_PORT)))
            .await
        {
            Ok(Ok(())) => waiting = None,
            Ok(Err(ConnectError::ConnectionReset)) => {
                wait(&mut waiting, Waiting::Refused);
                Timer::after(Duration::from_secs(2)).await;
                continue;
            }
            _ => {
                println!("mqtt: {BROKER}:{MQTT_PORT} unreachable at {} ms", millis());
                Timer::after(Duration::from_secs(2)).await;
                continue;
            }
        }
        // A connection that hears nothing, not even a ping's answer, for one
        // and a half keep-alive periods is dead.
        socket.set_timeout(Some(Duration::from_secs(15)));
        let result = session(&mut socket, clock, &mut state, &mut carry).await;
        // A FIN after the goodbye; a reset after a failure, since a dropped
        // socket sends nothing at all.
        if let Err(error) = &result {
            println!("mqtt: connection lost at {} ms: {error}", millis());
            socket.abort();
        } else {
            socket.close();
        }
        let _ = with_timeout(Duration::from_secs(1), socket.flush()).await;
        if result.is_ok() {
            return;
        }
        drop(socket);
        Timer::after(Duration::from_secs(1)).await;
    }
}
// ANCHOR_END: publisher

/// Waits for the last reading, then for every reading to be acknowledged or
/// dropped, at most 5 s more, then tells the publisher to stop. (An empty
/// backlog is no sign: the last reading may not have reached it yet.)
async fn finish() {
    LAST_READING.wait().await;
    let _ = with_timeout(Duration::from_secs(5), async {
        loop {
            let dropped = WAITING.lock(|waiting| waiting.borrow().dropped());
            if ACKNOWLEDGED.load(Ordering::Relaxed) + dropped >= READINGS_TO_SEND {
                break;
            }
            Timer::after(Duration::from_millis(100)).await;
        }
    })
    .await;
    STOP.signal(());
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

    let controller = WifiController::new(peripherals.WIFI, Default::default())
        .expect("the radio starts");
    // DHCP, DNS, SNTP's socket and the broker's.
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
    spawner.spawn(collect().expect("one collector"));
    spawner.spawn(lab::lab(READINGS_TO_SEND).expect("one lab"));
    println!("mqtt: {READINGS_TO_SEND} readings for {BROKER}:{MQTT_PORT} as {DEVICE}");

    let mut link = LINK.receiver().expect("a free receiver");
    link.get_and(|state| state.is_online()).await;
    let clock = loop {
        match time::sync(stack, wifi::TIME_SERVER).await {
            Ok(clock) => break clock,
            Err(error) => println!("mqtt: no time yet: {error}"),
        }
        Timer::after(Duration::from_secs(2)).await;
    };
    println!("mqtt: the time is {}", clock.at(Instant::now().as_micros()));

    join(publisher(stack, clock), finish()).await;
    let (waiting, dropped) = WAITING.lock(|waiting| {
        let waiting = waiting.borrow();
        (waiting.len(), waiting.dropped())
    });
    println!(
        "mqtt: {} acknowledged, {waiting} waiting, {dropped} dropped; heap peak {} bytes",
        ACKNOWLEDGED.load(Ordering::Relaxed),
        esp_alloc::HEAP.stats().max_usage
    );
    println!("mqtt: done");
    Timer::after(Duration::from_millis(100)).await;
}
// ANCHOR_END: main
