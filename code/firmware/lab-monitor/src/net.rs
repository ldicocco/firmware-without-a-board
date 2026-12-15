//! The network: Chapter 18's link and clock, and Chapter 19's MQTT, cut down to
//! what the product needs: a report every period, the status with a will, the
//! settings when they change, and commands on `set/+`. A report is sent once,
//! at QoS 0: the next one is a period away, and the log keeps the alarms.

use core::fmt;
use core::num::NonZero;

use ch17_lab_model::LabState;
use ch18_wifi::link::{self, LINK, Network, millis};
use ch18_wifi::settings::TIME_SERVER;
use ch18_wifi::time;
use ch18_wifi_logic::WallClock;
use ch19_protocols_logic::{Report, Settings as SettingsJson, Topic, Topics};
use embassy_executor::Spawner;
use embassy_futures::select::{Either4, select4};
use embassy_net::dns::DnsQueryType;
use embassy_net::tcp::TcpSocket;
use embassy_net::{Stack, StackResources};
use embassy_sync::once_lock::OnceLock;
use embassy_time::{Duration, Instant, Ticker, Timer, with_timeout};
use embedded_io_async::ErrorKind;
use esp_hal::peripherals::WIFI;
use esp_hal::rng::Rng;
use esp_println::println;
use esp_radio::wifi::{Interface, WifiController};
use rust_mqtt::Bytes;
use rust_mqtt::buffer::AllocBuffer;
use rust_mqtt::client::event::Event;
use rust_mqtt::client::options::{
    ConnectOptions, PublicationOptions, SubscriptionOptions, TopicReference,
    WillOptions,
};
use rust_mqtt::client::{Client, MqttError};
use rust_mqtt::config::KeepAlive;
use rust_mqtt::types::{MqttBinary, MqttString, ReasonCode, TopicFilter, TopicName};
use static_cell::StaticCell;

use crate::links::{COMMANDS, REPORTS, SETTINGS};
use crate::page;
use crate::settings::{BROKER, DEVICE, MQTT_PORT};

/// The broker may hear nothing for this long; the device pings at half of it.
const KEEP_ALIVE: NonZero<u16> = NonZero::new(10).expect("not zero");

/// rust-mqtt's client with Chapter 19's limits.
type Mqtt<'c, N> = Client<'c, 'c, N, AllocBuffer, 1, 1, 1, 0, 1, 0, 0>;

// ANCHOR: start
/// Starts the radio, the IP stack and the connection task, which keeps the
/// station on the lab's network; returns the stack for the other tasks.
pub fn start(spawner: Spawner, wifi: WIFI<'static>) -> Option<Stack<'static>> {
    let controller = match WifiController::new(wifi, Default::default()) {
        Ok(controller) => controller,
        Err(error) => {
            println!("link: the radio did not start: {error:?}");
            return None;
        }
    };
    // DHCP, DNS, SNTP, MQTT, the updater, and the page's connections.
    static RESOURCES: StaticCell<StackResources<{ 5 + page::WEB_TASKS }>> =
        StaticCell::new();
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
    Some(stack)
}
// ANCHOR_END: start

/// The wall clock, once SNTP has set it: the MQTT task sets it, the page's
/// live view reads it.
pub static CLOCK: OnceLock<WallClock> = OnceLock::new();

/// Why a session with the broker ended.
#[derive(Debug)]
enum Ended {
    Network(ErrorKind),
    Broker(ReasonCode),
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

impl<const N: usize> From<MqttError<'_, N>> for Ended {
    fn from(error: MqttError<'_, N>) -> Self {
        match error {
            MqttError::Network(kind) => Self::Network(kind),
            MqttError::Disconnect { reason, .. } => Self::Broker(reason),
            _ => Self::Protocol,
        }
    }
}

/// A topic name from one of `Topics`'s, which are valid by construction.
fn name(topic: &Topic) -> TopicName<'_> {
    let string = MqttString::from_str(topic).expect("a topic is short UTF-8");
    TopicName::new(string).expect("a topic without wildcards")
}

/// A retained message on `topic`, at QoS 0.
fn retained(topic: TopicName<'_>) -> PublicationOptions<'_> {
    PublicationOptions::new(TopicReference::Name(topic)).retain()
}

// ANCHOR: mqtt
/// Sets the clock once the link is up, then keeps a session with the broker,
/// connecting again after every failure. `initial` is the settings to
/// announce until the lab task sends others.
#[embassy_executor::task]
pub async fn mqtt(stack: Stack<'static>, initial: LabState) {
    let mut link = LINK.receiver().expect("a free receiver");
    let clock = loop {
        link.get_and(|state| state.is_online()).await;
        match time::sync(stack, TIME_SERVER).await {
            Ok(clock) => break clock,
            Err(error) => {
                println!("time: {error}");
                Timer::after(Duration::from_secs(2)).await;
            }
        }
    };
    println!("time: set at {} ms", millis());
    let _ = CLOCK.init(clock);
    let (mut rx, mut tx) = ([0; 1024], [0; 1024]);
    let mut settings = SettingsJson::from(&initial);
    // Whether the last lookup found no address, so that a name the network's
    // DNS does not know is reported once rather than every two seconds.
    let mut unresolved = false;
    loop {
        link.get_and(|state| state.is_online()).await;
        let answer = stack.dns_query(BROKER, DnsQueryType::A).await;
        let Some(address) = answer.ok().and_then(|found| found.first().copied()) else {
            if !core::mem::replace(&mut unresolved, true) {
                println!("mqtt: {BROKER} has no address at {} ms", millis());
            }
            Timer::after(Duration::from_secs(2)).await;
            continue;
        };
        unresolved = false;
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        match with_timeout(Duration::from_secs(5), socket.connect((address, MQTT_PORT)))
            .await
        {
            Ok(Ok(())) => {}
            _ => {
                println!("mqtt: {BROKER}:{MQTT_PORT} unreachable at {} ms", millis());
                Timer::after(Duration::from_secs(5)).await;
                continue;
            }
        }
        socket.set_timeout(Some(Duration::from_secs(15)));
        if let Err(error) = session(&mut socket, clock, &mut settings).await {
            println!("mqtt: connection lost at {} ms: {error}", millis());
            // Silence, not a refusal: the radio may still think it is joined
            // to a router that has gone (Chapter 18).
            if let Ended::Network(ErrorKind::TimedOut) = error {
                link::report_unreachable();
            }
        }
        socket.abort();
        let _ = with_timeout(Duration::from_secs(1), socket.flush()).await;
        drop(socket);
        Timer::after(Duration::from_secs(1)).await;
    }
}
// ANCHOR_END: mqtt

// ANCHOR: session
/// One session over `socket`, until the connection fails. `settings` keeps
/// the last settings the lab task sent, to announce on each connection.
async fn session(
    socket: &mut TcpSocket<'_>,
    clock: WallClock,
    settings: &mut SettingsJson,
) -> Result<(), Ended> {
    let topics = Topics::new(DEVICE);
    let (status, readings) = (topics.status(), topics.readings());
    let (settings_topic, commands) = (topics.settings(), topics.commands());
    let mut buffer = AllocBuffer;
    let mut client: Mqtt<'_, _> = Client::new(&mut buffer);
    let offline = MqttBinary::from_slice(b"offline").expect("short");
    let will = WillOptions::new(name(&status), offline).retain();
    let options = ConnectOptions::new()
        .keep_alive(KeepAlive::Seconds(KEEP_ALIVE))
        .clean_start()
        .will(will);
    let id = MqttString::from_str(DEVICE).expect("a short name");
    client.connect(socket, &options, Some(id)).await?;
    println!("mqtt: connected to {BROKER} at {} ms", millis());
    client
        .publish(&retained(name(&status)), Bytes::from("online"))
        .await?;
    if let Some(json) = json(settings) {
        client
            .publish(&retained(name(&settings_topic)), Bytes::from(json.as_str()))
            .await?;
    }
    let filter = TopicFilter::new(MqttString::from_str(&commands).expect("short"))
        .expect("a valid filter");
    client
        .subscribe(filter, &SubscriptionOptions::new())
        .await?;

    let report_options = PublicationOptions::new(TopicReference::Name(name(&readings)));
    let mut ping = Ticker::every(Duration::from_secs(u64::from(KEEP_ALIVE.get()) / 2));
    loop {
        match select4(
            client.poll_header(),
            REPORTS.receive(),
            SETTINGS.wait(),
            ping.next(),
        )
        .await
        {
            Either4::First(header) => match client.poll_body(header?).await? {
                Event::Publish(message) => {
                    if let TopicReference::Name(topic)
                    | TopicReference::Mapping(topic, _) = &message.topic
                    {
                        let topic = topic.as_ref().as_str();
                        match topics.command(topic, message.message.as_bytes()) {
                            Ok(command) => COMMANDS.send(command).await,
                            Err(error) => println!("mqtt: {topic}: {error}"),
                        }
                    }
                }
                Event::Suback(_) => println!("mqtt: subscribed to {commands}"),
                _ => {}
            },
            Either4::Second(values) => {
                let uptime = Instant::now().as_micros();
                let report = Report::new(clock.at(uptime), &values);
                let json: heapless::String<160> =
                    serde_json_core::to_string(&report).map_err(|_| Ended::Protocol)?;
                client
                    .publish(&report_options, Bytes::from(json.as_str()))
                    .await?;
            }
            Either4::Third(state) => {
                let changed = SettingsJson::from(&state);
                if let Some(json) = json(&changed) {
                    client
                        .publish(
                            &retained(name(&settings_topic)),
                            Bytes::from(json.as_str()),
                        )
                        .await?;
                }
                *settings = changed;
            }
            Either4::Fourth(()) => client.ping().await?,
        }
    }
}
// ANCHOR_END: session

/// The settings as JSON.
fn json(settings: &SettingsJson) -> Option<heapless::String<64>> {
    serde_json_core::to_string(settings).ok()
}
