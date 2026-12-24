# Chapter 18 · Wi-Fi and embassy-net

Until now every program in this book has lived inside its own chip. It read sensors,
drew on a panel and printed to a console, and nothing outside the board knew it existed.
A Lab Monitor that only shows its values on the wall is useful. One that sends them to a
server, takes its time from the network and can be set up from a laptop is far more
useful, and it is what most people mean today when they say "a device". This chapter
connects the Lab Monitor to a network.

Two layers make that happen, and they are separate crates for a good reason. The radio
layer, esp-radio, starts Espressif's Wi-Fi driver, scans, joins an access point and
moves Ethernet frames in and out. The network layer, embassy-net on top of smoltcp,
knows nothing about radios: it takes frames from any driver and gives you DHCP, DNS,
and TCP and UDP sockets that you `await`, much as you would a tokio socket. The same
embassy-net code runs over Ethernet or a USB network adapter, and the split is what
lets this chapter test its logic without a radio and its firmware without a router.

The emulator makes this chapter unusual. esp32sim puts virtual access points on the air,
with a small network behind them: DHCP, DNS, SNTP, and a NAT that relays your
firmware's connections to your computer's network. You can capture every frame, open a
server on the device from a browser on your computer, keep a run off the internet so it
gives the same output every time, and, from a test, switch the router off and on again
at the exact millisecond you choose. That last one finds bugs that a desk with a real
router would show you once a month. What the emulator does not give you is radio
physics: signal strength, interference and range stay a board's problem, and the
chapter says where.

**In this chapter you will learn:**

- what esp-radio does, why it is the one driver in this book that needs a heap, and how
  to start it
- how to scan for networks and join one, and how to tell a wrong passphrase from a
  missing network
- how embassy-net's stack and runner fit into Embassy, and how DHCP, DNS and sockets
  work on it
- how to get the time with SNTP, written by hand in a crate you test on your computer
- how to send telemetry over TCP so that a lost network or a restarted server loses no
  reading, and how to prove it with a test
- how to run the network in esp32sim: access points, the NAT, `--hostfwd`, pcap
- how a device that knows no network opens one of its own for first-time setup

## What runs where

Every run in this chapter is emulated, in esp32sim 0.5.0, on the bare module
(`--board none`): the network is the emulator's, not a board's, so no board model is
needed.

| Program | ESP32-S3 | ESP32-S31 | What it shows |
| --- | --- | --- | --- |
| `ch18_scan_join` | yes | yes | starting the radio, a scan, joining, DHCP |
| `ch18_tcp_telemetry` | yes | yes | DNS, SNTP, TCP, a backlog, reconnecting |
| `ch18_setup_ap` | yes | yes | an access point, a DHCP server, a page |

Both chips run the same code. esp-radio wraps the same closed Wi-Fi libraries on both,
and esp32sim's models of the two Wi-Fi MACs are close enough that nothing in the
programs depends on the chip. Trial T5 (`code/firmware/trials/t5-wifi`) confirmed the
S3, where esp-radio had not been tried in esp32sim before.

Three crates hold the code:

- `ch18-wifi-logic` has no radio and no network in it: the link's states, the backoff
  between attempts, SNTP's packet format, the wall clock, the telemetry line and the
  backlog. It builds for the chips and runs its tests on your computer.
- `ch18-wifi` is the firmware: a library with the connection task, SNTP over
  embassy-net and the build's settings, and the three programs.
- `lab-collector`, in `code/host/`, is a small TCP server for your computer that prints
  what the Lab Monitor sends.

## Two layers: the radio and the stack

On a laptop you never see the line between the Wi-Fi driver and the TCP/IP stack: the
operating system joins the network, and a program opens a socket. In firmware, `main`
does the operating system's job and wires the layers together itself. Here they are,
from your tasks at the top to the radio at the bottom:

![The layers of Chapter 18's firmware. At the top, your tasks: the connection task controls esp-radio's WifiController (scan, connect, events) and waits for the stack's configuration; the sender, the clock and the setup page use embassy-net's Stack, with its sockets, DHCP client and DNS. The Stack exchanges work with the Runner, which runs forever in its own task and moves Ethernet frames to and from esp-radio's Interface, embassy-net-driver's Driver. The Interface and the WifiController talk to Espressif's closed Wi-Fi libraries (net80211, pp, phy, wpa_supplicant), which call back into esp-radio's OS adapter (tasks on esp-rtos, queues, timers, the heap) and exchange 802.11 frames with the Wi-Fi MAC and the radio; in esp32sim, a MAC model and the virtual air.](../images/ch18-layers.svg)

The bottom of the picture is not Rust. Espressif ships the Wi-Fi driver as closed
libraries, static archives named `libnet80211.a`, `libpp.a`, `libphy.a`,
`libwpa_supplicant.a` and a dozen more, the same ones ESP-IDF links. They handle
everything that is 802.11: the management frames of scanning and joining, WPA2's
handshake and keys, the radio's calibration and its timing. esp-radio links them from
crates named `esp-wifi-sys-esp32s3` and `esp-wifi-sys-esp32s31`, and wraps them in a
Rust API.

The libraries were written for FreeRTOS. They create tasks, wait on queues and
semaphores, set timers and allocate memory, all through a table of functions that the
operating system provides. esp-radio provides that table, its *OS adapter*, on top of
esp-rtos: the libraries' tasks become esp-rtos threads, which is why the scheduler must
be started before the radio and why esp-rtos needs its `esp-radio` feature. And their
`malloc` becomes esp-alloc's heap.

That is why this chapter has a heap even though Chapter 8 kept the book static first.
The libraries allocate their receive buffers (ten static ones of about 1.6 KB each, by
default), their queues and their state when the radio starts, and more while it runs,
and nothing in Rust can change how a closed library asks for memory. Without a heap,
starting the radio fails at once:

```text
scan_join: the radio did not start: OutOfMemory
```

That is `ch18_scan_join` with its two `heap_allocator!` lines removed, on the S31.
With them, the programs give esp-alloc 96 KiB in two regions. The first 64 KiB is RAM
that the second-stage bootloader used and that is free once the application runs
(`#[esp_hal::ram(reclaimed)]`); the other 32 KiB is ordinary RAM:

```rust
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
    esp_rtos::start(timg0.timer0);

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
```

The radio takes about 50 KB of the heap when it starts (49,048 bytes on the S3, 52,264
on the S31), and peaks at 54 to 56 KB while joining. The rest of each program,
embassy-net included, allocates nothing: its sockets' buffers are arrays the caller
owns, as you will see.

`WifiController::new` takes the `WIFI` peripheral and a `ControllerConfig`, whose
defaults set the buffer counts above, and returns the controller. Creating it starts
the driver: 36 ms after boot on the S3, 29 ms on the S31, the radio is on. Nothing is
joined yet.

The network crates are pinned in the workspace, next to the others:

```toml
# The network (Chapters 18 and 19). esp-radio wraps Espressif's closed Wi-Fi
# libraries; it is a release candidate, so 1.0.0-rc.0 is pinned exactly. embassy-net
# is the TCP/IP stack on smoltcp, with only the protocols the book uses.
esp-radio = { version = "=1.0.0-rc.0", features = ["wifi"] }
embassy-net = { version = "0.9.1", features = [
    "medium-ethernet",
    "proto-ipv4",
    "dhcpv4",
    "dns",
    "tcp",
    "udp",
] }
embedded-io-async = "0.7.0"
# A DHCP server for the setup access point (Chapter 18), which embassy-net does
# not have: edge-dhcp, on embassy-net through edge-nal-embassy.
edge-dhcp = "0.8.1"
edge-nal = "0.7.0"
edge-nal-embassy = { version = "0.9.1", default-features = false, features = [
    "proto-ipv4",
    "medium-ethernet",
    "udp",
] }
```

embassy-net builds only the protocols its features name. Each one costs flash and RAM,
so this list is what the chapter uses: Ethernet framing (esp-radio's interfaces carry
Ethernet frames, not raw 802.11), IPv4, the DHCP client, DNS, TCP and UDP. The
`ch18-wifi` crate adds esp-radio's chip feature to its `s3` and `s31` features, as
every other esp crate in the book does.

> [!NOTE]
> **Changed in esp-hal 1.x:** older tutorials use a crate named `esp-wifi`, an
> `EspWifiController` and an explicit `esp_wifi::init` that takes a timer and the RNG.
> The crate is esp-radio now: the scheduler comes from esp-rtos, and
> `WifiController::new` takes only the peripheral and a configuration. esp-radio is a
> release candidate, so the book pins it exactly, `=1.0.0-rc.0`, the release that goes
> with esp-hal 1.3. Since that release the default country is world safe mode (`"01"`),
> which refuses an access point on channel 12 or 13; the book's uses channel 6.
> Appendix C maps the old names.

## Scanning

A scan asks the radio to listen on each channel in turn, sending probe requests and
collecting the beacons and probe responses that come back. `scan_async` returns them
all at once, as a `Vec` of `AccessPointInfo`: the network's name (its SSID), its
channel, its signal strength in dBm and its security.

```rust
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
```

The signal strength is negative, and closer to zero is stronger, so the list is sorted
by `Reverse(ap.signal_strength)` to put the strongest first. A scan that fails gives an
empty list (`unwrap_or_default`): for this program, hearing nothing and failing to
listen come to the same thing.

The program's harness line gives esp32sim two access points that can be joined,
`--wifi ssid=lab,psk=lab-pass-2026 --wifi ssid=guest`, and two networks that a scan
lists but nobody can join, with `--wifi-nearby`: `Workshop` on channel 11 at -67 dBm
and `Office-2F` on channel 1 at -81 dBm. On the S3:

```text
scan_join: radio on after 36 ms, heap 49048 bytes
scan_join: scan done after 538 ms, 4 heard
  lab          channel  6   -40 dBm  WPA2
  guest        channel  6   -40 dBm  open
  Workshop     channel 11   -67 dBm  WPA2
  Office-2F    channel  1   -81 dBm  WPA2
```

The two access points sit on channel 6 at -40 dBm because their specs name no channel
and no strength; a spec such as `ssid=lab,chan=11,rssi=-60` changes both.

> [!NOTE]
> **S31:** the S31's scan lists the same four networks since esp32sim's pull request
> #484, which is in release 0.5.0, the one the book pins. Before it, the S31's machine
> did not pass the nearby networks to its Wi-Fi model, so its scan listed only `lab`
> and `guest`: one of the emulator gaps Trial T5 recorded, and one the book closed
> upstream.

## Joining a network

The settings come from the build, so the same firmware joins `lab` in the emulator and
your workshop's network on a board, without a change in the code. Each setting is an
environment variable read by `option_env!` when the firmware is built, with a default
that matches the book's runs:

```rust
/// What the firmware is built with. Each can be set from the environment of the
/// build, `LAB_SSID=workshop tools/fw.py ...`; the defaults match the book's
/// emulated runs.
pub mod settings {
    /// Unwraps an `option_env!` in a constant, falling back to `default`.
    macro_rules! or_default {
        ($value:expr, $default:literal) => {
            match $value {
                Some(value) => value,
                None => $default,
            }
        };
    }

    /// The network to join.
    pub const SSID: &str = or_default!(option_env!("LAB_SSID"), "lab");
    /// Its WPA2 passphrase; empty for an open network.
    pub const PASSPHRASE: &str =
        or_default!(option_env!("LAB_PASSPHRASE"), "lab-pass-2026");
    /// Where telemetry goes. In the emulator, 127.0.0.1 is your computer: the
    /// NAT dials what the firmware dials. On a real network, use the computer's
    /// address on that network.
    pub const COLLECTOR: &str =
        or_default!(option_env!("LAB_COLLECTOR"), "127.0.0.1:7878");
    /// The SNTP server, by name.
    pub const TIME_SERVER: &str =
        or_default!(option_env!("LAB_TIME_SERVER"), "pool.ntp.org");
}
```

`LAB_SSID=workshop LAB_PASSPHRASE=... tools/fw.py s3 run -p ch18-wifi --bin
ch18_scan_join` builds for another network. Chapter 21 keeps settings in flash, and
its Exercise 2 adds the network's name and passphrase to them, where a setup page like
the one at the end of this chapter can write them.

A station's configuration is a `StationConfig`, made with builder methods, inside
`Config::Station`. The SSID and the passphrase have limits that the types check: an
SSID is at most 32 bytes, and a WPA2 passphrase has 8 to 63 characters. Both
conversions use `try_into` and can fail, so building the configuration returns a
`Result`:

```rust
/// The station's configuration for `network`. Fails for an SSID longer than 32
/// bytes or a passphrase outside 8 to 63 characters.
fn station(network: &Network) -> Result<Config, WifiError> {
    let authentication = if network.passphrase.is_empty() {
        AuthenticationMethodConfig::Open
    } else {
        AuthenticationMethodConfig::Wpa2Personal(network.passphrase.try_into()?)
    };
    let station = StationConfig::default()
        .with_ssid(network.ssid.try_into()?)
        .with_authentication(authentication);
    Ok(Config::Station(station))
}
```

Joining is then two calls. `set_config` hands the configuration to the driver, and
`connect_async` returns once the station has found the access point, authenticated,
associated and finished WPA2's four-way handshake, which proves to both sides that
they know the same passphrase:

```rust
/// Joins `network`: returns once the station is associated and the four-way
/// handshake is done, or with the reason it was not.
pub async fn join(
    controller: &mut WifiController<'static>,
    network: &Network,
) -> Result<ConnectedInfo, JoinError> {
    controller
        .set_config(&station(network).map_err(|_| JoinError::NotFound)?)
        .map_err(|_| JoinError::NotFound)?;
    match controller.connect_async().await {
        Ok(info) => Ok(info),
        Err(ConnectionError::Failed(info)) => {
            println!("link: joining {} failed: {:?}", network.ssid, info.reason);
            Err(join_error(info.reason))
        }
        Err(error) => {
            println!("link: joining {} failed: {error:?}", network.ssid);
            Err(JoinError::NotFound)
        }
    }
}

/// What the driver's reason means for the person setting the device up. The
/// handshake fails when the passphrase is wrong: the access point cannot check
/// our second message and never sends its third.
fn join_error(reason: DisconnectReason) -> JoinError {
    match reason {
        DisconnectReason::FourWayHandshakeTimeout
        | DisconnectReason::HandshakeTimeout
        | DisconnectReason::AuthenticationFailed
        | DisconnectReason::MicFailure
        | DisconnectReason::_802_1xAuthenticationFailed => JoinError::WrongPassphrase,
        _ => JoinError::NotFound,
    }
}
```

When joining fails, the driver says why with a `DisconnectReason`, an enum of about
sixty values taken from 802.11 and from Espressif's own codes. Most of them matter to
a radio engineer and none to the person setting up a Lab Monitor, who needs to know
one thing: is the network not there, or did it turn the passphrase down? `join_error`
answers that, mapping the reasons that come from a failed handshake to
`WrongPassphrase` and everything else to `NotFound`. The handshake is where a wrong
passphrase shows: the access point cannot verify the station's second message, so it
never sends the third, and the station gives up waiting.

The two answers are a `JoinError` from the logic crate, with a `Display` written for a
person:

```rust
/// Why joining failed, in the terms a person can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinError {
    /// No access point of that name answered.
    NotFound,
    /// The access point turned the passphrase down.
    WrongPassphrase,
    /// Joined, but DHCP gave no address in time.
    NoAddress,
}

impl fmt::Display for JoinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            JoinError::NotFound => "the network was not found",
            JoinError::WrongPassphrase => "the passphrase was refused",
            JoinError::NoAddress => "the network gave no address",
        })
    }
}

impl core::error::Error for JoinError {}
```

`ch18_scan_join` joins with `link::join` and prints the result:

```rust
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
```

With the right passphrase, the S3 has joined `lab` 1.6 seconds after boot:

```text
scan_join: joined lab on channel 6 after 1635 ms
```

Give the access point another passphrase, `--wifi ssid=lab,psk=not-the-passphrase`,
and the driver reports a handshake that timed out:

```text
scan_join: scan done after 518 ms, 1 heard
  lab          channel  6   -40 dBm  WPA2
link: joining lab failed: FourWayHandshakeTimeout
scan_join: lab: the passphrase was refused after 7642 ms
```

Name the access point `workshop` instead, and the driver finds no `lab`:

```text
scan_join: scan done after 518 ms, 1 heard
  workshop     channel  6   -40 dBm  WPA2
link: joining lab failed: NoAccessPointFound
scan_join: lab: the network was not found after 2200 ms
```

A refused passphrase takes seven seconds to report, a missing network about two: the
station waits through several rounds of the handshake before it gives up, as it
should, since a lost frame looks the same as a wrong passphrase for a while. Both runs
are an emulated test in `firmware-tests`, which boots the firmware with the access
point it describes and waits for the line:

```rust
#[test]
fn a_refused_passphrase_is_told_apart_from_a_missing_network() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch18-wifi", "ch18_scan_join")?;
        let air = Air::new().access_point("ssid=lab,psk=not-the-passphrase");
        let mut sim = Sim::builder(&firmware).air(air).boot()?;
        sim.run_until_console(
            "scan_join: lab: the passphrase was refused",
            Duration::from_secs(10),
        )?;

        let firmware = Firmware::build(chip, "ch18-wifi", "ch18_scan_join")?;
        let air = Air::new().access_point("ssid=workshop,psk=lab-pass-2026");
        let mut sim = Sim::builder(&firmware).air(air).boot()?;
        sim.run_until_console(
            "scan_join: lab: the network was not found",
            Duration::from_secs(10),
        )?;
    }
    Ok(())
}
```

`Air` is the harness's description of what the chip's radio hears, built from the same
specs as esp32sim's flags:

```rust
/// What the chip's radio can hear: access points, each a `--wifi` spec such as
/// `ssid=lab,psk=lab-pass-2026`; networks a scan lists but nobody can join, each a
/// `--wifi-nearby` spec; and the network behind the access points.
#[derive(Clone, Debug, Default)]
pub struct Air {
    access_points: Vec<String>,
    nearby: Vec<String>,
    network: Network,
    epoch_s: Option<u64>,
}

/// What is behind the access points.
#[derive(Clone, Debug, Default)]
pub enum Network {
    /// `--net none`: DHCP, DNS and SNTP answer, every other connection is refused.
    #[default]
    Offline,
    /// `--net nat`: connections leave through the host's sockets.
    Host,
    /// A [`Collector`] inside the test takes TCP connections to its port, at any
    /// address; DNS answers every name with the gateway and SNTP answers locally.
    Collector(Collector),
    /// A [`Lan`] inside the test: servers on their ports at any address, and
    /// clients that dial the firmware; DNS and SNTP as for a collector.
    Lan(Lan),
}

impl Air {
    pub fn new() -> Self {
        Self::default()
    }

    /// One more access point, as `--wifi` describes it.
    #[must_use]
    pub fn access_point(mut self, spec: &str) -> Self {
        self.access_points.push(spec.to_owned());
        self
    }

    /// A network a scan lists but nobody can join, as `--wifi-nearby` describes it.
    #[must_use]
    pub fn nearby(mut self, spec: &str) -> Self {
        self.nearby.push(spec.to_owned());
        self
    }

    #[must_use]
    pub fn network(mut self, network: Network) -> Self {
        self.network = network;
        self
    }

    /// The network's clock at power-on, in seconds since 1970, as `--net
    /// none,epoch=S` sets it: what SNTP answers, plus emulated time.
    #[must_use]
    pub fn epoch(mut self, seconds: u64) -> Self {
        self.epoch_s = Some(seconds);
        self
    }
}
```

> [!NOTE]
> **Emulator:** esp32sim turns a wrong passphrase away as hostapd, the access point
> software on most Linux routers, does: message 2 of the handshake does not verify, so
> the access point drops it and sends message 1 again every second. The station's
> driver gives up after a few rounds. The reason it reports is the one a real router
> causes, which is what lets `join_error` be tested here.

## embassy-net: the stack, the runner and DHCP

Joined, the station can send and receive frames, but it has no address yet. The rest
is the IP stack's work, and in embassy-net the stack is two values.

The `Runner` is the stack's engine. It moves frames between the driver and the
sockets, answers ARP, keeps the DHCP lease, resends lost TCP segments and fires
timeouts. That work has to happen all the time, not only when your code reads a
socket, so the runner gets a task of its own whose only job is to call `run()`
forever:

```rust
/// embassy-net's stack: answers ARP, keeps the DHCP lease, retransmits TCP
/// segments, moves frames between the driver and the sockets. It never returns.
#[embassy_executor::task]
pub async fn net_task(mut runner: Runner<'static, Interface>) -> ! {
    runner.run().await
}
```

The `Stack` is a handle on the same state: small, `Copy`, and passed to every task
that opens a socket or asks for an address. This is the shape you met in Chapter 6:
one task owns the work, the others hold a handle and wait. `embassy_net::new` makes
both:

```rust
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
```

It takes four things:

- **The driver.** `Interface::station()` is esp-radio's station interface, which
  implements embassy-net-driver's `Driver` trait: a way to borrow a received frame and
  a buffer to transmit into. The access point has its own, `Interface::access_point()`.
- **The configuration.** `Config::dhcpv4` asks for an address with DHCP;
  `Config::ipv4_static` gives a fixed one, as the setup access point does later.
- **The resources.** `StackResources<N>` holds the stack's socket table, with room for
  `N` sockets. It must outlive the stack, so it lives in a `StaticCell`.
- **A seed** for the stack's random numbers: TCP's initial sequence numbers, DHCP's
  transaction IDs, local port numbers. It comes from the chip's RNG, two 32-bit words
  joined into a `u64`.

Count `N` carefully, because the stack counts its own sockets in it. DHCP's client is
a socket. With the `dns` feature, the DNS client always is one too, whether or not you
query. Then come yours: one per TCP connection and one per UDP socket open at the same
time. `ch18_scan_join` opens none, so it needs two and has room for three. Too small a
table does not fail when the stack is made. It panics when a socket is added: the
setup access point first ran with two and stopped inside smoltcp, at
`socket_set.rs:83`, as soon as its page's socket was created.

With the runner spawned, `wait_config_up` returns once DHCP has given the stack an
address, and `config_v4` reads it. On the S3:

```text
scan_join: address 10.0.2.15/24 after 1635 ms
scan_join: gateway Some(10.0.2.2)
scan_join: DNS servers [10.0.2.3]
scan_join: heap 49876 bytes, peak 54544
scan_join: done
```

The address came in under a millisecond. esp32sim's DHCP server is inside the emulator
and answers at once; a router takes a few milliseconds, and a busy one longer, which is
why the program gives it ten seconds. A capture of the run (`--pcap`, later in the
chapter) holds the whole exchange: a DISCOVER, an OFFER, a REQUEST and the ACK, all
within one millisecond of emulated time.

The heap barely moved: from 49,048 bytes with the radio on to 49,876 with the network
up. embassy-net allocated nothing; the difference is the driver's own.

## Names, sockets and time

The Lab Monitor needs two things from the network before it can send a reading: the
address of the server that collects readings, and the time of day, so that each
reading says when it was taken. This section builds the second, because it uses the
three tools every network program uses: a name lookup, a UDP socket and a protocol
written by hand.

### Names

`stack.dns_query(name, DnsQueryType::A)` asks the DNS servers that DHCP named for the
IPv4 addresses of `name`, and returns them in a `heapless::Vec`. There is nothing more
to it, which is the point: a name in the firmware's settings is better than an
address, since a server can move.

### The time, by hand

The chip has no clock that knows the date. It counts microseconds since boot, which
is what `Instant::now()` returns, and nothing more. The network knows the time:
SNTP, the simple form of NTP, gets it in one UDP exchange of 48 bytes each way. The
book writes SNTP itself, in the logic crate, rather than taking a crate: it is short,
its arithmetic deserves tests, and it shows how a binary protocol is read in `no_std`
Rust.

The request is 48 bytes of zeros except the first, which says "version 4, a client":

```rust
/// A client's request: leap indicator 0, version 4, mode 3 (client), and
/// nothing else. A server copies nothing from it that we need.
pub const fn request() -> [u8; PACKET_LEN] {
    let mut packet = [0; PACKET_LEN];
    packet[0] = (4 << 3) | 3;
    packet
}
```

The answer is the same shape, filled in by the server. Four things in it matter: the
mode must be 4, a server's answer; a stratum of 0 is a "kiss-o'-death", the server
asking you to go away, with a four-letter reason in the reference ID; a leap indicator
of 3 means the server's own clock is not set; and the transmit timestamp, at byte 40,
is the time the server sent the answer. Each failure is a variant of `SntpError`:

```rust
/// Why an answer carries no time we can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SntpError {
    /// Fewer than 48 bytes.
    Short(usize),
    /// Not mode 4, a server's answer.
    NotAServer(u8),
    /// Stratum 0: a "kiss-o'-death", the server asking us to go away. Its
    /// four-letter code says why (`RATE`, `DENY`).
    Kiss([u8; 4]),
    /// The server says its own clock is not synchronized (leap indicator 3).
    Unsynchronized,
}

impl fmt::Display for SntpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SntpError::Short(len) => write!(f, "an answer of {len} bytes"),
            SntpError::NotAServer(mode) => {
                write!(f, "mode {mode}, not a server's answer")
            }
            SntpError::Kiss(code) => match core::str::from_utf8(code) {
                Ok(code) => write!(f, "the server sent the kiss code {code}"),
                Err(_) => write!(f, "the server sent a kiss code {code:?}"),
            },
            SntpError::Unsynchronized => f.write_str("the server's clock is not set"),
        }
    }
}

impl core::error::Error for SntpError {}
```

`parse` checks them in order and reads the time:

```rust
/// The server's transmit time from an answer.
pub fn parse(answer: &[u8]) -> Result<UnixTime, SntpError> {
    let Some(packet) = answer.first_chunk::<PACKET_LEN>() else {
        return Err(SntpError::Short(answer.len()));
    };
    // A 32-bit field of the packet, from its byte offset.
    let field =
        |at: usize| [packet[at], packet[at + 1], packet[at + 2], packet[at + 3]];
    let (leap, mode, stratum) = (packet[0] >> 6, packet[0] & 0b111, packet[1]);
    if mode != 4 {
        return Err(SntpError::NotAServer(mode));
    }
    if stratum == 0 {
        // The reference ID carries the kiss code.
        return Err(SntpError::Kiss(field(12)));
    }
    if leap == 3 {
        return Err(SntpError::Unsynchronized);
    }
    // The transmit timestamp: seconds since 1900, then a 32-bit fraction.
    let seconds = u32::from_be_bytes(field(40));
    let fraction = u32::from_be_bytes(field(44));
    Ok(UnixTime::from_micros(
        unix_seconds(seconds) * 1_000_000 + fraction_to_micros(fraction),
    ))
}

/// NTP's 32-bit seconds wrap on 7 February 2036. RFC 4330 reads a value with
/// the top bit clear as the next era, which keeps this right until 2104.
fn unix_seconds(ntp: u32) -> u64 {
    let since_1900 = if ntp & 0x8000_0000 == 0 {
        u64::from(ntp) + (1 << 32)
    } else {
        u64::from(ntp)
    };
    since_1900 - NTP_TO_UNIX
}
```

`first_chunk::<PACKET_LEN>()` turns a slice of any length into a reference to an array
of 48, or `None` if the slice is shorter. Every index after that is into a fixed-size
array, so none of them can be out of bounds, and the compiler can drop the checks. The
`field` closure reads one of the packet's 32-bit big-endian fields by its byte offset.

NTP counts seconds from 1 January 1900 in 32 bits, which overflows on 7 February
2036. A device sold today may well be running then, so `unix_seconds` treats a value
with the top bit clear as the next era, as RFC 4330 suggests: it works until 2104.
The fraction is 32 bits of a second, and `fraction_to_micros` scales it to
microseconds. The tests cover the era change, the answers `parse` refuses, the
date's `Display` around leap days (2000 has one, 2100 does not), and a property test
that no fraction reaches a whole second.

### A wall clock from uptime

The answer comes back a little after the server sent it. Half the round trip is the
best guess of how long it traveled, so the server's time belongs at the middle of the
exchange. `WallClock` keeps the result as one number, the wall time at boot, and adds
the uptime to it whenever a time is needed:

```rust
/// The time of day, kept as the difference between Unix time and the chip's
/// uptime (Embassy's `Instant`, in microseconds). One SNTP answer sets it; the
/// chip's own timer keeps it going between answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WallClock {
    /// Unix time at uptime zero, in microseconds.
    boot: u64,
}

impl WallClock {
    /// The clock an SNTP exchange sets: the request left at uptime `sent`, the
    /// answer `server` arrived at `received`. The server read its clock somewhere
    /// in between; the middle is the best guess, off by at most half the round
    /// trip.
    pub fn from_exchange(server: UnixTime, sent: u64, received: u64) -> Self {
        let middle = sent + received.saturating_sub(sent) / 2;
        Self {
            boot: server.as_micros().saturating_sub(middle),
        }
    }

    /// Unix time at uptime `uptime`.
    pub const fn at(self, uptime: u64) -> UnixTime {
        UnixTime::from_micros(self.boot + uptime)
    }
}
```

Keeping an offset, rather than setting a clock, means a reading can be stamped
from its uptime at any moment, including readings taken before the network was up:
the uptime is recorded when the reading is taken, and the wall time is worked out when
the reading is sent.

### UDP on embassy-net

`time::sync` puts it together over the network:

```rust
/// Asks `server` for the time, once. The socket and its buffers live on this
/// function's stack and go away with it: 48 bytes out, 48 back.
pub async fn sync(stack: Stack<'_>, server: &str) -> Result<WallClock, TimeError> {
    let address = stack
        .dns_query(server, DnsQueryType::A)
        .await?
        .first()
        .copied()
        .ok_or(TimeError::Dns(dns::Error::Failed))?;

    let mut rx_meta = [PacketMetadata::EMPTY; 1];
    let mut tx_meta = [PacketMetadata::EMPTY; 1];
    let mut rx_buffer = [0; sntp::PACKET_LEN];
    let mut tx_buffer = [0; sntp::PACKET_LEN];
    let mut socket = UdpSocket::new(
        stack,
        &mut rx_meta,
        &mut rx_buffer,
        &mut tx_meta,
        &mut tx_buffer,
    );
    // Port 0: embassy-net picks a free local port.
    socket.bind(0)?;

    let sent = Instant::now();
    socket
        .send_to(&sntp::request(), IpEndpoint::new(address, sntp::PORT))
        .await?;
    let mut answer = [0; sntp::PACKET_LEN];
    let (len, _from) = with_timeout(ANSWER_TIMEOUT, socket.recv_from(&mut answer))
        .await
        .map_err(|_| TimeError::NoAnswer)?
        .map_err(|_| TimeError::NoAnswer)?;
    let received = Instant::now();

    let server_time = sntp::parse(&answer[..len])?;
    Ok(WallClock::from_exchange(
        server_time,
        sent.as_micros(),
        received.as_micros(),
    ))
}
```

An embassy-net socket allocates nothing. Its buffers are arrays the caller owns, here
on the function's stack, and the socket borrows them for its lifetime: when `sync`
returns, the socket is closed and the memory is free. A UDP socket takes four: one for
received datagrams and one for datagrams to send, and a *metadata* array beside each,
with one entry per datagram the buffer can hold (its length and its peer). SNTP has
one datagram each way, so each metadata array holds one and each buffer 48 bytes.

`bind(0)` asks embassy-net for any free local port. `send_to` sends the request to
port 123 of the server, and `recv_from` waits for the answer, under a two-second
timeout: UDP promises nothing, and a datagram that is lost is simply never answered.
Each step's error converts into `TimeError` with `?`, through `From` implementations
in the same module, so the function reads as the protocol does.

> [!NOTE]
> **Emulator:** with `--net none,epoch=S`, esp32sim answers SNTP itself, for any
> server address, with `S` seconds since 1970 plus the emulated time, and resolves
> every name to its own resolver, 10.0.2.3. The book's runs use
> `epoch=1796083200`, midnight UTC on 1 December 2026, so their times are the same on
> every run. With `--net nat`, DNS and SNTP go to the real internet.

## Telemetry over TCP

The Lab Monitor sends one line of text per reading to a collector on your computer:

```text
2026-12-01T00:00:05Z temperature=22.39 humidity=43.76 pressure=1012.47 current=117.72
```

Text lines over TCP are about the simplest telemetry there is. They are readable with
any tool, and a short server on the computer can collect them. Chapter 19 moves the
same readings to MQTT; this chapter is about what every protocol over TCP must get
right first: not losing readings when the network does not cooperate.

The line is `Line`, a `Display` over a reading and the wall clock, in the logic crate.
Its values are Chapter 17's readings, in hundredths, written as decimals without
floating point.

### A backlog, and when a reading is sent

Readings come once a second whether or not the network is up. Those not sent yet wait
in a `Backlog`, a fixed-capacity queue on `heapless::Deque`:

```rust
/// The readings not yet sent, oldest first. When it is full, a new reading
/// pushes the oldest out: a monitor that was offline for a day sends the last
/// `N` readings, not the first.
pub struct Backlog<const N: usize> {
    waiting: Deque<Reading, N>,
    dropped: u32,
}

impl<const N: usize> Backlog<N> {
    pub const fn new() -> Self {
        Self {
            waiting: Deque::new(),
            dropped: 0,
        }
    }

    pub fn push(&mut self, reading: Reading) {
        if let Err(reading) = self.waiting.push_back(reading) {
            self.waiting.pop_front();
            self.dropped += 1;
            // There is room now: the front just left.
            let _ = self.waiting.push_back(reading);
        }
    }

    /// The oldest reading, which stays until [`Backlog::sent`] removes it.
    pub fn oldest(&self) -> Option<&Reading> {
        self.waiting.front()
    }

    /// The oldest reading went out.
    pub fn sent(&mut self) {
        self.waiting.pop_front();
    }

    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// How many readings were pushed out unsent.
    pub const fn dropped(&self) -> u32 {
        self.dropped
    }
}

impl<const N: usize> Default for Backlog<N> {
    fn default() -> Self {
        Self::new()
    }
}
```

When the backlog is full, the oldest reading goes, and `dropped` counts it. A Lab
Monitor that has been offline for an hour should send the last few minutes when it
comes back, not the first few, and it should say how many it lost.

The interesting part is `oldest` and `sent`, two calls where one `pop` would seem
enough. A reading leaves the backlog only once the collector has it. Until then it is
`oldest()`, the next to send, and if the connection breaks halfway through, the next
connection sends it again.

The program has three tasks around that backlog. The sampler takes a reading every
second from Chapter 17's simulated lab and pushes it:

```rust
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
```

```rust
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
```

The backlog is behind a blocking mutex, held only while a reading goes in or comes
out, never across an `await`. `NEW_READING` wakes the sender. A `Signal` keeps only
that something happened, not how often, which is all the sender needs: it looks at the
backlog when it wakes.

### Sending

`send_waiting` is the loop that sends:

```rust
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
```

`write_all` comes from embedded-io-async's `Write` trait, which embassy-net's sockets
implement. It returns once the line is in the socket's transmit buffer, which is not
the same as sent. `flush` waits until the buffer is empty, and smoltcp empties it only
when the other end's TCP acknowledges the bytes. So after `flush`, the collector's
computer has the line, and the reading can leave the backlog.

Except in one case, which the chapter's test found. embassy-net's `flush` also returns
`Ok` when the socket has *closed*, for example because its timeout expired, with the
bytes still in the buffer. Its code reads "data pending" as "bytes queued and the
socket not closed". A reading taken just after the network went away was flushed
"successfully" five seconds later, when the connection timed out, and was lost. Hence
the check after `flush`: if `send_queue()` is not zero, nothing acknowledged those
bytes, and the function returns an error instead.

The other half of a connection is noticing that the collector went away.
`closed_by_peer` reads from the socket until the read returns 0 bytes, which is how
TCP says "the other end closed". The collector sends nothing, so anything read is
dropped. The socket is split into a reader and a writer, so the two halves can wait
at the same time.

### Connecting, and what an error means

The sender keeps one connection to the collector while the link is up:

```rust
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
```

It waits for the link to be online (`LINK` is the connection task's `Watch`, next
section), sets the clock once, then opens a `TcpSocket`. A TCP socket's buffers are
the caller's too: 64 bytes to receive, since the collector sends nothing, and a
kilobyte to send, enough for several lines.

The answer to `connect` sorts into three cases, and each one means something
different:

- **Connected.** Only now does the socket get its timeout of five seconds: a
  connection that hears nothing back for five seconds is dead.
- **`ConnectionReset`.** Something answered with a reset: the network works, the
  collector is not running. The readings wait, the sender tries again in two seconds,
  and it says so only once.
- **Anything else**, including the deadline of `CONNECT_TIMEOUT`: nothing answered at
  all. The sender tells the connection task with `report_unreachable()`, and the next
  section shows why that is needed.

The deadline on `connect` is the program's, not smoltcp's, for two reasons found the
hard way. smoltcp's timeout starts only once a segment is sent, and a SYN that never
leaves the radio never starts it, so the connect would wait forever. And when smoltcp's
timeout does expire on a connection that never opened, embassy-net reports it as
`ConnectionReset`, the same error as a refusal, which would send the sender into the
"collector is down" case while the network was the problem.

Once connected, `select3` runs the sending, the watch for the collector's close and
the watch for the link at once, and whichever finishes first ends the connection.
`socket.abort()` drops it without the polite FIN exchange, and a pause of a second
keeps a collector that accepts and closes at once from being hit a thousand times a
second. An early version had no pause. Run against `nc`, which closes its end at once
when started with its input at end of file, it made 15,321 connections in 22 seconds.

### The program

`main` starts the radio and the stack, spawns the runner, the connection task and the
sampler, and runs the sender until the sampler has taken its twenty readings and the
backlog is empty, or five seconds have passed since:

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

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
```

The table has four sockets: DHCP, DNS, SNTP's UDP socket and the collector's TCP
socket. The UDP socket only exists during `time::sync`, but a table is sized for the
most sockets that are open at once.

Its harness run uses `--net none`, where every TCP connection is refused, so the run
shows the offline path:

```text
telemetry: 20 readings for 127.0.0.1:7878
link: online at 10.0.2.15 after 1135 ms
telemetry: the time is 2026-12-01T00:00:01Z
telemetry: 127.0.0.1:7878 refused; readings wait
telemetry: 0 sent, 16 waiting, 4 dropped; heap peak 51616 bytes
telemetry: done
```

Twenty readings, room for sixteen: the four oldest were dropped, and the sixteen
newest wait for a collector.

### A collector on your computer

`lab-collector` is that collector: a `TcpListener` that takes one connection at a time
and prints each line.

```rust
use std::io::{self, BufRead, BufReader};
use std::net::TcpListener;

fn main() -> io::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:7878".to_owned());
    let listener = TcpListener::bind(&address)?;
    println!("collector: listening on {address}");
    for stream in listener.incoming() {
        let stream = stream?;
        let peer = stream.peer_addr()?;
        println!("collector: {peer} connected");
        for line in BufReader::new(stream).lines() {
            match line {
                Ok(line) => println!("{line}"),
                Err(error) => {
                    println!("collector: {peer}: {error}");
                    break;
                }
            }
        }
        println!("collector: {peer} closed");
    }
    Ok(())
}
```

Start it in one terminal, and run the firmware with esp32sim's NAT in another:

```text
cargo run -p lab-collector
tools/fw.py s31 run -p ch18-wifi --bin ch18_tcp_telemetry -- \
    --wifi ssid=lab,psk=lab-pass-2026 --net nat --realtime \
    --exit-on "telemetry: done"
```

The run's first and last lines, on the S31, on 16 December 2026:

```text
telemetry: 20 readings for 127.0.0.1:7878
link: online at 10.0.2.15 after 969 ms
telemetry: the time is 2026-12-16T14:44:46Z
telemetry: connected to 127.0.0.1:7878 at 2176 ms
telemetry: sent 2026-12-16T14:44:45Z temperature=22.24 humidity=44.19 pressure=1012.50 current=118.34
telemetry: sent 2026-12-16T14:44:46Z temperature=22.27 humidity=43.96 pressure=1012.49 current=120.17
...
telemetry: sent 2026-12-16T14:45:04Z temperature=28.91 humidity=38.54 pressure=1012.26 current=131.02
telemetry: 20 sent, 0 waiting, 0 dropped; heap peak 55332 bytes
telemetry: done
```

and the collector's:

```text
collector: listening on 127.0.0.1:7878
collector: 127.0.0.1:63273 connected
2026-12-16T14:44:45Z temperature=22.24 humidity=44.19 pressure=1012.50 current=118.34
...
2026-12-16T14:45:04Z temperature=28.91 humidity=38.54 pressure=1012.26 current=131.02
collector: 127.0.0.1:63273 closed
```

The time came from pool.ntp.org this time, and your computer resolved its name. The
first reading, taken a second before the clock was set, still has its right time,
14:44:45, one second before "the time is". That is `WallClock` at work: the reading
kept its uptime, and the time was worked out when it was sent.

> [!NOTE]
> **Emulator:** the collector's address, 127.0.0.1, works only in the emulator.
> esp32sim's NAT opens a socket on your computer to whatever address the firmware
> dials, so 127.0.0.1 reaches your computer's loopback. On a real network it is the
> device's own loopback. QEMU's user networking maps the gateway, 10.0.2.2, to the
> host instead; esp32sim does not, and 10.0.2.2 reaches nothing. On a board, build
> with `LAB_COLLECTOR` set to your computer's address on the Wi-Fi network, and start
> the collector on `0.0.0.0:7878`.

## When the network goes away

A connected device lives with three kinds of trouble. The access point goes away: a
router restarts, or the device is carried out of range. The access point stays, but
nothing gets through it: an uplink is down, or the access point has forgotten the
station. And the server goes away while the network works. Each needs a different
answer, and firmware that treats them all as "reboot" spends its life rebooting.

### The link's state, for everyone

One task owns the controller and keeps the station on the network: the connection
task. The rest of the firmware does not need to know about radios. It needs to know
whether it can use the network, and it learns that from a state the connection task
publishes:

```rust
/// Where the station is on its way to the network. The connection task
/// publishes it; the display and the network's users wait on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkState {
    /// Not on a network: before the first attempt, or waiting to try again.
    #[default]
    Offline,
    /// Looking for the access point, associating, running the handshake.
    Joining,
    /// On the network, waiting for DHCP to give an address.
    NoAddress,
    /// An address: sockets work.
    Online([u8; 4]),
}

impl LinkState {
    pub const fn is_online(self) -> bool {
        matches!(self, LinkState::Online(_))
    }
}

impl fmt::Display for LinkState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkState::Offline => f.write_str("offline"),
            LinkState::Joining => f.write_str("joining"),
            LinkState::NoAddress => f.write_str("waiting for an address"),
            LinkState::Online([a, b, c, d]) => write!(f, "online at {a}.{b}.{c}.{d}"),
        }
    }
}
```

The state travels in a `Watch` from Chapter 6, which keeps the latest value and lets
up to four receivers wait for it to change:

```rust
/// The link's state, for every task that cares: the connection task sends, the
/// others wait for the state they need. Up to four receivers.
pub static LINK: Watch<CriticalSectionRawMutex, LinkState, 4> =
    Watch::new_with(LinkState::Offline);
```

A receiver has two ways to wait, and the sender uses both. `get_and(pred)` returns at
once if the current state already passes, which is how "wait until online" must
work, since the link may have come up before the sender looked. `changed_and(pred)`
waits for a *new* value that passes, which is how `offline` waits for the link to go
down while a connection is open: the state that was current when the connection
started does not count.

### The connection task

```rust
/// Keeps the station on `network`: joins, waits for an address, waits for the
/// network to go away or for a report that nothing gets through, and starts
/// again after a pause that grows with each failure. It owns the controller;
/// the rest of the firmware sees only [`LINK`].
#[embassy_executor::task]
pub async fn connection(
    mut controller: WifiController<'static>,
    stack: Stack<'static>,
    network: Network,
) -> ! {
    let link = LINK.sender();
    let mut backoff = Backoff::new(
        core::time::Duration::from_secs(1),
        core::time::Duration::from_secs(30),
    );
    loop {
        link.send(LinkState::Joining);
        let joined = match join(&mut controller, &network).await {
            Ok(_) => {
                link.send(LinkState::NoAddress);
                with_timeout(ADDRESS_TIMEOUT, stack.wait_config_up())
                    .await
                    .map_err(|_| JoinError::NoAddress)
            }
            Err(error) => Err(error),
        };
        match joined.map(|()| stack.config_v4()) {
            Ok(Some(config)) => {
                let address = config.address.address();
                println!("link: online at {address} after {} ms", millis());
                link.send(LinkState::Online(address.octets()));
                backoff.reset();
                UNREACHABLE.reset();
                match select(controller.wait_for_disconnect_async(), UNREACHABLE.wait())
                    .await
                {
                    Either::First(lost) => {
                        let reason = lost.map(|info| info.reason);
                        println!(
                            "link: lost the network at {} ms: {reason:?}",
                            millis()
                        );
                    }
                    Either::Second(()) => {
                        println!(
                            "link: nothing gets through at {} ms; leaving",
                            millis()
                        );
                        let _ = controller.disconnect_async().await;
                    }
                }
            }
            Ok(None) => println!("link: an address came and went"),
            Err(error) => {
                // Leave a half-finished attempt before waiting.
                let _ = controller.disconnect_async().await;
                link.send(LinkState::Offline);
                let wait = backoff.after(error);
                println!("link: {error}; next attempt in {} s", wait.as_secs());
                Timer::after(Duration::try_from(wait).unwrap_or(Duration::MAX)).await;
                continue;
            }
        }
        link.send(LinkState::Offline);
        Timer::after(Duration::from_secs(1)).await;
    }
}
```

Each pass of the loop joins, waits up to ten seconds for an address, and publishes
`Online`. Then it waits for one of two things: the driver's report that the station
lost the access point (`wait_for_disconnect_async`), or another task's report that
nothing gets through. Either way it goes back to the top and joins again.

When joining fails, it waits before the next attempt, longer after each failure:

```rust
/// How long to wait before the next attempt: the first delay after a first
/// failure, twice as long after each further one, never more than `max`. A
/// refused passphrase will not fix itself, so it waits the longest at once.
#[derive(Clone, Copy, Debug)]
pub struct Backoff {
    first: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    pub const fn new(first: Duration, max: Duration) -> Self {
        Self {
            first,
            max,
            next: first,
        }
    }

    /// The wait after `error`.
    pub fn after(&mut self, error: JoinError) -> Duration {
        if error == JoinError::WrongPassphrase {
            self.next = self.max;
        }
        let wait = self.next;
        self.next = self.next.saturating_mul(2).min(self.max);
        wait
    }

    /// A join worked: the next failure starts from the first delay again.
    pub fn reset(&mut self) {
        self.next = self.first;
    }
}
```

One second, then two, four, eight, sixteen, and thirty from then on. The doubling keeps
a device from hammering an access point that is not there, and a fleet of devices from
hammering one that has just come back. A refused passphrase goes straight to the
longest wait, since trying again in a second will not fix it. `Backoff` uses
`core::time::Duration`, not Embassy's, so its tests run on your computer, with a
property test that no wait is shorter than the first or longer than the cap.

### Up, but nothing gets through

The driver reports a lost access point when it stops hearing its beacons. It cannot
report that the access point still beacons but drops everything the station sends.
That is what the `UNREACHABLE` signal is for:

```rust
/// Set by a task whose connection timed out while the link was up: the radio
/// says it is on the network, but nothing gets through.
static UNREACHABLE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Tells the connection task that nothing gets through, so it leaves the
/// network and joins again. A refused connection is no reason: something
/// answered.
pub fn report_unreachable() {
    UNREACHABLE.signal(());
}
```

A task whose connection timed out while the link was up calls `report_unreachable()`,
and the connection task leaves the network and joins again, which gets a fresh
association and a fresh lease. A refused connection is no reason to: a reset came
back, so the network works.

## Putting it together: a router's bad afternoon

Testing this on a desk means pulling a router's plug at the right moment, again and
again. In the emulator it is two calls. `Sim::clear_air` takes every access point off
the air, and `Sim::set_air` puts them back, with a fresh network behind them, as a
router that was switched off and on:

```rust
/// Puts `air` around the chip now, in place of what was there: a fresh network
/// behind fresh access points, as a router that was switched back on.
pub fn set_air(&mut self, air: &Air) -> Result<(), SimError> {
    self.machine
        .set_air(Some(air.parts()?))
        .map_err(SimError::Setup)
}

/// Takes every access point off the air now, as a router that loses power:
/// what a joined station sends goes nowhere, and nothing comes back.
pub fn clear_air(&mut self) -> Result<(), SimError> {
    self.machine.set_air(None).map_err(SimError::Setup)
}
```

The test also needs a collector it can see into and restart, so the harness has one,
`Collector`, which plugs into esp32sim's NAT as a *transport*: where the NAT would
open a socket on your computer, it calls the collector instead, all inside the test's
process and in emulated time. It accepts connections to its port at any address,
keeps what each one sends, resolves every name to the gateway, and can close all its
connections at once, as a server that restarts. The test then plays a bad afternoon:

```rust
#[test]
fn telemetry_survives_a_lost_network_and_a_restarted_collector() -> Result<(), SimError>
{
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch18-wifi", "ch18_tcp_telemetry")?;
        let collector = Collector::new(7878);
        let air = Air::new()
            .access_point("ssid=lab,psk=lab-pass-2026")
            .network(Network::Collector(collector.clone()))
            .epoch(EPOCH);
        let mut sim = Sim::builder(&firmware).air(air.clone()).boot()?;

        sim.run_until_console("telemetry: connected", Duration::from_secs(5))?;
        // The router loses power at 5.5 s, between two readings, for four seconds.
        sim.run_for(Duration::from_millis(5500) - sim.now())?;
        sim.clear_air()?;
        sim.run_for(Duration::from_secs(4))?;
        sim.set_air(&air)?;
        let back =
            sim.run_until_console("telemetry: connected", Duration::from_secs(15))?;
        // The collector restarts a second later.
        sim.run_for(back + Duration::from_secs(1) - sim.now())?;
        collector.close_all();
        sim.run_until_console(
            "telemetry: the collector closed",
            Duration::from_secs(5),
        )?;
        sim.run_until_console("telemetry: done", Duration::from_secs(15))?;

        // The station never heard the router go: the sender saw nothing get through.
        let console = sim.program_lines();
        assert!(
            console
                .iter()
                .any(|line| line.starts_with("link: nothing gets through")),
            "{chip}: the link was left and joined again"
        );
        // Every reading arrived once, in order, over three connections.
        let lines = collector.lines();
        assert_eq!(lines.len(), 20, "{chip}: every reading arrived");
        let times: Vec<_> = lines
            .iter()
            .filter_map(|line| line.split(' ').next())
            .collect();
        assert!(
            times.is_sorted_by(|a, b| a < b),
            "{chip}: in time order, none twice"
        );
        assert_eq!(
            collector.connections(),
            3,
            "{chip}: before, after, restarted"
        );
    }
    Ok(())
}
```

The router loses power at 5.5 seconds, between two readings, for four seconds; the
collector restarts a second after the firmware is back. At the end, every reading must
have arrived, once each and in order, over three connections. The console of the run
on the S3 tells the story, with the `sent` lines left out:

```text
telemetry: 20 readings for 127.0.0.1:7878
link: online at 10.0.2.15 after 1135 ms
telemetry: the time is 2026-12-01T00:00:02Z
telemetry: connected to 127.0.0.1:7878 at 2137 ms
telemetry: connection lost at 11037 ms: ConnectionReset
telemetry: 127.0.0.1:7878 unreachable at 17037 ms
link: nothing gets through at 17037 ms; leaving
link: online at 10.0.2.15 after 18073 ms
telemetry: connected to 127.0.0.1:7878 at 18073 ms
telemetry: the collector closed at 19074 ms
telemetry: connected to 127.0.0.1:7878 at 20074 ms
telemetry: 20 sent, 0 waiting, 0 dropped; heap peak 51852 bytes
telemetry: done
```

Read it against the timeline. The reading of 00:00:06 was written a little after the
air went, and nothing acknowledged it. Five seconds later, at 11.0 s, smoltcp's
timeout closed the connection, and `send_waiting`'s check after `flush` turned that into
an error: without the check, this is where the reading was lost. The router had been
back since 9.5 s, but the station never noticed it had gone, and the access point
that came back did not know the station, so it dropped its frames. The next `connect`
got no answer; the program's deadline ended it at 17.0 s; the sender reported the
network unreachable; the connection task left and joined again, and at once the
readings waiting since 00:00:06 went out on a new connection. At 19.07 s the
collector restarted, the firmware saw the FIN, paused a second and reconnected. The
S31's run is the same within a few milliseconds.

Four of this chapter's bugs were found by this test, each one a reading lost or a
connection that never came back: a `flush` that returned `Ok` on a dead socket, a
smoltcp timeout reported as a refusal, a connect with no deadline, and a reading lost
in the NAT when the air was cut at the moment it was sent ("Data in flight" among the
pitfalls). None of them shows on a desk where the router never restarts.

> [!NOTE]
> **Emulator:** in esp32sim 0.5.0, a station whose access point leaves the air is never
> told. A real station's driver notices the missing beacons within a few seconds and
> reports `BeaconTimeout` (reason 200), and an access point that comes back answers a
> stranger's data with a deauthentication (reason 7), which the station reports too.
> esp32sim does neither yet; Trial T5 recorded both as gaps in the emulator. On a
> board, the connection task's `wait_for_disconnect_async` ends long before the
> sender's deadline, and the recovery is faster. The `UNREACHABLE` path is still worth
> having there: an access point whose uplink is down beacons happily and passes
> nothing.

## The network in the emulator

esp32sim's `--wifi ssid=lab,psk=lab-pass-2026` puts an access point on the air, and a
network behind it: your station gets 10.0.2.15, the gateway is 10.0.2.2 and the
resolver 10.0.2.3, the same addresses QEMU's user networking uses. Give `--wifi` up to
eight times for several access points; the station joins one at a time.

What is behind the access points is `--net`'s choice:

- **`--net nat`** (the default) relays the firmware's TCP and UDP through ordinary
  sockets on your computer, with no root rights and no virtual network device. Your
  computer resolves the names, and SNTP goes to the server the firmware names. Use it
  to talk to real servers, or to a program on your computer. With `station=A.B.C.D`,
  as in `--net nat,station=192.168.1.50`, the station leases that address in place of
  10.0.2.15, with the gateway and resolver on its /24.
- **`--net none,epoch=S`** keeps everything inside the emulator: DHCP and ARP answer,
  every name resolves to 10.0.2.3, SNTP answers with the time `S` plus the emulated
  time, and every TCP connection gets an immediate reset. Nothing depends on your
  computer's network or the time of day, so a run gives the same output every time.
  Every golden file in this chapter comes from such a run.

At the end of a run, esp32sim prints what happened on the air and on the network. The
S31's scan-and-join run, with its two access points and two nearby networks:

```text
[emu] wifi: 23 frames sent by the station, 102 received (0 dropped: no descriptor); AP 'lab': 14 beacons, 17 probe responses, 2 data frames from the station, state Associated; AP 'guest': 14 beacons, 17 probe responses, 0 data frames from the station, state Idle
[emu] net: 1 DHCP leases, 0 ARP replies, 0 DNS answers, 0 NTP answers, 0 TCP refused, 0 pings, 0 frames ignored
```

These lines are the first thing to read when a network program misbehaves. A station
that sent frames to no access point did not join; a lease of 0 means DHCP never
finished; `TCP refused` counts the resets of `--net none`. With `--net nat`, a third
line counts the NAT's connections and bytes.

For more, three tools:

- **`--pcap FILE`** writes every Ethernet frame the station sends and receives to a
  pcap file, with timestamps in emulated time, flushed frame by frame so you can read
  it while the run goes on. Wireshark or `tcpdump -r` opens it. It holds IP traffic,
  not 802.11 management frames: the DHCP exchange, ARP, DNS, TCP.
- **`--debug net`** and **`--debug wifi-frames`** print the network's and the air's
  events as they happen; `wifi-frames` shows each message of the handshake and
  whether it verified.
- **`--web PORT`** opens the browser page, whose Network panel lists the frames live,
  dissects them and downloads them as a pcap.

The other direction, a program on your computer opening a server on the device, is
`--hostfwd tcp:127.0.0.1:8080-:80`: esp32sim listens on your computer's port 8080 and
delivers each connection to the device's port 80, from the gateway's address. A
connection made before the firmware listens is reset, as with QEMU, so connect once
the firmware is ready, or retry. The next section uses it.

> [!NOTE]
> **Emulator:** the air carries frames, not radio waves. There is one station, no
> roaming, no power save, no 802.11n rates, and no WPA3 or protected management
> frames. Signal strength is whatever the access point's spec says, and never
> changes. Multicast and mDNS do not cross the NAT, so `name.local` does not resolve.
> ICMP echo is answered inside the emulator for any address, so a ping proves nothing
> about reachability: test with the connection you actually need. And the NAT
> acknowledges the firmware's TCP data as soon as it has it, before your computer's
> socket does, as QEMU's does: data in flight when the network is torn down is lost
> after it was acknowledged.

## Soft-AP mode for first-time setup

A Lab Monitor fresh out of its box knows no network, and it has no keyboard to be told
one. The usual answer is for the device to become an access point itself, for a few
minutes: you join its network from a laptop or a phone, open a page, type the real
network's name and passphrase, and the device stores them and joins. That is *soft-AP*
mode, and it takes three pieces: the access point, a DHCP server so that the laptop
gets an address, and a web server for the page.

### The access point

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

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
```

An `AccessPointConfig` names the network, its channel and its security, and
`Config::AccessPoint` makes the controller an access point. The stack runs on
`Interface::access_point()` this time, with a fixed address: the device *is* the
network, and nobody else can lease it one. Three sockets: the DHCP server's, the
page's and DNS's, which the `dns` feature adds whether or not it is used.

### A DHCP server

embassy-net has a DHCP client and no server. edge-dhcp is one, written against
edge-nal's network traits, which edge-nal-embassy implements on embassy-net's UDP
sockets:

```rust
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
```

The server binds port 67 on every address, leases up to four addresses from .50 up,
names the device as the gateway, and runs forever. Its time source is a closure
returning seconds since boot: leases expire by it.

To see the exchange from the server's side, the socket is wrapped. `Logged` implements
edge-nal's `UdpReceive` and `UdpSend` by passing every call through, and decodes each
reply on the way out:

```rust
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
```

That is the decorator pattern with traits: the server takes any type that implements
the traits, so a wrapper that adds logging needs no change in the server.

### The page

```rust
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
```

`serve` accepts one connection at a time on port 80, reads the request's head up to
the blank line that ends it, and answers with a fixed page. It is HTTP at its
smallest, enough to show the path works. Chapter 19 replaces it with picoserve, a form
and the settings.

### Joining it from your computer

esp32sim's `--wifi-sta ssid=LabMonitor-Setup,psk=lab-setup-2026` is a virtual laptop:
a station that joins the firmware's access point, runs the handshake and asks for a
lease. With `--hostfwd`, connections from your computer go through that station to the
device. Run it in real time, so that a browser or curl on your computer meets it at a
human pace:

```text
tools/fw.py s31 run -p ch18-wifi --bin ch18_setup_ap -- \
    --wifi-sta ssid=LabMonitor-Setup,psk=lab-setup-2026 \
    --hostfwd tcp:127.0.0.1:8080-:80 --realtime
```

and in another terminal, `curl -i http://127.0.0.1:8080/`:

```text
HTTP/1.1 200 OK
Content-Type: text/plain
Content-Length: 48
Connection: close

Lab Monitor setup
No network is configured yet.
```

The device's console, on the S31:

```text
setup: LabMonitor-Setup is on the air after 334 ms
setup: 02:53:54:41:00:01 joined after 399 ms
setup: offered 192.168.4.50 after 400 ms
setup: acknowledged 192.168.4.50 after 400 ms
setup: 192.168.4.50:50000 asked for "GET / HTTP/1.1"
```

The virtual station joined 65 ms after the access point came up, took the first
lease, and carried curl's request from its own address. On the S3 the same run takes
a little longer to start the access point, 498 ms, and the rest follows within
milliseconds. The harness run of the program stops at the ACK, which is what its
golden file checks.

`Config::AccessPointStation` runs both at once: the device's own network for setup,
and a station that joins the real one, which is how a setup page can list the networks
the device hears. Exercise 5 goes there.

## The Lab Monitor

This chapter gives the Lab Monitor its network layer, in the shape the later chapters
build on:

- the **connection task**, which owns the radio and keeps the station on the network,
  with a backoff and a way for other tasks to report that nothing gets through;
- the **`LINK` watch**, through which the rest of the firmware learns whether the
  network is up without knowing about radios (Chapter 25 turns it into the status
  color on the panel and the LEDs);
- the **wall clock** from SNTP, which the history chart's time axis needs;
- the **backlog** and the rule that a reading leaves it only when the other end has it.

The settings can move to flash with Chapter 21's (its Exercise 2), where a setup page
writes them. Chapter 19 replaces the text lines with MQTT. And the rule of the backlog
becomes stricter there: TCP's acknowledgment proves that the collector's computer has
the bytes, not that the collector stored them. A collector that crashes after the
acknowledgment loses them, and only an acknowledgment from the application, such as
MQTT's at quality of service 1, closes that gap.

## On a board

- **Signal and range.** A scan reports each access point's strength. As a rule of
  thumb, below about -75 dBm expect retries and slower joins, and below -85 dBm lost
  connections. Log the strength with each reconnect for a day, and the log tells you
  more about a placement than any datasheet.
- **Antennas.** A module's PCB antenna works as designed in free air. Inside a metal
  case, next to a panel's ground plane, or with a hand around it, it loses 10 dB or
  more. Test the device in its enclosure.
- **The real disconnect reasons.** On a board, a router that restarts gives
  `BeaconTimeout` within seconds, and the connection task's own wait ends before the
  sender's deadline. Watch the console for "lost the network" and compare the timing
  with this chapter's emulated run.
- **Routers that differ.** Some routers take seconds to answer DHCP; some refuse a
  station that rejoins too often; mesh systems move the station between access points
  with the same name. Leave the backoff in.
- **Power.** The radio dominates the current draw: tens of milliamps while
  connected and idle, hundreds while transmitting. Chapter 23 gives the datasheet's
  figures and shows how a node on a battery sleeps between readings.
- **The collector's address.** Build with `LAB_COLLECTOR=<your computer's
  address>:7878`, start `lab-collector` on `0.0.0.0:7878`, and check that your
  computer's firewall lets the connection in.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), built with a
> home router's network in `LAB_SSID` and `LAB_PASSPHRASE`, `ch18_scan_join` heard ten
> networks, joined after 1,662 ms, against 1,635 in esp32sim, and the router's DHCP gave
> it an address 284 ms later. `ch18_tcp_telemetry` joined as well, but kept the book's
> collector, 127.0.0.1:7878: on a board that is the board itself, so every reading was
> unreachable, and the program left the network and rejoined it about every six seconds,
> as this chapter's design intends, and ended with the emulated run's count: 0 sent, 16
> waiting, 4 dropped. Build it with your computer's address in `LAB_COLLECTOR`.
> `ch18_setup_ap` put its access point on the air after 850 ms (498 in esp32sim); no
> phone joined it. Signal strength over a day, antennas and routers that restart have
> not been tried yet.

## Common pitfalls

- **No heap, or too small a heap.** esp-radio's closed libraries allocate as the
  radio starts and while it runs. Without a heap, `WifiController::new` returns
  `OutOfMemory`; with too small a heap, joining or a busy network fails later. Give
  the radio 64 KiB or more and watch the peak.
- **Starting the radio before the scheduler.** esp-radio runs the libraries' tasks on
  esp-rtos. Call `esp_rtos::start` first.
- **Too few sockets in `StackResources`.** DHCP and DNS take one each, whether you use
  them or not. A table that is too small panics in smoltcp when a socket is added,
  not when the stack is made.
- **A runner nobody runs.** Without its task, the stack does nothing: no DHCP, no ARP,
  no retransmissions. `wait_config_up` waits forever.
- **Trusting `flush`.** embassy-net's `flush` returns `Ok` on a socket that closed with
  bytes unsent. Check `send_queue()` after it before you count anything as delivered.
- **Taking the transport's acknowledgment for the application's.** TCP's ACK says the
  other computer has the bytes. Only a reply from the application says it stored them.
- **Socket timeouts during `connect`.** smoltcp's timeout starts only once the SYN is
  sent, and embassy-net reports its expiry as `ConnectionReset`, like a refusal. Put
  your own deadline on `connect`, and set the socket's timeout once connected.
- **A link that is up but passes nothing.** The driver reports a lost access point,
  not a dead uplink. A connection that times out while the link is up is a reason to
  rejoin.
- **Reconnecting without a pause.** A server that accepts and closes at once turns a
  reconnect loop into a flood. Pause after every closed connection.
- **127.0.0.1 in the firmware.** It reaches your computer only through esp32sim's
  NAT. On a real network, use the computer's address.
- **Data in flight when the network goes.** esp32sim's NAT, like QEMU's, acknowledges
  TCP data before your computer's socket has it, so tearing the network down at that
  moment loses it after the acknowledgment. The chapter's test cuts the air between
  two readings for that reason. On a board, a router that restarts can do the same.
- **A ping that proves nothing.** esp32sim answers ICMP echo for any address. Test the
  connection you need.

## Summary

- esp-radio wraps Espressif's closed Wi-Fi libraries, which run as esp-rtos threads
  and allocate from esp-alloc's heap: start the scheduler, give the heap 64 KiB or
  more, then `WifiController::new`.
- A scan returns every access point heard, with its channel, strength and security.
  Joining is `set_config` with a `StationConfig`, then `connect_async`, which returns
  after the four-way handshake. A handshake that times out means a wrong passphrase;
  `NoAccessPointFound` a missing network.
- embassy-net is a `Stack` handle and a `Runner` that runs forever in its own task.
  `StackResources<N>` counts DHCP's and DNS's sockets too. Sockets borrow buffers you
  own, so the stack allocates nothing.
- SNTP is a 48-byte UDP exchange that a page of `no_std` Rust parses, with care for
  NTP's 2036 era. The wall clock is an offset from uptime, so readings taken before
  the clock was set still get their times.
- Telemetry that loses nothing keeps a backlog, removes a reading only when the other
  end has acknowledged it, checks that `flush` really flushed, and reconnects with a
  pause.
- One connection task owns the radio, publishes the link's state in a `Watch`, rejoins
  with a growing backoff, and also rejoins when other tasks report that nothing gets
  through.
- In the emulator, `--net none,epoch=S` makes network runs reproducible, `--net nat`
  reaches real servers, `--pcap` and `--debug net` show the traffic, and `--hostfwd`
  opens the device's servers from your computer. The harness's `Air`, `Collector`,
  `clear_air` and `set_air` turn a router's bad day into a test.
- Soft-AP setup is an access point, edge-dhcp's server and a page; `--wifi-sta` is the
  laptop that joins it.

## Exercises

1. **Telemetry over UDP.** Send each reading as one UDP datagram instead of a line
   over TCP, run the chapter's test against it, and count what is lost.
   *Hint:* a `UdpSocket` with `send_to`, as in `time::sync`, and no backlog: a
   datagram is sent or not. The harness's `Collector` refuses UDP; give it a
   `udp_open` that accepts its port and a `udp_send` that keeps each datagram, beside
   the TCP flows. Then explain which readings are missing and why no error in the
   firmware said so.

2. **Say what was dropped.** When the backlog has dropped readings, send a line that
   says how many before the next reading, so the collector knows about the gap.
   *Hint:* `Backlog::dropped` counts them; keep the count you last reported and send a
   `# dropped N` line from `send_waiting` when it grows. Test it with `--net none` for
   twenty seconds and then the collector: in a harness test, start with
   `collector.set_refusing(true)`, and take connections again later.

3. **Keep the clock honest.** Synchronize the clock again every ten minutes, and log
   how far it had drifted.
   *Hint:* `WallClock::from_exchange` gives a new clock; the drift is the difference
   between the two clocks' `at(now)`. In the emulator the drift is zero, since the
   network's clock is emulated time too; make the test meaningful with a `Collector`
   network whose SNTP you answer with a time that runs 0.1 % fast. That needs the
   transport to answer UDP, as in Exercise 1.

4. **Two networks.** Let the firmware know two networks, and join the first one a
   scan hears, so that a Lab Monitor moved from the lab to the workshop needs no setup.
   *Hint:* scan in the connection task before joining and pick the first `Network`
   whose SSID is in the list; a test gives `Air::new().access_point("ssid=workshop,
   psk=...")` and expects the second network. Keep `Backoff` per network, or decide
   why one is enough.

5. **A setup page that lists networks.** In the setup program, scan with the station
   side of `Config::AccessPointStation` and list the networks the device hears on the
   page, strongest first.
   *Hint:* start the controller with `Config::AccessPointStation(station,
   access_point)`, scan once before serving, and keep the list in a `heapless::Vec`.
   esp32sim gives a guest in AP+STA mode both `--wifi` access points and the
   `--wifi-sta` station at once (its `examples/wifi-apsta` does the same in C).
