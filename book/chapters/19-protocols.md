# Chapter 19 · Application Protocols: HTTP, MQTT, WebSockets and TLS

Chapter 18 gave the Lab Monitor sockets: it can open a TCP connection and send bytes.
Bytes are not yet a conversation. A broker expects MQTT packets, a browser expects HTTP,
and a server on the internet expects TLS before it will say anything at all. This
chapter puts the protocols on top of the sockets, one at a time, and asks the same
three questions of each: how much memory it costs, whether it needs the heap, and what
happens when the network goes away in the middle.

Most of these protocols are text or simple framing, and the hard part is not the
parsing but the shape of the program around it. A server has to serve a page while the
sensors keep sampling. An MQTT client has to keep its connection alive with pings while
it waits for the next reading, and must not lose a reading when the connection breaks.
A TLS handshake computes for a long time and starves every other task on its executor.
Embassy's tasks and channels from Chapters 5 and 6 carry all of this, and the chapter
ends with a cost that Chapter 22 will fix.

Everything runs in the emulator against real programs on your computer: a server that
hands the device its profile over HTTP and HTTPS, a broker that receives its telemetry,
and `curl` or a browser that opens its configuration page. For the tests, the harness of
Chapter 10 runs the same servers and clients inside the test, in emulated time, so that
a test can make a broker lose a message at the moment it chooses.

**In this chapter you will learn:**

- how to serialize data with serde in `no_std`: `postcard`, `serde-json-core`, and
  `serde_json` with `alloc`, and what each costs
- how to fetch a document over HTTP with reqwless
- how TLS 1.3 works on a microcontroller with embedded-tls: the certificate it trusts,
  random numbers, the time, memory, and the cost of the handshake
- how to serve a configuration page and a small JSON API from the device with picoserve
- how a WebSocket upgrades an HTTP connection, and how to test one against RFC 6455's
  own examples
- how MQTT works, and how to send telemetry to a broker with rust-mqtt so that no
  reading is lost
- how to choose a protocol for a device like the Lab Monitor

## What runs where

Every run in this chapter is emulated, in esp32sim 0.5.0, on the bare module
(`--board none`), as in Chapter 18.

| Program | ESP32-S3 | ESP32-S31 | What it shows |
| --- | --- | --- | --- |
| `ch19_serialize` | yes | yes | one report in three encodings, sizes and times |
| `ch19_fetch` | yes | yes | HTTP with reqwless, HTTPS with embedded-tls |
| `ch19_mqtt_telemetry` | yes | yes | MQTT 5 telemetry, commands, reconnecting |
| `ch19_config_page` | yes | yes | picoserve: a page, a form, an API, a WebSocket |

Both chips run the same code. TLS on the emulated S3 is new here: Trial T5 (the plan's
Appendix B) confirmed Wi-Fi, DHCP and TCP on it, and this chapter's handshake confirms
the rest. One line of `ch19_config_page` exists for the emulated S31 alone: its eFuse
holds no MAC address, and a server needs one, as the section on the page explains.

These crates hold the code:

- `ch19-protocols-logic` has no chip and no network in it: the report and its three
  encodings, the settings the network may change, the lab's profile, the MQTT topics,
  and RFC 6455's handshake and frame header. Its tests run on your computer.
- `ch19-protocols` is the firmware: a library with the lab task, TLS's needs from the
  chip and a stack gauge, and the four programs. Chapter 18's connection task and SNTP
  come from `ch18-wifi`.
- `lab-server`, `lab-broker` and `lab-certs`, in `code/host/`, are the lab's server,
  its MQTT broker and the tool that made the test certificates.
- `sim-harness` gains a network for tests, `Lan`, with an HTTP file server, an HTTP
  client, a TLS server and the broker as peers inside it.

The protocol crates are pinned next to the network's:

```toml
# Application protocols (Chapter 19). Serialization: serde without `std`, and
# three encoders to compare. Pre-1.0 protocol crates are pinned exactly.
serde = { version = "1.0.230", default-features = false, features = ["derive"] }
postcard = { version = "1.2.0", default-features = false }
serde-json-core = { version = "0.7.0", default-features = false, features = ["heapless"] }
serde_json = { version = "1.0.157", default-features = false, features = ["alloc"] }
# An HTTP server with WebSockets, an HTTP client, an MQTT 5 client, TLS 1.3.
picoserve = { version = "=0.21.0", default-features = false, features = ["embassy", "ws"] }
reqwless = { version = "=0.14.0", default-features = false }
# rust-mqtt's `alloc` gives each received packet its own buffer on the heap.
rust-mqtt = { version = "=0.6.0", default-features = false, features = ["v5", "alloc"] }
embedded-tls = { version = "=0.19.0", default-features = false }
# The random numbers embedded-tls asks for, in the trait version it uses.
rand_core = { version = "0.6.4", default-features = false }
# SHA-1 for the WebSocket handshake's accept key, written by hand in Chapter 19.
sha1_smol = "1.0.1"
```

The four protocol crates are before 1.0, where a minor release may change the API, so
the book pins them exactly. Every crate here builds for both chips with the features
shown and nothing else: no `std`, and a heap only where a line says so.

### The lab behind the network

The programs share one piece: the lab task. It runs Chapter 17's simulated bench, takes
a reading each second, and applies commands that arrive from the network. Four
channels connect it to the rest:

```rust
/// Commands from the network: the page's form, MQTT's `set/` topics.
pub static COMMANDS: Channel<CriticalSectionRawMutex, Command, 4> = Channel::new();
/// The alarms and settings. Each receiver sees the latest, and when it changes.
pub static STATE: Watch<CriticalSectionRawMutex, LabState, 4> = Watch::new();
/// Every reading, to each of up to 3 subscribers, with room for 4 that a
/// subscriber has not read; a slower one misses the oldest.
pub static READINGS: PubSubChannel<CriticalSectionRawMutex, Reading, 4, 3, 1> =
    PubSubChannel::new();
/// The lab has taken its last reading.
pub static LAST_READING: Signal<CriticalSectionRawMutex, ()> = Signal::new();
```

Each is a different shape of conversation from Chapter 6. Commands are a queue: every
one must arrive, in order, and the page's form and MQTT may both send them. The state is
a `Watch`, which keeps only the latest value: a task that publishes the settings needs
the settings as they are now, not every change in between. Readings go to a
`PubSubChannel`, which gives each subscriber its own copy. The MQTT program has one
subscriber, and the configuration page one for each browser that watches it live. A
`PubSubChannel` never makes the lab wait: when a subscriber falls more than four
readings behind, it misses the oldest and is told so.

```rust
/// Runs the lab for `readings` readings, then only takes commands.
#[embassy_executor::task]
pub async fn lab(readings: u32) {
    let mut bench = Bench::new(SEED, LIMIT, ARMED);
    let state = STATE.sender();
    state.send(bench.state());
    let publisher = READINGS.immediate_publisher();
    let mut ticker = Ticker::every(PERIOD);
    let mut taken = 0;
    loop {
        let next = async {
            if taken < readings {
                ticker.next().await;
            } else {
                future::pending::<()>().await;
            }
        };
        match select(next, COMMANDS.receive()).await {
            Either::First(()) => {
                let (values, events) = bench.tick();
                let uptime = Instant::now().as_micros();
                publisher.publish_immediate(Reading { uptime, values });
                taken += 1;
                if taken == readings {
                    LAST_READING.signal(());
                }
                for event in &events {
                    println!("lab: {event}");
                }
                if !events.is_empty() {
                    state.send(bench.state());
                }
            }
            Either::Second(command) => {
                if bench.apply(command) {
                    println!("lab: {command}");
                    state.send(bench.state());
                }
            }
        }
    }
}
```

The `select` waits for whichever comes first, the ticker or a command, so a command
takes effect at once rather than at the next reading. `publish_immediate` is the
publisher that never waits. The task knows nothing of HTTP or MQTT: everything the
network does to the lab goes through `COMMANDS`, and everything it learns comes from
`STATE` and `READINGS`.

Where the servers are is fixed when the firmware is built, as Chapter 18's network was:

```rust
/// What the firmware is built with, beside Chapter 18's network settings. Each
/// can be set from the build's environment; the defaults match the book's runs.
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

    /// The lab's server, by name: its profile over HTTP and HTTPS. In the
    /// emulator, `localhost` resolves on your computer, and the NAT dials it.
    pub const SERVER: &str = or_default!(option_env!("LAB_SERVER"), "localhost");
    /// The MQTT broker, by name.
    pub const BROKER: &str = or_default!(option_env!("LAB_BROKER"), "localhost");
    /// This device's name in the broker's topics: `lab/<DEVICE>/...`.
    pub const DEVICE: &str = or_default!(option_env!("LAB_DEVICE"), "bench-3");
    /// The ports: HTTP, HTTPS and MQTT, each above 1024 so that a server on
    /// your computer needs no administrator's rights.
    pub const HTTP_PORT: u16 = 8080;
    pub const HTTPS_PORT: u16 = 8443;
    pub const MQTT_PORT: u16 = 1883;
}
```

## Serialization: three ways to say the same thing

Every protocol in this chapter carries the same thing: a report of one reading. Before
any protocol, then, the report needs a form in bytes. serde separates the two
questions. The type says what it contains, with a derive, and an encoder chosen at the
call says how it looks in bytes:

```rust
/// A reading as it leaves the device: when it was taken, in seconds since
/// 1970, and each value in its unit (degrees, percent, hectopascals,
/// milliamps). The derives are all serde needs; the encoder is chosen where
/// the report is sent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub time: u32,
    pub temperature: f32,
    pub humidity: f32,
    pub pressure: f32,
    pub current: f32,
}
```

The lab measures in integer hundredths (Chapter 17); the report converts them to `f32`
in each quantity's unit, because a dashboard on the other end expects `22.24`, not
`2224`. The time is whole seconds since 1970 in a `u32`, which lasts until 2106.

`ch19_serialize` encodes one report three ways on the chip, prints each encoding, and
times a thousand of them.

```rust
#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // serde_json writes into a `String`, which lives on the heap: 16 KiB is
    // plenty for one report. postcard and serde-json-core need none.
    esp_alloc::heap_allocator!(size: 16 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    // The first reading of Chapter 18's run, at 2026-12-01T00:00:05Z.
    let readings = Lab::new(18).sample(Minute(55));
    let report = Report::new(UnixTime::from_secs(1_796_083_205), &readings);
    println!("serialize: {report:?}");
```

The output, from the S31:

```text
serialize: Report { time: 1796083205, temperature: 22.24, humidity: 44.19, pressure: 1012.5, current: 118.34 }
serialize: postcard         21 bytes  85 9c b8 d8 06 85 eb b1 41 8f c2 30 42 00 20 7d 44 14 ae ec 42
serialize: serde-json-core  91 bytes  {"time":1796083205,"temperature":22.24,"humidity":44.19,"pressure":1012.5,"current":118.34}
serialize: serde_json       91 bytes, 128 on the heap
serialize: 1000 encodings take 526 / 11341 / 14612 µs
serialize: heap peak 128 bytes
serialize: done
```

### postcard: compact and binary

```rust
let mut buffer = [0; 64];
let binary =
    postcard::to_slice(&report, &mut buffer).expect("a report fits 64 bytes");
let size = binary.len();
println!("serialize: postcard        {size:3} bytes  {}", hex(binary));
let back: Report = postcard::from_bytes(binary).expect("it reads back");
assert_eq!(back, report);
```

postcard writes into a buffer you own and returns the part it used. It writes no field
names, since both ends know the struct, and it writes integers as varints: seven bits a
byte, the high bit set while more bytes follow. The time takes five bytes, `85 9c b8 d8
06`, and each `f32` its four bytes in little-endian order: 21 bytes in all. That makes
postcard the choice between two programs you control: a device and its gateway, or a
device and its own flash (Chapter 21 stores the settings with it). It is the wrong
choice for anything a person or a foreign program reads, and two ends with different
versions of the struct misread each other silently, so a stored format needs a version
field.

### serde-json-core: JSON without a heap

```rust
let json: heapless::String<128> =
    serde_json_core::to_string(&report).expect("a report fits 128 bytes");
println!("serialize: serde-json-core {:3} bytes  {json}", json.len());
let (back, _) = serde_json_core::from_str::<Report>(&json).expect("it reads back");
assert_eq!(back, report);
```

serde-json-core writes JSON into a `heapless::String` whose capacity is a const
generic, here 128 bytes; a report that did not fit would be an error, not a larger
allocation. Reading is the mirror image: `from_str` returns the value and how many
bytes it used. JSON is four times the size of postcard here, and every dashboard,
browser and broker tool can read it, which is why the rest of the chapter sends JSON.

### serde_json with `alloc`: the familiar API

```rust
let before = esp_alloc::HEAP.used();
let text: String = serde_json::to_string(&report).expect("serde_json encodes");
let held = esp_alloc::HEAP.used() - before;
println!(
    "serialize: serde_json      {:3} bytes, {held} on the heap",
    text.len()
);
assert_eq!(text, json.as_str());
let back: Report = serde_json::from_str(&text).expect("it reads back");
assert_eq!(back, report);
drop(text);
```

serde_json is the crate you know from servers. Without its `std` feature and with
`alloc`, it runs on the chip and returns a `String`, which lives on the heap: the
program gives esp-alloc 16 KiB for it. The 91 bytes of text held 128 bytes of the heap,
because a `String` grows by doubling as it is written. The output is byte for byte the
one of serde-json-core, which the `assert_eq!` checks.

### What each one costs

```rust
let postcard_us = time_rounds(|| {
    let _ = postcard::to_slice(&report, &mut buffer);
});
let json_core_us = time_rounds(|| {
    let _ = serde_json_core::to_string::<_, 128>(&report);
});
let json_alloc_us = time_rounds(|| {
    let _ = serde_json::to_string(&report);
});
println!(
    "serialize: {ROUNDS} encodings take {postcard_us} / {json_core_us} / \
     {json_alloc_us} µs"
);
println!(
    "serialize: heap peak {} bytes",
    esp_alloc::HEAP.stats().max_usage
);
println!("serialize: done");
```

| Encoder | Size | Heap | 1,000 encodings, S3 / S31 | Flash, S3 / S31 |
| --- | --- | --- | --- | --- |
| postcard | 21 bytes | none | 597 / 526 µs | 2,424 / 2,816 bytes |
| serde-json-core | 91 bytes | none | 11,925 / 11,341 µs | 38,680 / 40,512 bytes |
| serde_json | 91 bytes | 128 bytes | 16,855 / 14,612 µs | 31,756 / 33,600 bytes |

The flash column is what each encoder adds to `ch19_serialize`, encoding and decoding:
the size of the program with all three, less the size without that one. The times are
emulated time at each chip's full clock.

Three things stand out. postcard is twenty times faster than either JSON encoder,
because writing a float as JSON means finding the shortest decimal that reads back as
the same float, and that is real work; postcard copies four bytes. The two JSON crates
share almost no code, so a program that uses both pays for both: pick one. And the
heap-free serde-json-core is not smaller than serde_json; what it saves is the
allocation, and with it the question of what happens when the heap is fragmented or
full. Chapter 8's rule for this book is that each heap says why it is there, and a
report of 91 bytes has no reason to be on the heap. The Lab Monitor uses
serde-json-core for everything it sends, and the chapter's other programs have no
serde_json in them.

### Tests on your computer

The logic crate checks the three encodings against each other, on your computer:

```rust
#[test]
fn three_encodings_of_one_report() {
    let report = sample();

    // postcard: binary, into a buffer we own.
    let mut buffer = [0; 64];
    let binary = postcard::to_slice(&report, &mut buffer).unwrap();
    assert_eq!(binary.len(), 21);
    assert_eq!(postcard::from_bytes::<Report>(binary).unwrap(), report);

    // serde-json-core: JSON, into a fixed-capacity string.
    let json: heapless::String<128> = serde_json_core::to_string(&report).unwrap();
    assert_eq!(
        json,
        r#"{"time":1796083205,"temperature":22.39,"humidity":43.76,"pressure":1012.47,"current":117.72}"#
    );
    let (back, used) = serde_json_core::from_str::<Report>(&json).unwrap();
    assert_eq!((back, used), (report, json.len()));

    // serde_json: the same text, in a `String` on the heap.
    let text: String = serde_json::to_string(&report).unwrap();
    assert_eq!(text, json.as_str());
    assert_eq!(serde_json::from_str::<Report>(&text).unwrap(), report);
}
```

Its sample is a different reading from the program's, so the values differ. More
important for a device is what happens to bad input, since a network delivers
whatever someone sends:

```rust
#[test]
fn malformed_input_is_an_error_not_a_panic() {
    // Cut short, a field missing, a field of the wrong type.
    let mut buffer = [0; 64];
    let binary = postcard::to_slice(&sample(), &mut buffer).unwrap();
    assert!(postcard::from_bytes::<Report>(&binary[..10]).is_err());
    for text in [
        r#"{"time":1796083205,"temperature":22.39"#,
        r#"{"time":1796083205,"temperature":22.39}"#,
        r#"{"time":"soon","temperature":22.39,"humidity":1,"pressure":1,"current":1}"#,
    ] {
        assert!(serde_json_core::from_str::<Report>(text).is_err(), "{text}");
        assert!(serde_json::from_str::<Report>(text).is_err(), "{text}");
    }
    // Too small a buffer is an error too.
    assert!(postcard::to_slice(&sample(), &mut [0; 8]).is_err());
    assert!(serde_json_core::to_string::<_, 32>(&sample()).is_err());
}
```

Each decoder returns an error for input cut short, a missing field or a wrong type,
and each encoder for a buffer too small. A property test in the same file feeds random
bytes to all three decoders, to show that none of them panics on any input. On a
device, a decoder that panicked on a malformed message would be a way to restart it
from across the network.

Decoding can also borrow. The lab's profile, which the next section fetches, keeps its
strings as `&str` pointing into the buffer the JSON was read into:

```rust
/// What the lab's server says about the lab: its name, and its offset from UTC
/// for the panel's clock. The strings borrow from the buffer the JSON was read
/// into, so parsing copies nothing.
#[derive(Debug, PartialEq, Deserialize)]
pub struct Profile<'a> {
    pub name: &'a str,
    pub timezone: &'a str,
    pub utc_offset_minutes: i16,
}
```

No copy, no heap, and no fixed capacity for the name. The price is that a borrowed
string cannot be unescaped, since unescaping would change the bytes it points to:

```rust
#[test]
fn unknown_fields_are_skipped_and_escapes_are_kept() {
    let json =
        br#"{"name":"Bench 3","floor":2,"timezone":"UTC","utc_offset_minutes":0}"#;
    assert!(serde_json_core::from_slice::<Profile>(json).is_ok());
    // A borrowed `&str` points into the JSON, so it cannot hold the
    // unescaped text: without a buffer to unescape into, the escapes stay.
    let escaped =
        br#"{"name":"Bench \"3\"","timezone":"UTC","utc_offset_minutes":0}"#;
    let (profile, _) = serde_json_core::from_slice::<Profile>(escaped).unwrap();
    assert_eq!(profile.name, r#"Bench \"3\""#);
}
```

serde-json-core leaves the escapes in place. For a name that is fine, and the test
documents it. For a string that must come out exact, deserialize into a
`heapless::String` instead, which has room to unescape into.

## An HTTP client

HTTP/1.1 is text over TCP. A request is a line with the method, the path and the
version (`GET /profile.json HTTP/1.1`), header lines of `Name: value`, a blank line,
and a body if the method has one. The answer is the same shape: a status line, headers,
a blank line, the body. The headers that matter most on a device are `Host`, which
names the server (one address may serve many names), `Content-Length`, which says where
the body ends, and `Connection: close`, after which the server closes the connection
once it has answered. Here is the lab's server writing one answer:

```rust
/// Reads one request's head and answers it: the profile for `GET
/// /profile.json`, 404 for anything else.
fn answer(stream: &mut (impl Read + Write)) -> io::Result<String> {
    let mut reader = BufReader::new(&mut *stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    // The rest of the head, up to the blank line.
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        line.clear();
    }
    let request_line = request_line.trim_end().to_owned();
    let (status, body) = if request_line.starts_with("GET /profile.json ") {
        ("200 OK", PROFILE)
    } else {
        ("404 Not Found", "")
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()?;
    Ok(request_line)
}
```

On the device, reqwless does the client's side over embassy-net's sockets:

```rust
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
    write!(url, "http://{SERVER}:{HTTP_PORT}{PROFILE}").expect("the URL fits");
    let mut buffer = [0; 1024];
    let mut request = client.request(Method::GET, &url).await?;
    let response = request.send(&mut buffer).await?;
    if !response.status.is_successful() {
        return Err(FetchError::Status(response.status.0));
    }
    let body = response.body().read_to_end().await?;
    show("over HTTP", body)
}
```

Three pieces work together. `TcpClient` opens TCP connections from a pool whose size
and buffers are its const generics: one connection at a time, with 1 KiB each way.
`DnsSocket` resolves names with embassy-net's DNS. `HttpClient` takes both, parses the
URL, resolves the host, connects and writes the request. `send` reads the answer's
status line and headers into `buffer`, and `read_to_end` reads the body into what is
left of the same buffer. That buffer is the limit: a body larger than the 1 KiB less
the headers is an error. A large download, such as Chapter 23's firmware update, reads
the body in pieces with `response.body().reader()` and handles each piece as it comes.

The profile is parsed with serde-json-core, borrowing from the buffer:

```rust
let (profile, _) = serde_json_core::from_slice::<Profile>(body)?;
```

(That line is from `show` in the same program.) Every error converts into the
program's `FetchError` through `From`, so each step ends with `?` and the message says
which step failed.

### Fetching from your computer

`lab-server` serves the profile on port 8080 over HTTP and on 8443 over HTTPS. Start it
in one terminal, and run the firmware with esp32sim's NAT in another:

```text
cargo run -p lab-server
tools/fw.py s31 run -p ch19-protocols --bin ch19_fetch -- \
    --wifi ssid=lab,psk=lab-pass-2026 --net nat --realtime \
    --exit-on "fetch: done"
```

The firmware dials `localhost`, which esp32sim's DNS resolves on your computer, and the
NAT opens the connection to your computer's loopback (Chapter 18's note on 127.0.0.1
applies: on a real network, build with `LAB_SERVER` set to the server's name). The
S31's console, on 8 December 2026, built with esp-hal 1.2.3:

```text
link: online at 10.0.2.15 after 969 ms
fetch: the time is 2026-12-08T12:36:40Z
fetch: over HTTP: Bench 3 in Europe/Berlin, UTC+60 min
fetch: TLS 1.3 with localhost after 132 ms; stack 29412 of 318016 bytes; a 10 ms ticker was up to 100 ms late
fetch: over HTTPS: Bench 3 in Europe/Berlin, UTC+60 min
fetch: heap peak 54292 bytes at 2260 ms
fetch: done
```

and the server's:

```text
server: http on 127.0.0.1:8080, https on 127.0.0.1:8443
server: http  127.0.0.1:53145 "GET /profile.json HTTP/1.1"
server: https 127.0.0.1:53146 "GET /profile.json HTTP/1.1" (TLSv1_3, TLS13_AES_128_GCM_SHA256)
```

The heap's peak is the radio's: neither reqwless nor embedded-tls is built with an
allocator. The emulator's summary counts the traffic: `[emu] nat: 2 TCP connections (0
failed), 4 UDP flows (0 evicted, 0 send errors), 508 bytes out, 1585 bytes in`. The
console's TLS line is the subject of the section on TLS, after the tests.

The golden run, with `--net none`, has no server to reach, and records the errors
instead:

```text
fetch: http://localhost/profile.json: HTTP: Network(ConnectionReset)
fetch: https://localhost/profile.json: connecting: ConnectionReset
```

With `--net none`, esp32sim refuses every TCP connection with a reset, so a refused
connection looks the same through reqwless (an HTTP error that wraps the network's) as
it does on a bare socket.

### A network inside the test

The chapter's tests do not use `lab-server`. They need servers that run in emulated
time, start with the test and keep a record of what they saw. Chapter 18's `Collector`
was one such server; this chapter generalizes it into `Lan`, the network behind the
access point:

```rust
/// The network behind the access point: a server for each port the firmware
/// may dial, at whatever address it dials, and clients the test sends to the
/// firmware's ports. Every name resolves to the gateway. A clone shares the
/// same network.
#[derive(Clone, Default)]
pub struct Lan {
    state: Rc<RefCell<LanState>>,
}
```

Each port the firmware may dial has a factory that makes the server's end of each new
connection, a `Peer`:

```rust
/// One end of a TCP connection inside the test: a server's side of a
/// connection the firmware opened, or a client that dials the firmware.
pub trait Peer {
    /// Bytes the firmware sent.
    fn receive(&mut self, data: &[u8]);
    /// Bytes for the firmware, which the network takes and sends.
    fn take(&mut self) -> Vec<u8>;
    /// Whether this end has closed: once its bytes are taken, the firmware
    /// reads the end of the stream.
    fn closed(&self) -> bool {
        false
    }
    /// The firmware closed the connection, or it was reset.
    fn ended(&mut self) {}
}
```

A peer is a small state machine: it receives the firmware's bytes, hands back its own,
and says when it is done. Nothing in it blocks, so the emulator can step it between
instructions of the firmware without threads. `HttpFiles` is a peer that serves fixed
files:

```rust
/// An HTTP server of fixed files: one request per connection, answered with
/// the file at its path or 404, then closed. A clone shares the files and the
/// log of requests.
#[derive(Clone, Default)]
pub struct HttpFiles {
    files: Rc<RefCell<BTreeMap<String, File>>>,
    requests: Rc<RefCell<Vec<String>>>,
}

impl HttpFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Serves `body` at `path`, as `content_type`.
    #[must_use]
    pub fn file(self, path: &str, content_type: &str, body: &[u8]) -> Self {
        self.files.borrow_mut().insert(
            path.to_owned(),
            File {
                content_type: content_type.to_owned(),
                body: body.to_vec(),
            },
        );
        self
    }

    /// Every request line received, in order.
    pub fn requests(&self) -> Vec<String> {
        self.requests.borrow().clone()
    }

    /// The server's end of one connection.
    pub fn peer(&self) -> Box<dyn Peer> {
        Box::new(FilesPeer {
            files: self.clone(),
            request: Vec::new(),
            answer: Vec::new(),
            answered: false,
        })
    }
}
```

The test builds the lab's server from it: the profile on 8080 as it is, and on 8443
wrapped in TLS.

```rust
/// The lab's server inside the test: the profile over HTTP on 8080, and the
/// same files through TLS on 8443.
fn lab_server(tls: &TlsServer) -> (Lan, HttpFiles) {
    let files = HttpFiles::new().file("/profile.json", "application/json", PROFILE);
    let (plain, wrapped, tls) = (files.clone(), files.clone(), tls.clone());
    let lan = Lan::new()
        .serve(8080, move || plain.peer())
        .serve(8443, move || tls.wrap(wrapped.peer()));
    (lan, files)
}

/// The lab's access point with `lan` behind it, its clock at `epoch`.
fn air(lan: &Lan, epoch: u64) -> Air {
    Air::new()
        .access_point("ssid=lab,psk=lab-pass-2026")
        .network(Network::Lan(lan.clone()))
        .epoch(epoch)
}
```

```rust
#[test]
fn the_profile_arrives_over_http_and_https() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch19-protocols", "ch19_fetch")?;
        let tls = TlsServer::new(LOCALHOST, LOCALHOST_KEY)?;
        let (lan, files) = lab_server(&tls);
        let mut sim = Sim::builder(&firmware).air(air(&lan, EPOCH)).boot()?;
        sim.run_until_console("fetch: done", Duration::from_secs(20))?;

        let console = sim.program_lines();
        for how in ["over HTTP", "over HTTPS"] {
            let line = format!("fetch: {how}: Bench 3 in Europe/Berlin, UTC+60 min");
            assert!(console.contains(&line), "{chip}: {how}\n{console:#?}");
        }
        assert_eq!(
            files.requests(),
            ["GET /profile.json HTTP/1.1"; 2],
            "{chip}"
        );
        assert_eq!(
            tls.log(),
            ["handshake: TLSv1_3, Some(TLS13_AES_128_GCM_SHA256)"],
            "{chip}"
        );
    }
    Ok(())
}
```

The test checks what each side saw: the console's two profiles, the two requests that
reached the files, and the TLS server's record of the handshake. Every name resolves
to the gateway in a `Lan`, and every connection to a served port reaches its server,
whatever address the firmware dialed.

## TLS 1.3 with embedded-tls

TLS is the protocol that costs the most on a small device, and it is worth knowing
where the cost goes. In TLS 1.3, the client opens with a hello that already carries
its half of a key agreement: a public key on the P-256 curve, made from a random
private key. The server answers with its own half, and from then on everything is
encrypted with keys both sides derive. The server then sends its certificate, a
signature over the handshake so far made with the certificate's private key (which
proves it holds the key, not just a copy of the certificate), and a message that
authenticates the whole handshake. The client checks all three, sends its own finishing
message, and only then sends its request. One round trip, three elliptic-curve
computations on the client (making its key, agreeing on the secret, checking the
server's signature) and one more for each certificate it checks.

embedded-tls does all of it in Rust, without an allocator, in buffers you hand it. It
speaks only TLS 1.3, so the server must offer it, and its cipher suite is
`Aes128GcmSha256` with P-256. What it asks of the device comes in three parts: the
certificate it trusts, random numbers, and the time.

### The certificate it trusts

A server's certificate binds a name, `localhost` here, to a public key, and someone
signs it: a certificate authority (CA). The device decides whom to believe by keeping
the CA's own certificate, its trust anchor. A browser keeps more than a hundred; the
Lab Monitor keeps one, the lab's own CA. `lab-certs` made it, and the server's
certificate it signs, with rcgen:

```rust
/// A CA: its own certificate, and what it signs with.
fn authority(
    name: &str,
) -> Result<(Certificate, Issuer<'static, KeyPair>), rcgen::Error> {
    let mut params = CertificateParams::new(Vec::new())?;
    params.distinguished_name.push(DnType::CommonName, name);
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    (params.not_before, params.not_after) = valid(2026, 2046);
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let certificate = params.self_signed(&key)?;
    Ok((certificate, Issuer::new(params, key)))
}

/// A server's certificate for `localhost`, signed by `issuer`, and its key.
fn server(
    issuer: &Issuer<'_, KeyPair>,
) -> Result<(Certificate, KeyPair), rcgen::Error> {
    let mut params = CertificateParams::new(vec!["localhost".into()])?;
    params
        .distinguished_name
        .push(DnType::CommonName, "localhost");
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.use_authority_key_identifier_extension = true;
    (params.not_before, params.not_after) = valid(2026, 2031);
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    Ok((params.signed_by(&key, issuer)?, key))
}
```

The keys are ECDSA on P-256, which embedded-tls verifies without its `rsa` feature. The
CA is valid for twenty years and the server's certificate until 2031. The same tool
makes an impostor's certificate: also for `localhost`, but signed by another CA. The
files are in `code/host/certs/` and committed, so the firmware and the tests agree on
them. The firmware carries the CA's certificate, 389 bytes of DER:

```rust
/// The one certificate the device trusts: the lab's own CA, from
/// `code/host/certs/` (`cargo run -p lab-certs` makes them). A server's
/// certificate must be signed by it, for the name the device dialed.
pub const LAB_CA: &[u8] = include_bytes!("../../../host/certs/lab-ca.der");
```

embedded-tls's verifier, `CertVerifier`, takes exactly one anchor. It checks that the
anchor signed the last certificate the server sends, that the first one is for the
name the device dialed, that each certificate is valid now, and that the server's
signature over the handshake is right. It builds no path through other CAs, so if
your server's chain has an intermediate CA, the anchor must be that intermediate, or
the server must send a chain that ends where your anchor signs. A device that talks to
several servers with different chains keeps one anchor for each and picks one by the
server it dials.

### Random numbers

The client's private key for the key agreement must be unpredictable, or anyone who
recorded the handshake can compute the session's keys. embedded-tls asks for a
generator through `rand_core`'s traits, and the chip's own generator answers:

```rust
/// The chip's random number generator in the shape embedded-tls asks for.
/// Espressif documents its numbers as true random while the radio is on, and
/// the handshake happens only once the station has joined.
pub struct ChipRng(Rng);

impl ChipRng {
    pub fn new() -> Self {
        Self(Rng::new())
    }
}

impl Default for ChipRng {
    fn default() -> Self {
        Self::new()
    }
}

impl rand_core::RngCore for ChipRng {
    fn next_u32(&mut self) -> u32 {
        self.0.random()
    }

    fn next_u64(&mut self) -> u64 {
        u64::from(self.0.random()) << 32 | u64::from(self.0.random())
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        self.0.read(dest);
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

/// A promise to the compiler that these numbers are fit for keys.
impl rand_core::CryptoRng for ChipRng {}
```

`CryptoRng` is a marker with no methods: implementing it is a promise that the numbers
are fit for keys. Espressif documents the generator as true random while the radio is
on, which is why the handshake happens only once the station has joined. The same
`Rng` serves both chips. esp-hal also has a `Trng` type, on both chips; the book does
not use it, since the radio is on whenever `ChipRng` runs.

> [!NOTE]
> **Emulator:** esp32sim's model of the S31's generator gives reproducible noise, not
> entropy: new words only while its sampling bits are on, and the same sequence in every
> run. esp-hal turns sampling on at start-up, so the words change from call to call,
> but every run draws the same sequence. The handshakes
> work, since the server cannot tell, but every run uses the same private key. That is
> harmless for golden runs and tests, and it is the reason a device must never create a
> long-lived secret, such as its own key pair, in the emulator.

### The time

A certificate is valid between two dates, and an expired one must be refused.
embedded-tls asks for the time through a trait whose `now` is an associated function,
not a method, so the time cannot live in a value the verifier holds. It lives in a
static that the program sets from SNTP (Chapter 18):

```rust
/// The wall time in Unix seconds, 0 until SNTP has set it.
static UNIX_SECONDS: AtomicU32 = AtomicU32::new(0);

/// The time certificates are checked at. embedded-tls asks a type, not a
/// value, so the time lives in a static that SNTP's result sets.
pub struct WallTime;

impl WallTime {
    pub fn set(now: UnixTime) {
        let seconds = u32::try_from(now.as_secs()).unwrap_or(u32::MAX);
        UNIX_SECONDS.store(seconds, Ordering::Relaxed);
    }
}

impl TlsClock for WallTime {
    /// `None` before the time is known: embedded-tls then checks no validity
    /// at all, which a device must not settle for once it can know better.
    fn now() -> Option<u64> {
        match UNIX_SECONDS.load(Ordering::Relaxed) {
            0 => None,
            seconds => Some(u64::from(seconds)),
        }
    }
}
```

Returning `None` tells embedded-tls that the time is unknown, and it then skips the
validity check altogether. A device that has just booted with no network time has no
choice; a device that can know the time should not settle for that, which is why
`ch19_fetch` synchronizes the clock before it opens a connection.

### The provider

embedded-tls gathers what it asks for in a `CryptoProvider`: the generator and the
verifier.

```rust
/// The largest certificate the verifier keeps while the handshake runs, in
/// bytes; the lab's server sends one of 405.
const CERT_SIZE: usize = 1024;

/// What the handshake asks of the device: random numbers, and a verifier that
/// trusts [`LAB_CA`] and checks validity at [`WallTime`].
pub struct LabTrust {
    rng: ChipRng,
    verifier: CertVerifier<'static, Aes128GcmSha256, WallTime, CERT_SIZE>,
}

impl LabTrust {
    pub fn new(rng: ChipRng) -> Self {
        Self {
            rng,
            verifier: CertVerifier::new(Certificate::X509(LAB_CA)),
        }
    }
}

impl CryptoProvider for LabTrust {
    type CipherSuite = Aes128GcmSha256;
    type Signature = &'static [u8];

    fn rng(&mut self) -> impl CryptoRngCore {
        &mut self.rng
    }

    fn verifier(
        &mut self,
    ) -> Result<&mut impl TlsVerifier<Self::CipherSuite>, TlsError> {
        Ok(&mut self.verifier)
    }
}
```

`CERT_SIZE` bounds the certificate the verifier keeps while it works; the lab's server
sends one of 405 bytes. embedded-tls also has an `UnsecureProvider`, which checks no
certificate at all. It is tempting during development and wrong everywhere else: with
it, anyone between the device and the server can read and change everything, and the
connection still says "TLS".

### Buffers

TLS sends data in records, each encrypted and authenticated as a whole, so a record
must be in memory entirely before a byte of it can be decrypted. A server may send
records up to 16 KiB of data plus overhead. embedded-tls can ask for smaller ones
(`TlsConfig::with_max_fragment_length`), but servers are free to ignore the request,
so a device that must talk to any server gives the read buffer room for the largest
record TLS allows:

```rust
/// TLS's record buffers. A record from the server may be the largest TLS
/// allows, 16 KiB of data and 256 bytes of overhead, and must fit whole to be
/// decrypted; the device's own records are small.
static RECORD_READ: ConstStaticCell<[u8; 16_640]> = ConstStaticCell::new([0; 16_640]);
static RECORD_WRITE: ConstStaticCell<[u8; 4096]> = ConstStaticCell::new([0; 4096]);
```

The write buffer bounds only the device's own records, and 4 KiB is plenty for a
request. Together they are 20,736 bytes of static RAM, more than all of the program's
sockets together. `ConstStaticCell` puts them in `.bss` and hands out the
`&'static mut` once.

### Opening the connection

```rust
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
```

The order is the one TLS needs: resolve the name, connect TCP, wrap the socket in a
`TlsConnection`, and `open` it, which runs the whole handshake. `TlsConfig`'s server
name does two jobs: the hello tells the server which certificate to send, and the
verifier checks that the certificate is for that name. After `open`, the connection
implements embedded-io-async's `Read` and `Write`, so reqwless's `Request` and
`Response` work over it as over a socket. reqwless can also do HTTPS itself, through
its default `embedded-tls` feature, but that is embedded-tls 0.18 with random numbers
from a ChaCha8 generator seeded from one `u64` that you pass. The book turns the
feature off and opens TLS itself, with 0.19, the chip's generator and the verifier of
this section.

Two details matter when something goes wrong. `TlsConnection` borrows the socket rather
than taking it, so the socket is still the program's afterwards. And on an error the
program calls `abort`, which sends a TCP reset: a socket that is merely dropped sends
nothing at all, and the server would hold a half-open connection until its own timeout.
On success, `tls.close()` sends TLS's `close_notify`, which tells the server the end of
the data is real and not an attacker cutting the connection, then `socket.close()` sends
TCP's FIN. `flush` waits up to a second for either to leave.

### A certificate refused

A verifier is only as good as its refusals, so the test that matters most is the one
where the server should not be believed:

```rust
#[test]
fn an_impostor_and_an_expired_certificate_are_refused() -> Result<(), SimError> {
    // 1 June 2031: the lab's certificate expired on 1 January.
    const LATER: u64 = 1_938_124_800;
    for chip in Chip::ALL {
        for (what, certificate, key, epoch) in [
            ("an impostor", IMPOSTOR, IMPOSTOR_KEY, EPOCH),
            ("an expired certificate", LOCALHOST, LOCALHOST_KEY, LATER),
        ] {
            let firmware = Firmware::build(chip, "ch19-protocols", "ch19_fetch")?;
            let tls = TlsServer::new(certificate, key)?;
            let (lan, files) = lab_server(&tls);
            let mut sim = Sim::builder(&firmware).air(air(&lan, epoch)).boot()?;
            sim.run_until_console("fetch: done", Duration::from_secs(20))?;
            // Long enough for the reset to reach the server.
            sim.run_for(Duration::from_millis(100))?;

            let console = sim.program_lines();
            let refused =
                "fetch: https://localhost/profile.json: TLS: InvalidCertificate";
            assert!(console.iter().any(|line| line == refused), "{chip}: {what}");
            // Only the plain request reached the files: the device closed the
            // TLS connection in the handshake, without an alert.
            assert_eq!(files.requests(), ["GET /profile.json HTTP/1.1"], "{chip}");
            assert_eq!(tls.log(), ["ended during the handshake"], "{chip}: {what}");
        }
    }
    Ok(())
}
```

The first case gives the TLS server the impostor's certificate, for the right name but
signed by the wrong CA. The second gives it the right certificate, but starts the
network's clock in June 2031, after the certificate expired. Both end the same way on
both chips: `TLS: InvalidCertificate`, and only the plain HTTP request reaches the
files. The harness's TLS server is rustls on your computer, wrapped as a peer:

```rust
/// A TLS 1.3 server with one certificate and its key: each connection is a
/// TLS session around the peer the caller gives. A clone shares the log.
#[derive(Clone)]
pub struct TlsServer {
    config: Arc<ServerConfig>,
    log: Rc<RefCell<Vec<String>>>,
}

impl TlsServer {
    /// A server with `certificate` (DER) and its PKCS #8 `key` (DER).
    pub fn new(certificate: &[u8], key: &[u8]) -> Result<Self, SimError> {
        let setup = |error: rustls::Error| SimError::Setup(format!("TLS: {error}"));
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
        // ring has no post-quantum key exchange, which is why rustls deprecates
        // its provider; embedded-tls offers P-256 only, so it would go unused.
        #[expect(deprecated, reason = "ring, which builds without a C toolchain")]
        let provider = rustls::crypto::ring::default_provider();
        let config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(setup)?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(certificate.to_vec())], key)
            .map_err(setup)?;
        Ok(Self {
            config: Arc::new(config),
            log: Rc::default(),
        })
    }

    /// The server's end of one connection: TLS around `inner`.
    pub fn wrap(&self, inner: Box<dyn Peer>) -> Box<dyn Peer> {
        let connection = ServerConnection::new(Arc::clone(&self.config))
            .expect("a server connection from a valid configuration");
        Box::new(TlsPeer {
            connection,
            inner,
            log: Rc::clone(&self.log),
            failed: false,
            done: false,
            close_sent: false,
        })
    }

    /// What happened to each session: `handshake: TLSv1_3,
    /// Some(TLS13_AES_128_GCM_SHA256)`; `failed: ...` with rustls's reason; or
    /// `ended during the handshake` when the client closed without a word.
    pub fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }
}
```

Its log reads `ended during the handshake`, not a failure with a reason: embedded-tls
does not send an alert when it refuses a certificate, it just stops. The server sees a
reset and nothing more. That is allowed by TLS, if unhelpful to whoever reads the
server's log, and the test pins it down so that a change in a future release shows.

### What the handshake costs

The fetch's console line measures three costs. The time is plain: `Instant` before and
after `open`. The stack is measured by painting it. Before the handshake, the program
fills the free part of the main stack with a pattern; afterwards, the lowest word that
lost the pattern shows how deep the stack went:

```rust
/// Paints the main stack's free words below the caller, so that [`deepest`]
/// can tell later how far the stack reached. Call it from the main task.
pub fn paint() {
    let (low, high) = (bottom() + GUARD, sp() - MARGIN);
    for address in (low..high).step_by(4) {
        // SAFETY: the words between the guard and the stack pointer, less a
        // margin, belong to no live frame: nothing reads them before they are
        // written again.
        unsafe { ptr::write_volatile(address as *mut u32, PAINT) };
    }
}

/// The most of the main stack used since [`paint`], in bytes from its top.
pub fn deepest() -> usize {
    let low = bottom() + GUARD;
    let untouched = (low..top())
        .step_by(4)
        // SAFETY: every word of the main stack is readable.
        .take_while(
            |&address| unsafe { ptr::read_volatile(address as *const u32) } == PAINT,
        )
        .count();
    top() - low - untouched * 4
}

/// The size of the main stack, in bytes.
pub fn size() -> usize {
    top() - bottom()
}
```

And the delay to other tasks is measured by one that wants to run every 10 ms, as a
display loop would:

```rust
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
```

On both chips, against the lab's server inside the test (A network inside the test,
above), with `lab-server`'s certificate and key:

| Cost | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| handshake, emulated time | 320 ms | 132 ms |
| deepest stack during it | 29,904 of 205,880 bytes | 29,444 of 313,488 bytes |
| the 10 ms ticker, at worst | 256 ms late | 100 ms late |
| flash added by HTTPS | 144,852 bytes | 132,144 bytes |
| static RAM added by HTTPS | 27,968 bytes | 27,968 bytes |

The flash and RAM rows compare `ch19_fetch` with and without its HTTPS half; 20,736 of
the RAM is the record buffers. The flash is mostly elliptic-curve arithmetic, AES, SHA-2
and the certificate parser, all in software.

The ticker row is the one to remember. The handshake's computations are ordinary
function calls that never `await`, and Embassy's executor is cooperative: no other
task on it runs until the task in the handshake yields. A display loop on the same
executor would freeze for a quarter of a second on the S3, and the dashboard's clock
would stop, then jump. Nothing is broken, and no amount of `await` in your own code
fixes it, since the long computation is inside the library. Chapter 22 fixes it by
running the display at a higher priority, in an interrupt executor that preempts this
one.

> [!NOTE]
> **Emulator:** esp32sim models the AES, SHA and RSA accelerators, and ESP-IDF's TLS
> uses them. embedded-tls computes in software with RustCrypto's crates, so the
> accelerators stay idle. On the S3, the run's `[emu] crypto:` line shows it: 10,804
> SHA blocks with HTTPS and the same 10,804 with no network at all, all of them the
> bootloader's check of the application image's SHA-256 at boot (670,816 bytes, 64 to a
> block, and the ROM's check of the bootloader); the Wi-Fi join's key derivation runs in
> software as well. The S31's model prints no crypto line. Software crypto takes the
> emulated time of the instructions it executes, so the handshake's duration depends on
> how esp32sim times each instruction; on a board, measure it again (On a board,
> below).

## An HTTP server: the configuration page

A client dials out, which works through any router. A server on the device waits for
others to dial in, which works only where they can reach it: on the same network, or
through a forwarded port. For a configuration page on the lab's network that is just
right, and a browser is a far better settings screen than a 2-inch panel.

picoserve is an HTTP server for Embassy, shaped like axum: a router maps paths and
methods to handlers, and handlers are async functions whose arguments are extracted
from the request and whose return value becomes the response.

```rust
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
```

Four routes: the page itself, compiled into the firmware with `include_str!` and served
as `text/html`; the settings as JSON; the form's target; and the live view, which is a
WebSocket (next section). The router is built by a function rather than kept in a
static, since its type contains closures that stable Rust cannot name; `impl
PathRouter` hides the type, and each server task builds its own.

### Handlers

```rust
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
```

`settings` reads the lab's state from the `Watch` with `try_get`, which does not wait,
and serializes it with serde-json-core. `Response::ok` with a content type is the whole
response; picoserve adds the status line and the length.

`save` takes the form. A browser posts a form as `limit=28.5&armed=on`, the same
encoding as a URL's query, and picoserve's `Form` extractor deserializes it with serde
into a type of the logic crate:

```rust
/// The page's form as the browser posts it, `limit=28.5&armed=on`. A checkbox
/// that is not ticked is not sent at all, so `armed` is an `Option`.
#[derive(Debug, Deserialize)]
pub struct SettingsForm {
    pub limit: heapless::String<8>,
    pub armed: Option<heapless::String<4>>,
}

impl SettingsForm {
    /// The commands for the lab task, or why the limit was refused.
    pub fn commands(&self) -> Result<[Command; 2], LimitError> {
        let limit = parse_limit(&self.limit, LIMIT_RANGE)?;
        Ok([Command::Limit(limit), Command::Armed(self.armed.is_some())])
    }
}
```

A checkbox that is not ticked is not sent at all, so `armed` is an `Option`, and its
presence is the value. A body that does not deserialize is answered with 400 by
picoserve before the handler runs. A limit out of range is the handler's own refusal:
it returns `Err` with a status and a message, which picoserve turns into a response,
since a tuple of a status and a body is a response too. Otherwise the two commands go
to the lab, and the answer is a redirect, 303 See Other, which sends the browser back
to the page with a GET. Without it, reloading the page would post the form again.

The settings go out through a type of their own, which keeps the network's view of the
lab (a limit in degrees as a float) apart from the lab's (hundredths as an integer):

```rust
/// The settings as JSON, for the page's API and MQTT's retained message:
/// `{"limit":28.0,"armed":true}`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub limit: f32,
    pub armed: bool,
}

impl From<&LabState> for Settings {
    fn from(state: &LabState) -> Self {
        Self {
            limit: hundredths(state.limit),
            armed: state.armed,
        }
    }
}
```

### Server tasks

```rust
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
```

A picoserve server is a loop that accepts one connection on a port, serves it, and
accepts the next. To serve several connections at once, the program runs several of
these loops as a task pool: `pool_size = WEB_TASKS` lets the same task be spawned three
times, each with its own socket and its own buffers, 4 KiB each. Three is the page's
need: the page, its request for the settings, and the WebSocket, which keeps a
connection for as long as the page is open. `Config::const_default()` closes each
connection after one response, which keeps a slow or absent browser from holding a task.
A fourth connection that arrives while all three are busy finds no socket listening and
is refused with a reset; a browser shows an error or tries again.

`into_never` turns the server's result into `!`: `listen_and_serve` returns only if
the server stops, which it never does.

### The program

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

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
```

`StackResources` counts DHCP's, DNS's and SNTP's sockets, then one for each server
task. The lab runs forever (`u32::MAX` readings). `main` ends in `pending`, a future
that never completes: from here on the device's work is in its tasks.

The first line of `main` after the scheduler is for the emulated S31:

```rust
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
```

> [!NOTE]
> **Emulator:** without a board, as this chapter runs it, the emulated S31's eFuse
> holds no MAC address (on `--board mosaico` it has one, Chapter 25): esp-hal reads
> 00:00:00:00:00:00, and the station sends its frames from that address. Connections
> the firmware opens still work, since esp32sim's NAT answers the frames it receives,
> but a connection from outside needs the NAT to send the first frame, and it learns
> the station's address from the station's frames and ignores an all-zero one. So on
> the S31, `--hostfwd` and the tests' `Lan::dial` reached nothing until the firmware
> set an address. `ensure_mac` gives the radio a locally administered address (bit 1
> of the first byte set, which marks an address no manufacturer assigned) before the
> radio starts, and only when the eFuse has none, so it never changes a real chip's
> address. `override_mac_address` needs esp-hal's `unstable` feature, which the
> workspace enables. The S3's eFuse has an address in the emulator, and its run prints
> no such line.

### Opening the page from your computer

esp32sim's `--hostfwd` forwards a port of your computer to one of the device's
(Chapter 18):

```text
tools/fw.py s31 run -p ch19-protocols --bin ch19_config_page -- \
    --wifi ssid=lab,psk=lab-pass-2026 --net nat \
    --hostfwd tcp:127.0.0.1:8081-:80 --realtime
```

Open `http://127.0.0.1:8081/` in your browser, or ask with `curl` from another
terminal. A session on the S31, on 8 December 2026 (built with esp-hal 1.2.3),
showing the settings, then the form as a browser posts it with the box unticked, the
settings again, and a limit out of range:

```text
$ curl http://127.0.0.1:8081/api/settings
{"limit":28.0,"armed":true}
$ curl -i -d limit=26.5 http://127.0.0.1:8081/settings
HTTP/1.1 303
Content-Type: text/plain; charset=utf-8
Content-Length: 2
Location: /
Connection: close

/
$ curl http://127.0.0.1:8081/api/settings
{"limit":26.5,"armed":false}
$ curl -i -d "limit=99&armed=on" http://127.0.0.1:8081/settings
HTTP/1.1 400
Content-Type: text/plain; charset=utf-8
Content-Length: 29
Connection: close

limit: between 15 and 45 °C
```

The device's console, meanwhile:

```text
page: no MAC address in eFuse; using 02:4c:41:42:00:03
link: online at 10.0.2.15 after 969 ms
page: the time is 2026-12-08T12:38:39Z
page: serving on http://10.0.2.15/
lab: limit 26.50 °C
lab: disarmed
```

picoserve's status lines carry no reason phrase (`303` with nothing after it), which
HTTP/1.1 allows and every client accepts. The 303's small body, the location and a line
break, is there for clients that ignore redirects. The emulator's summary counts four
connections, all inbound through the forward: `[emu] nat: 4 TCP connections (0
failed, 4 inbound, 1 hostfwd)`.

The page itself, `page/index.html` in the crate, is a form and a table. A few lines
of JavaScript fill the form from `/api/settings` when the page loads and open the live
view, which is the next section.

## WebSockets

HTTP answers questions: the browser asks, the device answers, and the connection is
done. A live view needs the reverse, the device speaking whenever it has a reading.
Polling (asking every second) works, at the cost of a request, a connection and a
server task's time for every reading. A WebSocket keeps one connection open and lets
either side send messages on it at any time.

It starts as an HTTP request, so it passes wherever HTTP does. The browser sends a GET
with `Upgrade: websocket` and a random `Sec-WebSocket-Key`. A server that agrees
answers `101 Switching Protocols` with `Sec-WebSocket-Accept`, a hash of the key, and
from then on both sides send frames on the same connection. The hash proves that the
server understood the request, so that a cache or a server that knows nothing of
WebSockets cannot answer by accident.

### RFC 6455 by hand

picoserve implements the server's side, so the firmware needs none of this. The
chapter writes the two pieces that are not plain bytes anyway, in the logic crate:
the test needs a WebSocket client to talk to picoserve, and a small protocol is a good
example of a logic crate you test against its specification. The accept key is SHA-1
of the client's key and a fixed GUID, in base64:

```rust
/// The GUID every server appends to the client's key (RFC 6455, section 1.3).
const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The `Sec-WebSocket-Accept` a server must answer for the client's
/// `Sec-WebSocket-Key`: the SHA-1 of the key and the GUID, in base64. It
/// proves the server read the request, so a cache or a server that knows
/// nothing of WebSockets cannot answer by accident.
pub fn accept_key(key: &str) -> [u8; 28] {
    let mut sha1 = sha1_smol::Sha1::new();
    sha1.update(key.trim().as_bytes());
    sha1.update(GUID);
    base64(&sha1.digest().bytes())
}

/// Twenty bytes in base64: 27 characters and one `=` of padding.
fn base64(bytes: &[u8; 20]) -> [u8; 28] {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = [b'='; 28];
    // Every three bytes are four characters of six bits; the last group has two
    // bytes, padded with a zero byte, and its fourth character is the `=`.
    for (group, chunk) in bytes.chunks(3).enumerate() {
        let [a, b, c] =
            [0, 1, 2].map(|i| u32::from(chunk.get(i).copied().unwrap_or(0)));
        let bits = a << 16 | b << 8 | c;
        for (i, slot) in out[group * 4..][..=chunk.len()].iter_mut().enumerate() {
            *slot = ALPHABET[usize::try_from(bits >> (18 - 6 * i) & 0x3f).unwrap_or(0)];
        }
    }
    out
}
```

A frame's header is two bytes, then a longer length if the payload is long, then a
mask if the frame comes from a client:

```rust
/// What a frame carries (RFC 6455, section 5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opcode {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

impl From<Opcode> for u8 {
    fn from(opcode: Opcode) -> Self {
        match opcode {
            Opcode::Continuation => 0x0,
            Opcode::Text => 0x1,
            Opcode::Binary => 0x2,
            Opcode::Close => 0x8,
            Opcode::Ping => 0x9,
            Opcode::Pong => 0xa,
        }
    }
}

impl TryFrom<u8> for Opcode {
    type Error = FrameError;

    fn try_from(bits: u8) -> Result<Self, FrameError> {
        Ok(match bits {
            0x0 => Self::Continuation,
            0x1 => Self::Text,
            0x2 => Self::Binary,
            0x8 => Self::Close,
            0x9 => Self::Ping,
            0xa => Self::Pong,
            _ => return Err(FrameError::ReservedOpcode(bits)),
        })
    }
}

/// A frame's header: whether it ends a message, what it carries, the mask a
/// client must apply, and the payload's length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub fin: bool,
    pub opcode: Opcode,
    pub mask: Option<[u8; 4]>,
    pub len: u64,
}

/// Why bytes are not a frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// An opcode RFC 6455 keeps for later use.
    ReservedOpcode(u8),
    /// RSV1 to RSV3 are set, which only a negotiated extension may do.
    ReservedBits,
    /// A control frame (close, ping, pong) longer than 125 bytes or split.
    BadControlFrame,
}

impl Header {
    /// The header as bytes: 2 to 14 of them, in `out`.
    pub fn encode(self, out: &mut [u8; 14]) -> &[u8] {
        out[0] = u8::from(self.fin) << 7 | u8::from(self.opcode);
        let mask_bit = if self.mask.is_some() { 0x80 } else { 0 };
        // The length takes 7 bits up to 125, then 126 and 16 bits, then 127
        // and 64 bits.
        let mut end = match (u8::try_from(self.len), u16::try_from(self.len)) {
            (Ok(short @ 0..=125), _) => {
                out[1] = mask_bit | short;
                2
            }
            (_, Ok(medium)) => {
                out[1] = mask_bit | 126;
                out[2..4].copy_from_slice(&medium.to_be_bytes());
                4
            }
            _ => {
                out[1] = mask_bit | 127;
                out[2..10].copy_from_slice(&self.len.to_be_bytes());
                10
            }
        };
        if let Some(mask) = self.mask {
            out[end..end + 4].copy_from_slice(&mask);
            end += 4;
        }
        &out[..end]
    }

    /// The header at the start of `bytes` and its length, `Ok(None)` if more
    /// bytes are needed to tell.
    pub fn decode(bytes: &[u8]) -> Result<Option<(Self, usize)>, FrameError> {
        let [first, second, rest @ ..] = bytes else {
            return Ok(None);
        };
        if first & 0x70 != 0 {
            return Err(FrameError::ReservedBits);
        }
        let fin = first & 0x80 != 0;
        let opcode = Opcode::try_from(first & 0x0f)?;
        let (len, rest) = match second & 0x7f {
            126 => match rest.split_first_chunk::<2>() {
                Some((len, rest)) => (u64::from(u16::from_be_bytes(*len)), rest),
                None => return Ok(None),
            },
            127 => match rest.split_first_chunk::<8>() {
                Some((len, rest)) => (u64::from_be_bytes(*len), rest),
                None => return Ok(None),
            },
            len => (u64::from(len), rest),
        };
        let control = matches!(opcode, Opcode::Close | Opcode::Ping | Opcode::Pong);
        if control && (len > 125 || !fin) {
            return Err(FrameError::BadControlFrame);
        }
        let (mask, rest) = if second & 0x80 == 0 {
            (None, rest)
        } else {
            match rest.split_first_chunk::<4>() {
                Some((mask, rest)) => (Some(*mask), rest),
                None => return Ok(None),
            }
        };
        let header = Self {
            fin,
            opcode,
            mask,
            len,
        };
        Ok(Some((header, bytes.len() - rest.len())))
    }
}

/// Masks or unmasks a payload: each byte XOR the mask's byte at its position
/// modulo four. A client masks every frame it sends, so that a proxy on the
/// way cannot mistake its bytes for HTTP it would cache.
pub fn apply_mask(mask: [u8; 4], payload: &mut [u8]) {
    payload
        .iter_mut()
        .zip(mask.iter().cycle())
        .for_each(|(byte, mask)| *byte ^= mask);
}
```

The first byte holds the FIN bit (this frame ends a message), three reserved bits that
only a negotiated extension may set, and the opcode: text, binary, close, ping, pong, or
a continuation of a message split over frames. The second byte holds the mask bit and a
length of up to 125; 126 means that two bytes of length follow, 127 eight. Control
frames (close, ping, pong) must be short and whole. A client masks every frame it
sends, with four random bytes XORed over the payload, so that a proxy on the way
cannot mistake the bytes for an HTTP request it would cache; a server never masks.

The RFC gives examples, and the tests use them as they are:

```rust
#[test]
fn the_rfcs_handshake() {
    // RFC 6455, section 1.3.
    assert_eq!(
        &accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        b"s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

#[test]
fn the_rfcs_frames() {
    // RFC 6455, section 5.7: "Hello" unmasked, then masked.
    let (header, len) = Header::decode(&[0x81, 0x05, b'H']).unwrap().unwrap();
    assert_eq!(len, 2);
    assert_eq!(
        header,
        Header {
            fin: true,
            opcode: Opcode::Text,
            mask: None,
            len: 5
        }
    );
    let masked = [
        0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58,
    ];
    let (header, len) = Header::decode(&masked).unwrap().unwrap();
    assert_eq!((header.mask, len), (Some([0x37, 0xfa, 0x21, 0x3d]), 6));
    let mut payload = masked[len..].to_owned();
    apply_mask(header.mask.unwrap(), &mut payload);
    assert_eq!(payload, b"Hello");
    // A fragmented message: "Hel", then "lo" in a continuation.
    let (first, _) = Header::decode(&[0x01, 0x03]).unwrap().unwrap();
    let (last, _) = Header::decode(&[0x80, 0x02]).unwrap().unwrap();
    assert_eq!((first.fin, first.opcode), (false, Opcode::Text));
    assert_eq!((last.fin, last.opcode), (true, Opcode::Continuation));
    // 256 bytes and 64 KiB of binary data: the two longer lengths.
    let header = |len| Header {
        fin: true,
        opcode: Opcode::Binary,
        mask: None,
        len,
    };
    let mut out = [0; 14];
    assert_eq!(header(256).encode(&mut out), [0x82, 0x7e, 0x01, 0x00]);
    assert_eq!(
        header(65_536).encode(&mut out),
        [0x82, 0x7f, 0, 0, 0, 0, 0, 1, 0, 0]
    );
}
```

### Live readings on the page

In picoserve, the `/live` route's handler takes a `WebSocketUpgrade`, which checks the
request's headers, and returns `upgrade.on_upgrade(Live)`, which answers 101 and then
calls `Live::run` with the connection's two halves:

```rust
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
```

Each viewer subscribes to the readings. `READINGS` has room for three subscribers;
past that, the viewer is turned away with close code 1013, "try again later". The loop
is the interesting part. `next_message` waits for a frame from the browser, and its
second argument is a future it races against that wait: here, the next reading.
Whichever comes first wins. A ping from the browser is answered, a close ends the
loop, and a reading becomes a JSON text message. That is a `select` inside picoserve,
and like every `select`, it needs the losing future to be safe to cancel:
`next_message_pure` is, because a reading stays in the channel until it is taken.

### A viewer in the test

The page's test needs a browser. `HttpRequest`, the harness's HTTP client, covers the
page, the API and the form: it sends one request through `Lan::dial` and keeps the
response.

```rust
/// An HTTP client in the test that dials the firmware: it sends one request,
/// keeps the response, and closes once the response is complete. A clone
/// shares the exchange, so the test keeps one to read the response.
#[derive(Clone)]
pub struct HttpRequest {
    state: Rc<RefCell<Exchange>>,
}

/// An HTTP response as the client received it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// Header names in lowercase, with their values.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// The first header called `name`, in lowercase.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}
```

For the live view, the test writes a viewer of its own with the logic crate's frame
code, the same code the RFC's examples checked:

```rust
/// The key a WebSocket client sends, from RFC 6455's example.
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// A WebSocket client in the test, written with the chapter's own frame code:
/// it asks for the upgrade, reads text messages, and after `wanted` of them
/// sends a masked Close and waits for the device's. A clone shares the state.
#[derive(Clone)]
struct Viewer {
    state: Rc<RefCell<ViewerState>>,
}

#[derive(Default)]
struct ViewerState {
    out: Vec<u8>,
    received: Vec<u8>,
    /// The handshake's status and `Sec-WebSocket-Accept`.
    upgraded: Option<(u16, String)>,
    messages: Vec<String>,
    wanted: usize,
    close_sent: bool,
    close_received: bool,
}

impl Viewer {
    fn new(wanted: usize) -> Self {
        let request = format!(
            "GET /live HTTP/1.1\r\nHost: lab-monitor\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: {KEY}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        let state = ViewerState {
            out: request.into_bytes(),
            wanted,
            ..ViewerState::default()
        };
        Self {
            state: Rc::new(RefCell::new(state)),
        }
    }
}

impl ViewerState {
    /// The response's head, once it is complete.
    fn read_head(&mut self) {
        let Some(end) = self.received.windows(4).position(|w| w == b"\r\n\r\n") else {
            return;
        };
        let head = String::from_utf8_lossy(&self.received[..end]).into_owned();
        self.received.drain(..end + 4);
        let status = head.split(' ').nth(1).and_then(|code| code.parse().ok());
        let accept = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-accept"))
            .map(|(_, value)| value.trim().to_owned());
        self.upgraded = Some((status.unwrap_or(0), accept.unwrap_or_default()));
    }

    /// Every complete frame: a text message is kept, a close noted.
    fn read_frames(&mut self) {
        while let Ok(Some((header, at))) = Header::decode(&self.received) {
            let end = at + usize::try_from(header.len).expect("a short frame");
            if self.received.len() < end {
                return;
            }
            let payload: Vec<u8> = self.received.drain(..end).skip(at).collect();
            match header.opcode {
                Opcode::Text => {
                    self.messages.push(String::from_utf8_lossy(&payload).into())
                }
                Opcode::Close => self.close_received = true,
                _ => {}
            }
        }
    }

    /// A Close with status 1000, "normal closure", masked as a client must.
    fn close(&mut self) {
        let mask = [0x37, 0xfa, 0x21, 0x3d];
        let mut payload = 1000u16.to_be_bytes();
        apply_mask(mask, &mut payload);
        let header = Header {
            fin: true,
            opcode: Opcode::Close,
            mask: Some(mask),
            len: 2,
        };
        let mut buffer = [0; 14];
        self.out.extend_from_slice(header.encode(&mut buffer));
        self.out.extend_from_slice(&payload);
        self.close_sent = true;
    }
}

impl Peer for Viewer {
    fn receive(&mut self, data: &[u8]) {
        let mut state = self.state.borrow_mut();
        state.received.extend_from_slice(data);
        if state.upgraded.is_none() {
            state.read_head();
        }
        if state.upgraded.is_some() {
            state.read_frames();
        }
        if state.messages.len() >= state.wanted && !state.close_sent {
            state.close();
        }
    }

    fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.state.borrow_mut().out)
    }

    fn closed(&self) -> bool {
        let state = self.state.borrow();
        state.close_sent && state.close_received
    }
}
```

The viewer asks for the upgrade with the RFC's example key, reads the response's head,
then frames. After the number of messages it wants, it sends a masked close with code
1000, "normal closure", and it is done once the device's close has come back. The test
plays a browser's whole visit:

```rust
#[test]
fn the_page_changes_settings_and_streams_readings() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch19-protocols", "ch19_config_page")?;
        let lan = Lan::new();
        let mut sim = Sim::builder(&firmware).air(air(&lan, EPOCH)).boot()?;
        sim.run_until_console("page: serving", Duration::from_secs(20))?;
        // The server tasks start listening.
        sim.run_for(Duration::from_millis(100))?;

        // The page, then the form as a browser posts it: the box unticked.
        let (page, form) = (
            HttpRequest::get("/"),
            HttpRequest::post_form("/settings", "limit=26.5"),
        );
        lan.dial(80, page.clone());
        lan.dial(80, form.clone());
        sim.run_for(Duration::from_millis(500))?;
        // The settings as JSON, a limit out of range, and a live view.
        let api = HttpRequest::get("/api/settings");
        let refused = HttpRequest::post_form("/settings", "limit=99&armed=on");
        let viewer = Viewer::new(3);
        lan.dial(80, api.clone());
        lan.dial(80, refused.clone());
        lan.dial(80, viewer.clone());
        sim.run_for(Duration::from_secs(4))?;

        let page = page.response().expect("the page");
        assert_eq!(page.status, 200, "{chip}");
        assert!(
            page.text()
                .contains("<form method=\"post\" action=\"/settings\">")
        );
        let form = form.response().expect("the form's answer");
        assert_eq!(
            (form.status, form.header("location")),
            (303, Some("/")),
            "{chip}"
        );
        let api = api.response().expect("the settings");
        assert_eq!(
            api.header("content-type"),
            Some("application/json"),
            "{chip}"
        );
        assert_eq!(api.text(), r#"{"limit":26.5,"armed":false}"#, "{chip}");
        let refused = refused.response().expect("the refusal");
        assert_eq!(refused.status, 400, "{chip}");
        assert!(
            refused.text().starts_with("limit: "),
            "{chip}: {}",
            refused.text()
        );

        let state = viewer.state.borrow();
        let (status, accept) = state.upgraded.clone().expect("an upgrade");
        assert_eq!(
            (status, accept.as_bytes()),
            (101, &accept_key(KEY)[..]),
            "{chip}"
        );
        assert!(state.messages.len() >= 3, "{chip}: {:?}", state.messages);
        for message in &state.messages {
            let report: Report = serde_json::from_str(message).expect("a report");
            assert!(u64::from(report.time) > EPOCH, "{chip}: {report:?}");
        }
        assert!(state.close_received, "{chip}");

        let console = sim.program_lines();
        for line in [
            "lab: limit 26.50 °C",
            "lab: disarmed",
            "page: the viewer left",
        ] {
            assert!(
                console.contains(&line.to_owned()),
                "{chip}: {line}\n{console:#?}"
            );
        }
    }
    Ok(())
}
```

The page and the form go first, with the box unticked; then the API, which must show
the form's values, a post with a limit out of range, and the viewer, in parallel. The
assertions check each answer's status and headers, that the accept key is the one the
RFC computes, that every message is a report from after the network's epoch, and that
the lab and the page saw it all. It passes on both chips.

## MQTT: telemetry to a broker

Chapter 18's telemetry was one TCP connection to one collector, with its own line
format. MQTT puts a broker in the middle. A device publishes messages on topics,
which are names like `lab/bench-3/readings`; other programs subscribe to topics, and
the broker delivers each message to every subscriber whose filter matches. The device
dials out to the broker, so it needs no inbound port and works behind any router, and
it does not know or care who reads its data: a dashboard, a logger and an alarm can
all subscribe to the same stream.

A few ideas carry the rest of the protocol:

- **QoS** (quality of service), per message. At QoS 0 a message is sent once and may
  be lost. At QoS 1 the receiver acknowledges it with a PUBACK, and a sender that
  reconnects without the acknowledgment sends the message again, marked as a duplicate
  (DUP), so it arrives at least once, perhaps twice. QoS 2 adds a second exchange for
  exactly once, which few devices need.
- **Retained messages.** The broker keeps the last retained message of a topic and
  gives it to every new subscriber at once. It is how a topic holds a state, such as
  "online", rather than an event.
- **The keep-alive.** The client promises to send something at least this often,
  pinging when it has nothing to say. A broker that hears nothing for one and a half
  periods counts the client as gone.
- **The will.** At connect, the client may leave a message for the broker to publish
  if the connection ends without a DISCONNECT. A device that loses power cannot say
  goodbye; its will says it for it.
- **Sessions.** The broker keeps a client's subscriptions, and its QoS 1 messages in
  flight, across connections, for as long as the client asked. A client that
  reconnects says whether it wants a clean start or its old session.

The Lab Monitor's topics, in the logic crate:

```rust
/// The topics of one device, under `lab/<device>/`:
///
/// - `readings`: one JSON report per reading, at least once (QoS 1);
/// - `status`: `online`, retained; the will sets `offline` when the device
///   vanishes;
/// - `settings`: the settings as JSON, retained, after every change;
/// - `set/<setting>`: what the device subscribes to, `set/limit` with `26.5`
///   or `set/armed` with `false`.
#[derive(Clone, Copy, Debug)]
pub struct Topics<'a> {
    device: &'a str,
}

impl<'a> Topics<'a> {
    pub const fn new(device: &'a str) -> Self {
        Self { device }
    }

    pub fn readings(&self) -> Topic {
        self.topic("readings")
    }

    pub fn status(&self) -> Topic {
        self.topic("status")
    }

    pub fn settings(&self) -> Topic {
        self.topic("settings")
    }

    /// The filter the device subscribes to: every setting, `+` matching one
    /// level of the topic.
    pub fn commands(&self) -> Topic {
        self.topic("set/+")
    }

    /// The command a message on one of the device's `set/` topics carries.
    pub fn command(
        &self,
        topic: &str,
        payload: &[u8],
    ) -> Result<Command, CommandError> {
        let setting = topic
            .strip_prefix("lab/")
            .and_then(|rest| rest.strip_prefix(self.device))
            .and_then(|rest| rest.strip_prefix("/set/"))
            .ok_or(CommandError::UnknownSetting)?;
        settings::command(setting, payload)
    }

    fn topic(&self, leaf: &str) -> Topic {
        let mut topic = Topic::new();
        write!(topic, "lab/{}/{leaf}", self.device)
            .expect("a device name under 40 bytes");
        topic
    }
}
```

Readings are events, each of which matters, so they go at QoS 1. The status and the
settings are states, retained, so that a dashboard that starts later sees the latest at
once. Commands arrive on `set/+`, where `+` matches one level of the topic. `command`
accepts only the device's own `set/` topics: a broker delivers whatever matches the
filter, and a device should check anyway.

### A broker of the book's own

Any MQTT 5 broker works with the firmware, Mosquitto among them, on your computer or on
the lab's server. The book's runs use `lab-broker`, a small broker in `code/host/`,
because the tests need what a production broker does not offer: one that runs inside
the test in emulated time, keeps a record of every message, and loses a message when
the test asks it to.

```rust
/// An MQTT 5 broker for one lab: QoS 0 and 1, retained messages, wills,
/// sessions that outlive a connection, and `+` and `#` in filters. It keeps
/// no messages for a client while it is away, and it offers no QoS 2, no
/// topic aliases and no authentication. A clone shares the same broker.
#[derive(Clone, Default)]
pub struct Broker {
    state: Rc<RefCell<State>>,
}

/// An application message the broker accepted: from a client, from a will,
/// or from the broker's own [`Broker::publish`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The client that sent it, or `None` for the broker's own.
    pub from: Option<String>,
    pub topic: String,
    pub payload: Vec<u8>,
    pub qos: u8,
    pub retain: bool,
    /// Sent again after a reconnection: the client's DUP flag.
    pub dup: bool,
}
```

Its heart is two functions. `connect` handles a client's CONNECT, including the
takeover of a session from an older connection and the clean start:

```rust
fn connect(&mut self, id: usize, connect: Connect<'_>) {
    if connect.version != 5 || connect.client.is_empty() {
        self.send(id, &packet::connack(false, reason::UNSUPPORTED_VERSION));
        return self.close(id, "not an MQTT 5 client with a name".into());
    }
    let client = connect.client.to_owned();
    // A client that connects again takes its session over from the
    // connection it had, which the broker closes as if it had broken.
    let previous = self.sessions.get(&client).and_then(|session| session.link);
    if let Some(previous) = previous.filter(|&previous| previous != id) {
        self.send(previous, &packet::disconnect(reason::SESSION_TAKEN_OVER));
        self.close(previous, "taken over".into());
    }
    if connect.clean_start {
        self.sessions.remove(&client);
    }
    let present = self.sessions.contains_key(&client);
    let session = self.sessions.entry(client.clone()).or_insert(Session {
        filters: Vec::new(),
        expiry: 0,
        link: None,
    });
    session.expiry = connect.session_expiry;
    session.link = Some(id);
    let link = self.links.get_mut(&id).expect("an open connection");
    link.client = Some(client.clone());
    link.will = connect.will;
    let will = match &link.will {
        Some(will) => format!("will on {}", will.topic),
        None => "no will".to_owned(),
    };
    self.note(format!(
        "{client} connected: keep-alive {} s, session {}, {will}",
        connect.keep_alive,
        if present { "resumed" } else { "new" }
    ));
    self.send(id, &packet::connack(present, reason::SUCCESS));
}
```

and `accept` handles every message, retained or not, delivered at the lower of the
message's QoS and the subscriber's:

```rust
/// Keeps a message if it is retained, and sends it to every connected
/// client with a matching filter, at the lower of the two QoS levels.
fn accept(&mut self, by: &str, message: Message) {
    self.note(format!("{by} {message}"));
    if message.retain {
        if message.payload.is_empty() {
            self.retained.remove(&message.topic);
        } else {
            self.retained
                .insert(message.topic.clone(), message.payload.clone());
        }
    }
    let deliveries: Vec<(usize, u8)> = self
        .sessions
        .values()
        .filter_map(|session| {
            let qos = session
                .filters
                .iter()
                .filter(|(filter, _)| packet::matches(filter, &message.topic))
                .map(|&(_, qos)| qos)
                .max()?;
            Some((session.link?, qos.min(message.qos)))
        })
        .collect();
    for (link, qos) in deliveries {
        let packet = (qos > 0).then(|| self.packet_id());
        // Retained is set only on messages sent because of a subscription.
        let bytes =
            packet::publish(&message.topic, packet, false, &message.payload);
        self.send(link, &bytes);
    }
    self.messages.push(message);
}
```

Its connections are `Peer`s as they are, so the harness puts the broker in a `Lan` with
one line. Its `main` puts it on a real port, and turns each line you type, a topic and
a payload, into a message from the broker:

```rust
use std::io::{self, BufRead, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use lab_broker::{Broker, Connection};

fn main() -> io::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:1883".to_owned());
    let listener = TcpListener::bind(&address)?;
    listener.set_nonblocking(true)?;
    println!("broker: listening on {address}");

    // The broker is single-threaded: the console's lines come to it.
    let (typed, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if typed.send(line).is_err() {
                break;
            }
        }
    });

    let broker = Broker::new();
    let mut clients: Vec<(TcpStream, Connection)> = Vec::new();
    let mut printed = 0;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(true)?;
                clients.push((stream, broker.connect()));
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
        }
        for line in lines.try_iter() {
            match line.split_once(' ') {
                Some((topic, payload)) => broker.publish(topic, payload.as_bytes()),
                None => println!("broker: type a topic, a space and a payload"),
            }
        }
        // Each connection's bytes in, the broker's answers out; a connection
        // that ended, on either side, leaves the list.
        clients.retain_mut(|(stream, connection)| exchange(stream, connection));
        let log = broker.log();
        for line in &log[printed..] {
            println!("broker: {line}");
        }
        printed = log.len();
        thread::sleep(Duration::from_millis(5));
    }
}

/// Moves one connection's waiting bytes both ways; false once it has ended.
fn exchange(stream: &mut TcpStream, connection: &mut Connection) -> bool {
    let mut buffer = [0; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => return false,
            Ok(len) => connection.receive(&buffer[..len]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
            Err(_) => return false,
        }
    }
    let out = connection.take();
    if !out.is_empty() && stream.write_all(&out).is_err() {
        return false;
    }
    !connection.closed()
}
```

### rust-mqtt's client

rust-mqtt is an MQTT 5 client for embedded-io-async's traits, which embassy-net's
`TcpSocket` implements. Its limits are const generics, so the client's size is known
at compile time:

```rust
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
```

The `Session` is what the client keeps across connections: the identifiers of QoS 1
messages in flight in each direction. Received packets need a buffer each, and the
client takes them from a buffer provider. `AllocBuffer` gives each packet its own
allocation from the heap, freed when the packet is handled: rust-mqtt's `alloc` feature
is the reason. The alternative, `BumpBuffer`, takes slices of one fixed buffer and
must be reset between packets with an `unsafe` call, a promise that nothing still
borrows from it. For packets of a hundred bytes, a heap that the radio needs anyway is
the simpler choice: the S31's heap peak in this chapter's run, 55,332 bytes, is
Chapter 18's to the byte.

rust-mqtt's errors borrow from the client, so they cannot outlive it. The program keeps
what it acts on in a type of its own:

```rust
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
```

### A backlog and a collector

The readings flow as in Chapter 18: a task moves each reading into a backlog, and the
publisher takes the oldest from it. A reading leaves the backlog only when the broker
has acknowledged it.

```rust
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
```

This is the stricter rule that Chapter 18 promised. There, TCP's acknowledgment proved
only that the collector's computer had the bytes. Here the PUBACK comes from the
broker, after it accepted the message.

### Connecting

A session with the broker begins with CONNECT:

```rust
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
```

The will is `offline`, retained on the status topic at QoS 1. The keep-alive is 10
seconds. The session should live for 300 seconds after the connection ends, so that a
device back within five minutes finds its subscription and its message in flight
still there. Only the first connection asks for a clean start, so a reconnection
resumes the session, and the broker's CONNACK says whether it did: `session_present`.

### Announcing

```rust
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
```

Each connection publishes the status and the settings again, retained, which replaces
whatever the will left. They are states, published again on every connection, so QoS 0
is enough. Then it subscribes to the commands at QoS 1, so that a command sent while
the device is connected arrives at least once.

### Picking up where it stopped

```rust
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
```

A QoS 1 message is the sender's responsibility until its PUBACK arrives. If the
connection broke in between, the sender cannot know whether the broker got the message,
so it sends it again, with the same packet identifier and the DUP flag, which tell the
broker and any reader that this may be a copy. rust-mqtt keeps the identifier in its
session but leaves the resending to the application, which still has the message: here,
the oldest reading in the backlog. If the broker did not keep the session, the
identifier means nothing to it anymore, and the reading goes out as new in the loop
below. Either way, the reading is not lost, and at worst it arrives twice: that is what
"at least once" means, and a reader that cares deduplicates by the report's time.

### The loop

```rust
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
```

The loop keeps one reading in flight: it publishes the oldest when nothing is in
flight, and otherwise waits for whichever of four things comes first. A packet from the
broker: a PUBACK for the reading in flight removes it from the backlog, a PUBLISH on a
`set/` topic becomes a command for the lab, and a SUBACK confirms the subscription. A
new reading: back to the top, which sends it if nothing is in flight. A change of the
settings, from the page or from MQTT itself: they are published again, retained. And
the ping's ticker, at half the keep-alive, or the request to stop, which sends
`offline` by hand and a DISCONNECT, after which the broker discards the will.

One reading in flight at a time is slower than MQTT allows: a client may have many
QoS 1 messages in flight, and rust-mqtt's limit is a const generic, `SEND_MAXIMUM`,
which is 1 in the `Mqtt` type above. It is also simple to reason about: the
acknowledged reading is always the backlog's oldest, and after a reconnection there is
exactly one reading to send again. At one reading a second, the broker's round trip is
never the limit.

The `select4` has a subtlety that Chapter 6 warned about: when one future wins, the
others are dropped. Each of the four must be safe to cancel, losing nothing if dropped
halfway. `NEW_READING.wait()`, `state.changed()` and the ticker are. Reading a packet is
not: a packet half read would leave the connection out of step. rust-mqtt splits the
reading in two for this reason. `poll_header` reads the packet's fixed header and is
documented as safe to cancel; `poll_body` reads the rest and is not, so the loop calls
it outside the `select`, once a header has won.

### Reconnecting

```rust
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
```

The publisher is Chapter 18's sender with MQTT inside. It resolves the broker, connects
with its own deadline, and says why the readings wait once for each new reason rather
than every two seconds: a name that has no address, which is what `localhost` gets
from a real network's DNS, or a refusal. `Option::replace` hands back the reason it
replaces, so a reason is printed only when it is not the last one again. Once
connected, it sets the socket's timeout to 15 seconds, one and a half keep-alive
periods: the device pings every 5 seconds, so 15 seconds without a byte from the broker
means that the connection is dead, even if no error says so. The session runs until it
fails or stops; a failure aborts the socket and tries again after a second, with the
`Carry` that remembers the session and the reading in flight.

`STOP` is a `Signal`, and two places look at it. Between sessions, `signaled` checks it
without taking it. During a session, `STOP.wait()` takes it, and the session says
goodbye and returns `Ok`, after which the publisher returns too. A version of this
function that looped on `while !STOP.signaled()` alone reconnected after its own
goodbye, since the wait had taken the signal.

### The program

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
```

`main` runs the publisher beside `finish`, which waits for the lab's last reading and
then for every reading to be acknowledged or dropped before it signals `STOP`. The
backlog alone cannot say when the run is over: the lab signals its last reading before
the collecting task has moved it into the backlog, so for a moment the backlog is empty
with a reading still on its way.

Start the broker in one terminal, the firmware in another:

```text
cargo run -p lab-broker
tools/fw.py s31 run -p ch19-protocols --bin ch19_mqtt_telemetry -- \
    --wifi ssid=lab,psk=lab-pass-2026 --net nat --realtime \
    --exit-on "mqtt: done"
```

After a few readings, type a command into the broker's terminal: a topic, a space and
a payload, `lab/bench-3/set/limit 29.5`. The S31's console, on 8 December 2026, built
with esp-hal 1.2.3 (with esp-hal 1.3 the heap peak is 55,332 bytes, as in the tests):

```text
mqtt: 20 readings for localhost:1883 as bench-3
link: online at 10.0.2.15 after 969 ms
mqtt: the time is 2026-12-08T12:37:05Z
mqtt: connected to localhost at 2096 ms, session new
mqtt: subscribed to lab/bench-3/set/+
lab: limit 29.50 °C
mqtt: 20 acknowledged, 0 waiting, 0 dropped; heap peak 52936 bytes
mqtt: done
```

and the broker's, with the middle readings left out:

```text
broker: listening on 127.0.0.1:1883
broker: bench-3 connected: keep-alive 10 s, session new, will on lab/bench-3/status
broker: bench-3 published lab/bench-3/status (QoS 0, retained): online
broker: bench-3 published lab/bench-3/settings (QoS 0, retained): {"limit":28.0,"armed":true}
broker: bench-3 subscribed to lab/bench-3/set/+
broker: bench-3 published lab/bench-3/readings (QoS 1): {"time":1796733424,"temperature":21.42,"humidity":44.24,"pressure":1013.14,"current":116.57}
...
broker: bench-3 published lab/bench-3/readings (QoS 1): {"time":1796733427,"temperature":21.6,"humidity":44.18,"pressure":1013.07,"current":117.92}
broker: sent lab/bench-3/set/limit (QoS 1): 29.5
broker: bench-3 published lab/bench-3/settings (QoS 0, retained): {"limit":29.5,"armed":true}
broker: bench-3 published lab/bench-3/readings (QoS 1): {"time":1796733428,"temperature":21.57,"humidity":44.46,"pressure":1013.11,"current":115.94}
...
broker: bench-3 pinged
...
broker: bench-3 published lab/bench-3/readings (QoS 1): {"time":1796733443,"temperature":21.74,"humidity":45.38,"pressure":1012.88,"current":120.44}
broker: bench-3 published lab/bench-3/status (QoS 0, retained): offline
broker: bench-3 disconnected
```

The first reading's time, 12:37:04, is a second before "the time is": as in Chapter 18,
the reading kept its uptime and got its time when it was sent. The command went from
the broker to the device, from the device to the lab, and back out as the retained
settings, within the same second. The emulator counts 2,746 bytes out for twenty
readings, the session's packets and three pings, against 316 in.

The golden run has no broker to reach. The connection is refused, the readings wait,
and after the last one the backlog has kept 16 and dropped 4:

```text
mqtt: localhost:1883 refused; readings wait
mqtt: 0 acknowledged, 16 waiting, 4 dropped; heap peak 55332 bytes
```

## Putting it together: a broker that loses a message

The run above went well, which proves little. The test makes it go badly, at the worst
moment for a QoS 1 message: the broker loses a reading and drops the connection it came
on, so that the device has sent the reading and never hears back.

```rust
#[test]
fn every_reading_arrives_once_a_lost_one_is_sent_again() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch19-protocols", "ch19_mqtt_telemetry")?;
        let broker = Broker::new();
        let server = broker.clone();
        let lan = Lan::new().serve(1883, move || Box::new(server.connect()));
        let mut sim = Sim::builder(&firmware).air(air(&lan, EPOCH)).boot()?;
        sim.run_until_console("mqtt: subscribed", Duration::from_secs(20))?;

        // A dashboard sets the limit; then the broker loses the next reading
        // and drops the connection it came on.
        broker.publish("lab/bench-3/set/limit", b"29.5");
        broker.drop_next_publish(READINGS);
        if let Err(error) = sim.run_until_console("mqtt: done", Duration::from_secs(40))
        {
            // What the broker saw tells where a stalled run stopped.
            eprintln!("{chip}: the broker's log:\n{}", broker.log().join("\n"));
            return Err(error);
        }

        let console = sim.program_lines();
        let messages = broker.messages();
        let log = broker.log().join("\n");
        assert!(
            console.contains(&"lab: limit 29.50 °C".to_owned()),
            "{chip}\n{console:#?}"
        );
        let summary = "mqtt: 20 acknowledged, 0 waiting, 0 dropped;";
        assert!(
            console.iter().any(|line| line.starts_with(summary)),
            "{chip}\n{console:#?}"
        );

        // Twenty readings, a second apart, in order: the lost one again, with DUP.
        let reports: Vec<Report> = payloads(&messages, READINGS)
            .iter()
            .map(|json| serde_json::from_str(json).expect("a report"))
            .collect();
        assert_eq!(reports.len(), 20, "{chip}\n{log}");
        assert!(
            reports
                .windows(2)
                .all(|pair| pair[1].time == pair[0].time + 1),
            "{chip}"
        );
        let again = messages.iter().filter(|message| message.dup).count();
        assert_eq!(again, 1, "{chip}\n{log}");

        // The status: online, the will's offline when the connection broke,
        // online again, and offline said on the way out.
        assert_eq!(
            payloads(&messages, STATUS),
            ["online", "offline", "online", "offline"],
            "{chip}\n{log}"
        );
        assert_eq!(
            broker.retained(SETTINGS),
            Some(br#"{"limit":29.5,"armed":true}"#.to_vec()),
            "{chip}"
        );
    }
    Ok(())
}
```

The broker runs inside a `Lan` on port 1883. Once the device has subscribed, the test
publishes a command, then arms the fault: `drop_next_publish` makes the broker discard
the next message on the readings topic and close the connection without a word, as a
broker that crashed would. The S31's console:

```text
mqtt: 20 readings for localhost:1883 as bench-3
link: online at 10.0.2.15 after 969 ms
mqtt: the time is 2026-12-01T00:00:02Z
mqtt: connected to localhost at 1972 ms, session new
mqtt: subscribed to lab/bench-3/set/+
lab: limit 29.50 °C
mqtt: connection lost at 2030 ms: network: NotConnected
mqtt: connected to localhost at 3032 ms, session resumed
mqtt: sent the unacknowledged reading again, packet 1
mqtt: subscribed to lab/bench-3/set/+
mqtt: 20 acknowledged, 0 waiting, 0 dropped; heap peak 55332 bytes
mqtt: done
```

and the beginning of the broker's log, which the test prints when it fails:

```text
bench-3 connected: keep-alive 10 s, session new, will on lab/bench-3/status
bench-3 published lab/bench-3/status (QoS 0, retained): online
bench-3 published lab/bench-3/settings (QoS 0, retained): {"limit":28.0,"armed":true}
bench-3 subscribed to lab/bench-3/set/+
bench-3 published lab/bench-3/readings (QoS 1): {"time":1796083201,"temperature":21.42,"humidity":44.24,"pressure":1013.14,"current":116.57}
sent lab/bench-3/set/limit (QoS 1): 29.5
bench-3 published lab/bench-3/settings (QoS 0, retained): {"limit":29.5,"armed":true}
bench-3: lost a message on lab/bench-3/readings
closed bench-3's connection: dropped by the test
bench-3's will published lab/bench-3/status (QoS 1, retained): offline
bench-3 connected: keep-alive 10 s, session resumed, will on lab/bench-3/status
bench-3 published lab/bench-3/status (QoS 0, retained): online
bench-3 published lab/bench-3/settings (QoS 0, retained): {"limit":29.5,"armed":true}
bench-3 subscribed to lab/bench-3/set/+
bench-3 published lab/bench-3/readings (QoS 1, again): {"time":1796083202,"temperature":21.44,"humidity":44.17,"pressure":1013.13,"current":118.4}
bench-3 published lab/bench-3/readings (QoS 1): {"time":1796083203,"temperature":21.58,"humidity":44.28,"pressure":1013.28,"current":118.17}
```

Every part of the section above shows up. The connection ended without a DISCONNECT,
so the broker published the will at once, and anyone watching the status saw
`offline`. The device noticed when its next read failed, waited a second, and
connected again without a clean start; the broker still had the session, and the
CONNACK said so. The device then sent the reading at 00:00:02 again, with packet
identifier 1 and the DUP flag (`again` in the log), and the run went on. The test
checks it all: twenty reports a second apart in order, exactly one marked as a copy,
the status going `online`, `offline`, `online`, `offline`, and the settings retained
with the command's limit. The S3 gives the same result, with its own timing.

## Choosing a protocol

Each protocol answers a different question, and the Lab Monitor uses most of them:

| Protocol | Who dials | What it costs here | Good for |
| --- | --- | --- | --- |
| HTTP server | a browser dials the device | 4 KiB of buffers per task, no heap | configuration, a small API |
| HTTP client | the device dials a server | 2 KiB of sockets and a response buffer | fetching documents |
| MQTT | the device dials a broker | 2 KiB of sockets, a heap buffer per packet | telemetry, commands, many readers |
| WebSocket | a browser, on an HTTP connection | one server task while the page is open | a live view in one page |
| TLS 1.3 | under any of them | 20 KiB of records, 132 to 145 KB of flash | anything that leaves the bench |

Raw TCP, Chapter 18's line format, belongs in this table only for two programs you own
at both ends. MQTT adds very little to it and buys a broker, retained state, wills and
acknowledgments that come from the application.

The question that settles most choices is who dials. A device on a home or office
network can almost always dial out, and can rarely be dialed: the router does not
forward ports to it, and should not. That makes MQTT, where the device dials the
broker, the natural choice for telemetry and for commands, and leaves the HTTP server
for the local network, where a person with a browser stands next to the device. A
WebSocket is the right live view for that one page, and MQTT the right one for many
readers anywhere: a dashboard subscribes to the broker, not to the device.

What the four programs weigh: flash as the application image espflash makes (less the
padding it adds on the S3 to align segments, which changes from build to build), and
static RAM as `.data` and `.bss` in `size -A` (the 32 KiB heap region among them):

| Program | S3 flash | S3 RAM | S31 flash | S31 RAM |
| --- | --- | --- | --- | --- |
| `ch19_serialize` | 154,524 | 23,796 | 170,144 | 23,700 |
| `ch19_fetch` | 670,816 | 94,552 | 717,152 | 102,844 |
| `ch19_mqtt_telemetry` | 610,560 | 67,856 | 672,272 | 76,172 |
| `ch19_config_page` | 575,424 | 83,280 | 635,680 | 91,580 |
| `ch18_tcp_telemetry` | 486,680 | 64,352 | 551,728 | 72,668 |

Chapter 18's telemetry program is the baseline: Wi-Fi, embassy-net, DHCP, DNS and SNTP.
MQTT with JSON adds about 120 KB of flash to it on both chips, and 3.4 KiB of RAM. The
fetch, with HTTP and TLS, adds the most RAM, almost all of it the record buffers. All
of them fit the 4 MB factory partition several times over.

## The Lab Monitor

This chapter gives the Lab Monitor its protocols, in the shape the later chapters build
on:

- **Telemetry over MQTT**: every reading at QoS 1, out of a backlog that lets go of a
  reading only when the broker has it; the status with a will; the settings retained;
  commands on `set/+`.
- **The configuration page**: the form, the JSON API and the live view, with the lab
  behind `COMMANDS`, `STATE` and `READINGS`, so that the page and MQTT change the same
  settings the same way.
- **TLS** for anything off the bench, with one trust anchor, the network's time, and a
  verifier that refuses impostors and expired certificates.
- **serde-json-core** for every message, and postcard for what only the device reads.

The settings that the page and MQTT change live in RAM here, and are lost at a reset.
Chapter 21 stores the Lab Monitor's settings in flash with postcard, and in Chapter 25
the page writes through it. The late frames that the handshake causes are Chapter 22's
case study, which fixes them. Chapter 23's firmware update downloads its image over
this chapter's HTTP, streamed.

## On a board

- **The servers' addresses.** Build with `LAB_SERVER`, `LAB_BROKER` and `LAB_DEVICE`
  set: the server's and the broker's names or addresses on the Wi-Fi network, and a
  name for the device that no other device uses. Start `lab-broker 0.0.0.0:1883` or a
  broker of your own, and check that your computer's firewall lets the connections in.
- **A certificate for the server's real name.** The lab's CA signs `localhost` only.
  For a server on the network, make a certificate with the server's name (rcgen in
  `lab-certs` takes a list of names), or use a server with a certificate from a public
  CA and give the device that CA's certificate, or the intermediate that signed the
  server's, as its anchor.
- **The time first.** A real board boots knowing nothing of the date, and embedded-tls
  skips the validity check until `WallTime` is set. Synchronize before the first
  handshake, and decide what the device does when SNTP is unreachable.
- **The handshake's duration.** Measure it on the board, at 240 MHz on the S3 and 320
  MHz on the S31, with the same line of `ch19_fetch`, and compare it with the emulated
  320 and 132 ms. The ticker's lateness is the number Chapter 22 must beat.
- **A real broker.** Mosquitto and the cloud brokers keep sessions and retained
  messages as `lab-broker` does, but they enforce limits it does not: a maximum packet
  size, a maximum keep-alive, and client names unique per broker. A second device with
  the same name takes the first one's session over, and the two then disconnect each
  other in turn.
- **The page on the real network.** A browser on the same Wi-Fi opens
  `http://<the device's address>/`; the address is in the console's `page: serving`
  line. Nothing forwards a port from outside, and nothing should.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), built for a
> home router's network, `ch19_serialize` printed the same encodings, byte for byte, and
> took 838, 16,667 and 24,183 µs for its 1,000 encodings, against 597, 11,925 and 16,855
> in esp32sim. The networked programs joined, and set their clocks from a real time
> server, but kept the book's `localhost` for the server and the broker, which the
> router's DNS does not know: `ch19_fetch` reported `Dns` for both requests, and
> `ch19_config_page` served its page at the board's address. `ch19_mqtt_telemetry`
> printed "mqtt: localhost has no address; readings wait" and kept its readings, 16
> waiting and 4 dropped, as in esp32sim; in the board's first runs it had retried in
> silence, and that line is the fix they led to. The handshake, a real broker and a
> browser on the page wait for servers on the network.

## Common pitfalls

- **Dropping a socket.** embassy-net's `TcpSocket` sends nothing when it is dropped,
  neither a FIN nor a reset, and the other side keeps a half-open connection. Call
  `close` or `abort`, then `flush`, before the socket goes out of scope.
- **Canceling a read that is not cancel-safe.** In a `select`, the losing future is
  dropped. rust-mqtt's `poll_header` survives that, and its `poll_body` does not;
  embedded-tls does not promise it for its reads at all. Put only cancel-safe futures in
  a `select`, and finish the rest outside it.
- **A record buffer that is too small.** TLS records from a server may be 16 KiB; a
  smaller read buffer works with some servers and fails with others. Give it 16,640
  bytes, or ask for smaller records and test against the real server.
- **TLS before the time.** With no time, embedded-tls checks no validity at all, so an
  expired certificate passes. Synchronize first.
- **An `UnsecureProvider` left in.** It makes TLS work against any server, which is
  the problem. Search for it before shipping.
- **The emulator's random numbers in real keys.** The emulated S31's generator gives
  the same numbers in every run. Never create a device's long-lived key in the emulator.
- **Expecting a TLS alert.** embedded-tls closes without an alert when it refuses a
  certificate. The server's log shows a broken connection, not a reason; the reason is
  on the device's console.
- **The heap for a report.** A report has a known maximum size. serde-json-core into a
  `heapless::String` costs no allocation and can fail only in one way, which you test.
- **Borrowed strings with escapes.** serde-json-core cannot unescape into a borrowed
  `&str`. Deserialize into `heapless::String` when the text must be exact.
- **Counting on QoS 1 for "exactly once".** A reading sent again after a lost PUBACK
  may arrive twice. Readers deduplicate, here by the report's time.
- **Resending on the same connection.** MQTT 5 allows a QoS 1 message to be sent again
  only after a reconnection, and rust-mqtt leaves it to you. Keep the message until its
  PUBACK, and send it again on the next connection.
- **A clean start on every connection.** It throws the session away, with the
  subscription and the message in flight. Ask for it once, the first time.
- **Too few server tasks.** Each open WebSocket holds one of picoserve's tasks for as
  long as the page is open, and a connection that finds no listening task is refused.
- **No address in the emulated S31's eFuse.** Without a board it holds none, and
  inbound connections need a MAC address the NAT can send to; set one before the radio
  starts, only when the eFuse has none.

## Summary

- serde separates what a type contains from how it is encoded. postcard is compact and
  fast for programs you own at both ends; serde-json-core writes JSON into a fixed
  buffer with no heap; serde_json with `alloc` is the familiar API at the cost of an
  allocation. JSON costs 32 to 40 KB of flash with either crate, and twenty times
  postcard's time.
- reqwless is an HTTP client over embassy-net's TCP and DNS. Its response buffer holds
  the head and, with `read_to_end`, the body; a large body is read in pieces.
- embedded-tls opens TLS 1.3 without a heap. The device supplies a trust anchor, random
  numbers and the time, and 20 KiB of record buffers. The verifier refuses an impostor
  and an expired certificate, silently. The handshake computes for 132 ms on the
  emulated S31 and 320 ms on the S3 without yielding, and other tasks wait.
- picoserve serves a page, a JSON API and a form from a router of async handlers, with
  a task per connection. A WebSocket upgrades one of those connections and streams
  readings to the page.
- MQTT puts a broker between the device and its readers. QoS 1, a backlog, a session
  that outlives the connection, and resending with DUP make every reading arrive; a
  will announces a device that vanished; retained messages hold its state.
- The harness's `Lan` runs servers and clients inside the test, in emulated time:
  files over HTTP, TLS with rustls, the lab's broker, and a WebSocket viewer written
  with the logic crate's frames.

## Exercises

1. **Settings as JSON.** Add a `POST /api/settings` route that takes
   `{"limit":26.5,"armed":false}` and changes the settings, and test it with an
   `HttpRequest` in the page's test.
   *Hint:* picoserve's `json` feature is off, because it depends on serde-json-core
   0.6; take the body as `&[u8]`, which picoserve extracts, and parse it with
   `serde_json_core::from_slice::<Settings>`. The harness's `HttpRequest::post_form`
   sends a form; a request with another content type needs a constructor of its own.

2. **Postcard over MQTT.** Publish each reading as postcard on a second topic,
   `lab/bench-3/readings/postcard`, beside the JSON, and compare the bytes on the air.
   *Hint:* the broker's `Message` keeps the payload's bytes, so the test decodes them
   with `postcard::from_bytes::<Report>`. The emulator's `[emu] nat:` line counts the
   bytes out with and without the second topic.

3. **Four viewers.** Make the page serve four live views at once, and write the test
   that opens them.
   *Hint:* three numbers must grow together: `WEB_TASKS`, the stack's sockets (which
   follow it), and `READINGS`'s subscribers, the `3` in its type. Each task costs
   4 KiB of buffers and a TCP socket's; measure the static RAM before and after.

4. **MQTT over TLS.** Connect to the broker on port 8883 through TLS, with the lab's CA.
   *Hint:* a `TlsConnection` implements embedded-io-async's `Read` and `Write`, so
   rust-mqtt takes it as its network. In the test,
   `Lan::new().serve(8883, move || tls.wrap(Box::new(server.connect())))` puts the
   broker behind the harness's TLS server. Then think about `poll_header` in the
   `select`: it is cancel-safe only if the network's reads are, and embedded-tls does
   not promise that. `TlsConnection::split` gives a reader and a writer for two tasks.

5. **Settings that survive the broker.** At start-up, before it publishes its
   settings, let the device subscribe to its own retained `settings` topic and take the
   values it finds there, so that a device reset keeps the limit until Chapter 21
   stores it in flash.
   *Hint:* `lab-broker` sends the retained messages that match a new subscription at
   once, flagged as retained. Subscribe, wait for the PUBLISH or a short timeout, send
   the commands to the lab, then publish as before. In the test, publish the retained
   settings with the broker before the device connects.
