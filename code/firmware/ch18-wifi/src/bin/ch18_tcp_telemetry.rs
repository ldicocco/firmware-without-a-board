// harness: emulate exit-on="telemetry: done" max-seconds=60 args="--wifi ssid=lab,psk=lab-pass-2026 --net none,epoch=1796083200"
//! The Lab Monitor's telemetry: a reading of the simulated lab every second,
//! one line of text per reading over TCP to a collector, the time from SNTP,
//! and a backlog of readings for while the collector or the network is away.

#![no_std]
#![no_main]

extern crate alloc;

use core::cell::RefCell;
use core::convert::Infallible;
use core::fmt::Write as _;
use core::net::SocketAddrV4;
use core::sync::atomic::{AtomicU32, Ordering};

use embassy_executor::Spawner;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_net::tcp::{self, ConnectError, TcpReader, TcpSocket, TcpWriter};
use embassy_net::{IpEndpoint, Stack, StackResources};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Receiver;
use embassy_time::{Duration, Instant, Ticker, Timer, with_timeout};
use embedded_io_async::Write;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::{print, println};
use esp_radio::wifi::{Interface, WifiController};
use static_cell::StaticCell;

use ch17_lab_model::{Lab, Minute};
use ch18_wifi::link::{self, LINK, Network, millis};
use ch18_wifi::{settings, time};
use ch18_wifi_logic::{Backlog, Line, LinkState, Reading, WallClock};

esp_bootloader_esp_idf::esp_app_desc!();

/// How many readings the run takes, one a second.
const READINGS: u32 = 20;

/// How long a connection to the collector may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The pause after a connection ends, before the next.
const RECONNECT_PAUSE: Duration = Duration::from_secs(1);

// ANCHOR: shared
/// The readings not sent yet. The sampler pushes, the sender takes from the
/// front; the lock is held only while a reading goes in or comes out.
static WAITING: Mutex<CriticalSectionRawMutex, RefCell<Backlog<16>>> =
    Mutex::new(RefCell::new(Backlog::new()));
/// Wakes the sender when a reading arrives.
static NEW_READING: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The sampler has taken its last reading.
static SAMPLED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Readings the collector acknowledged.
static SENT: AtomicU32 = AtomicU32::new(0);
// ANCHOR_END: shared

// ANCHOR: sampler
/// Samples the simulated lab once a second, from 08:55 of its clock, whether
/// or not there is a network.
#[embassy_executor::task]
async fn sampler() {
    let mut lab = Lab::new(18);
    let mut minute = Minute(55);
    let mut ticker = Ticker::every(Duration::from_secs(1));
    for _ in 0..READINGS {
        ticker.next().await;
        let reading = Reading {
            uptime: Instant::now().as_micros(),
            values: lab.sample(minute),
        };
        minute = minute.next();
        WAITING.lock(|waiting| waiting.borrow_mut().push(reading));
        NEW_READING.signal(());
    }
    SAMPLED.signal(());
}
// ANCHOR_END: sampler

type LinkReceiver = Receiver<'static, CriticalSectionRawMutex, LinkState, 4>;

/// Returns when the link is no longer up.
async fn offline(link: &mut LinkReceiver) {
    link.changed_and(|state| !state.is_online()).await;
}

// ANCHOR: send_waiting
/// Sends the waiting readings, oldest first, then waits for more. A reading
/// leaves the backlog once the collector's TCP has acknowledged it. Returns
/// only with an error.
async fn send_waiting(
    writer: &mut TcpWriter<'_>,
    clock: WallClock,
) -> Result<Infallible, tcp::Error> {
    loop {
        let oldest = WAITING.lock(|waiting| waiting.borrow().oldest().copied());
        let Some(reading) = oldest else {
            NEW_READING.wait().await;
            continue;
        };
        let mut line = heapless::String::<160>::new();
        write!(line, "{}", Line::new(clock, &reading)).expect("a line fits 160 bytes");
        writer.write_all(line.as_bytes()).await?;
        // Returns once no byte waits for an acknowledgment: because the collector
        // acknowledged them all, or because the connection died with some unsent.
        writer.flush().await?;
        if writer.send_queue() > 0 {
            return Err(tcp::Error::ConnectionReset);
        }
        WAITING.lock(|waiting| waiting.borrow_mut().sent());
        SENT.fetch_add(1, Ordering::Relaxed);
        print!("telemetry: sent {line}");
    }
}

/// Returns when the collector closes its end (a read gives 0 bytes) or the
/// connection fails. The collector sends nothing, so what is read is dropped.
async fn closed_by_peer(reader: &mut TcpReader<'_>) {
    let mut scratch = [0; 16];
    while let Ok(1..) = reader.read(&mut scratch).await {}
}
// ANCHOR_END: send_waiting

// ANCHOR: sender
/// Keeps one connection to the collector while the link is up, and sends.
async fn sender(stack: Stack<'static>, collector: IpEndpoint) {
    let mut link = LINK.receiver().expect("a free receiver");
    let mut clock = None;
    let (mut rx_buffer, mut tx_buffer) = ([0; 64], [0; 1024]);
    let mut refused = false;
    loop {
        link.get_and(|state| state.is_online()).await;
        let clock = match clock {
            Some(clock) => clock,
            None => match time::sync(stack, settings::TIME_SERVER).await {
                Ok(synced) => {
                    let now = synced.at(Instant::now().as_micros());
                    println!("telemetry: the time is {now}");
                    *clock.insert(synced)
                }
                Err(error) => {
                    println!("telemetry: no time yet: {error}");
                    Timer::after(Duration::from_secs(2)).await;
                    continue;
                }
            },
        };

        let mut socket = TcpSocket::new(stack, &mut rx_buffer, &mut tx_buffer);
        // A deadline of our own for connecting: smoltcp's timeout starts only
        // once the SYN is sent, which a radio that cannot send never does, and
        // embassy-net reports it as a reset, the same as a refusal.
        let connect = with_timeout(CONNECT_TIMEOUT, socket.connect(collector));
        match select(connect, offline(&mut link)).await {
            Either::First(Ok(Ok(()))) => {
                println!("telemetry: connected to {collector} at {} ms", millis());
                refused = false;
                // From now on, a connection that hears nothing for 5 s is dead.
                socket.set_timeout(Some(Duration::from_secs(5)));
            }
            Either::First(Ok(Err(ConnectError::ConnectionReset))) => {
                // Something answered: the network works, the collector is down.
                if !refused {
                    println!("telemetry: {collector} refused; readings wait");
                    refused = true;
                }
                Timer::after(Duration::from_secs(2)).await;
                continue;
            }
            Either::First(_) => {
                println!("telemetry: {collector} unreachable at {} ms", millis());
                link::report_unreachable();
                continue;
            }
            Either::Second(()) => continue,
        }
        let (mut reader, mut writer) = socket.split();
        match select3(
            send_waiting(&mut writer, clock),
            closed_by_peer(&mut reader),
            offline(&mut link),
        )
        .await
        {
            Either3::First(Err(error)) => {
                println!("telemetry: connection lost at {} ms: {error:?}", millis());
            }
            Either3::Second(()) => {
                println!("telemetry: the collector closed at {} ms", millis());
            }
            Either3::Third(()) => {
                println!("telemetry: network lost at {} ms", millis());
            }
        }
        socket.abort();
        // A collector that takes connections and closes them at once must not
        // see one a millisecond: pause before the next.
        Timer::after(RECONNECT_PAUSE).await;
    }
}
// ANCHOR_END: sender

/// Returns once the last reading is taken and sent, or 5 s after it is taken.
async fn finished() {
    SAMPLED.wait().await;
    let _ = with_timeout(Duration::from_secs(5), async {
        while !WAITING.lock(|waiting| waiting.borrow().is_empty()) {
            Timer::after(Duration::from_millis(100)).await;
        }
    })
    .await;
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
    // DHCP, DNS, SNTP's socket and the collector's.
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
    spawner.spawn(sampler().expect("one sampler"));

    let collector: SocketAddrV4 = settings::COLLECTOR.parse().expect("an IPv4 address");
    println!("telemetry: {READINGS} readings for {collector}");
    if let Either::Second(()) =
        select(sender(stack, collector.into()), finished()).await
    {
        let (waiting, dropped) = WAITING.lock(|waiting| {
            let waiting = waiting.borrow();
            (waiting.len(), waiting.dropped())
        });
        println!(
            "telemetry: {} sent, {waiting} waiting, {dropped} dropped; heap peak {} bytes",
            SENT.load(Ordering::Relaxed),
            esp_alloc::HEAP.stats().max_usage
        );
    }
    println!("telemetry: done");
}
// ANCHOR_END: main
