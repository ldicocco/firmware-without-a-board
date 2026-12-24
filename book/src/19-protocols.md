# Application Protocols: HTTP, MQTT, WebSockets and TLS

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
{{#include ../../code/firmware/Cargo.toml:protocols}}
```

The four protocol crates are before 1.0, where a minor release may change the API, so
the book pins them exactly. Every crate here builds for both chips with the features
shown and nothing else: no `std`, and a heap only where a line says so.

### The lab behind the network

The programs share one piece: the lab task. It runs Chapter 17's simulated bench, takes
a reading each second, and applies commands that arrive from the network. Four
channels connect it to the rest:

```rust
{{#include ../../code/firmware/ch19-protocols/src/lab.rs:links}}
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
{{#include ../../code/firmware/ch19-protocols/src/lab.rs:lab}}
```

The `select` waits for whichever comes first, the ticker or a command, so a command
takes effect at once rather than at the next reading. `publish_immediate` is the
publisher that never waits. The task knows nothing of HTTP or MQTT: everything the
network does to the lab goes through `COMMANDS`, and everything it learns comes from
`STATE` and `READINGS`.

Where the servers are is fixed when the firmware is built, as Chapter 18's network was:

```rust
{{#include ../../code/firmware/ch19-protocols/src/lib.rs:settings}}
```

## Serialization: three ways to say the same thing

Every protocol in this chapter carries the same thing: a report of one reading. Before
any protocol, then, the report needs a form in bytes. serde separates the two
questions. The type says what it contains, with a derive, and an encoder chosen at the
call says how it looks in bytes:

```rust
{{#include ../../code/firmware/ch19-protocols-logic/src/report.rs:report}}
```

The lab measures in integer hundredths (Chapter 17); the report converts them to `f32`
in each quantity's unit, because a dashboard on the other end expects `22.24`, not
`2224`. The time is whole seconds since 1970 in a `u32`, which lasts until 2106.

`ch19_serialize` encodes one report three ways on the chip, prints each encoding, and
times a thousand of them.

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_serialize.rs:main}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_serialize.rs:postcard}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_serialize.rs:json_core}}
```

serde-json-core writes JSON into a `heapless::String` whose capacity is a const
generic, here 128 bytes; a report that did not fit would be an error, not a larger
allocation. Reading is the mirror image: `from_str` returns the value and how many
bytes it used. JSON is four times the size of postcard here, and every dashboard,
browser and broker tool can read it, which is why the rest of the chapter sends JSON.

### serde_json with `alloc`: the familiar API

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_serialize.rs:json_alloc}}
```

serde_json is the crate you know from servers. Without its `std` feature and with
`alloc`, it runs on the chip and returns a `String`, which lives on the heap: the
program gives esp-alloc 16 KiB for it. The 91 bytes of text held 128 bytes of the heap,
because a `String` grows by doubling as it is written. The output is byte for byte the
one of serde-json-core, which the `assert_eq!` checks.

### What each one costs

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_serialize.rs:timing}}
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
{{#include ../../code/firmware/ch19-protocols-logic/src/report.rs:three_ways}}
```

Its sample is a different reading from the program's, so the values differ. More
important for a device is what happens to bad input, since a network delivers
whatever someone sends:

```rust
{{#include ../../code/firmware/ch19-protocols-logic/src/report.rs:malformed}}
```

Each decoder returns an error for input cut short, a missing field or a wrong type,
and each encoder for a buffer too small. A property test in the same file feeds random
bytes to all three decoders, to show that none of them panics on any input. On a
device, a decoder that panicked on a malformed message would be a way to restart it
from across the network.

Decoding can also borrow. The lab's profile, which the next section fetches, keeps its
strings as `&str` pointing into the buffer the JSON was read into:

```rust
{{#include ../../code/firmware/ch19-protocols-logic/src/profile.rs:profile}}
```

No copy, no heap, and no fixed capacity for the name. The price is that a borrowed
string cannot be unescaped, since unescaping would change the bytes it points to:

```rust
{{#include ../../code/firmware/ch19-protocols-logic/src/profile.rs:escapes}}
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
{{#include ../../code/host/lab-server/src/main.rs:answer}}
```

On the device, reqwless does the client's side over embassy-net's sockets:

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_fetch.rs:http}}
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

```rust,ignore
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
{{#include ../../code/host/sim-harness/src/lan.rs:lan}}
```

Each port the firmware may dial has a factory that makes the server's end of each new
connection, a `Peer`:

```rust
{{#include ../../code/host/sim-harness/src/lan.rs:peer}}
```

A peer is a small state machine: it receives the firmware's bytes, hands back its own,
and says when it is done. Nothing in it blocks, so the emulator can step it between
instructions of the firmware without threads. `HttpFiles` is a peer that serves fixed
files:

```rust
{{#include ../../code/host/sim-harness/src/lan.rs:files}}
```

The test builds the lab's server from it: the profile on 8080 as it is, and on 8443
wrapped in TLS.

```rust
{{#include ../../code/host/firmware-tests/tests/ch19_protocols.rs:lab_server}}
```

```rust
{{#include ../../code/host/firmware-tests/tests/ch19_protocols.rs:fetch}}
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
{{#include ../../code/host/lab-certs/src/main.rs:certs}}
```

The keys are ECDSA on P-256, which embedded-tls verifies without its `rsa` feature. The
CA is valid for twenty years and the server's certificate until 2031. The same tool
makes an impostor's certificate: also for `localhost`, but signed by another CA. The
files are in `code/host/certs/` and committed, so the firmware and the tests agree on
them. The firmware carries the CA's certificate, 389 bytes of DER:

```rust
{{#include ../../code/firmware/ch19-protocols/src/tls.rs:anchor}}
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
{{#include ../../code/firmware/ch19-protocols/src/tls.rs:rng}}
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
{{#include ../../code/firmware/ch19-protocols/src/tls.rs:clock}}
```

Returning `None` tells embedded-tls that the time is unknown, and it then skips the
validity check altogether. A device that has just booted with no network time has no
choice; a device that can know the time should not settle for that, which is why
`ch19_fetch` synchronizes the clock before it opens a connection.

### The provider

embedded-tls gathers what it asks for in a `CryptoProvider`: the generator and the
verifier.

```rust
{{#include ../../code/firmware/ch19-protocols/src/tls.rs:provider}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_fetch.rs:buffers}}
```

The write buffer bounds only the device's own records, and 4 KiB is plenty for a
request. Together they are 20,736 bytes of static RAM, more than all of the program's
sockets together. `ConstStaticCell` puts them in `.bss` and hands out the
`&'static mut` once.

### Opening the connection

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_fetch.rs:https}}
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
{{#include ../../code/host/firmware-tests/tests/ch19_protocols.rs:refused}}
```

The first case gives the TLS server the impostor's certificate, for the right name but
signed by the wrong CA. The second gives it the right certificate, but starts the
network's clock in June 2031, after the certificate expired. Both end the same way on
both chips: `TLS: InvalidCertificate`, and only the plain HTTP request reaches the
files. The harness's TLS server is rustls on your computer, wrapped as a peer:

```rust
{{#include ../../code/host/sim-harness/src/tls.rs:tls_server}}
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
{{#include ../../code/firmware/ch19-protocols/src/stack.rs:paint}}
```

And the delay to other tasks is measured by one that wants to run every 10 ms, as a
display loop would:

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_fetch.rs:ticker}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_config_page.rs:router}}
```

Four routes: the page itself, compiled into the firmware with `include_str!` and served
as `text/html`; the settings as JSON; the form's target; and the live view, which is a
WebSocket (next section). The router is built by a function rather than kept in a
static, since its type contains closures that stable Rust cannot name; `impl
PathRouter` hides the type, and each server task builds its own.

### Handlers

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_config_page.rs:handlers}}
```

`settings` reads the lab's state from the `Watch` with `try_get`, which does not wait,
and serializes it with serde-json-core. `Response::ok` with a content type is the whole
response; picoserve adds the status line and the length.

`save` takes the form. A browser posts a form as `limit=28.5&armed=on`, the same
encoding as a URL's query, and picoserve's `Form` extractor deserializes it with serde
into a type of the logic crate:

```rust
{{#include ../../code/firmware/ch19-protocols-logic/src/settings.rs:form}}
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
{{#include ../../code/firmware/ch19-protocols-logic/src/settings.rs:settings}}
```

### Server tasks

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_config_page.rs:server}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_config_page.rs:main}}
```

`StackResources` counts DHCP's, DNS's and SNTP's sockets, then one for each server
task. The lab runs forever (`u32::MAX` readings). `main` ends in `pending`, a future
that never completes: from here on the device's work is in its tasks.

The first line of `main` after the scheduler is for the emulated S31:

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_config_page.rs:mac}}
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
{{#include ../../code/firmware/ch19-protocols-logic/src/websocket.rs:accept}}
```

A frame's header is two bytes, then a longer length if the payload is long, then a
mask if the frame comes from a client:

```rust
{{#include ../../code/firmware/ch19-protocols-logic/src/websocket.rs:header}}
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
{{#include ../../code/firmware/ch19-protocols-logic/src/websocket.rs:rfc_examples}}
```

### Live readings on the page

In picoserve, the `/live` route's handler takes a `WebSocketUpgrade`, which checks the
request's headers, and returns `upgrade.on_upgrade(Live)`, which answers 101 and then
calls `Live::run` with the connection's two halves:

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_config_page.rs:live}}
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
{{#include ../../code/host/sim-harness/src/lan.rs:client}}
```

For the live view, the test writes a viewer of its own with the logic crate's frame
code, the same code the RFC's examples checked:

```rust
{{#include ../../code/host/firmware-tests/tests/ch19_protocols.rs:viewer}}
```

The viewer asks for the upgrade with the RFC's example key, reads the response's head,
then frames. After the number of messages it wants, it sends a masked close with code
1000, "normal closure", and it is done once the device's close has come back. The test
plays a browser's whole visit:

```rust
{{#include ../../code/host/firmware-tests/tests/ch19_protocols.rs:page}}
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
{{#include ../../code/firmware/ch19-protocols-logic/src/topics.rs:topics}}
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
{{#include ../../code/host/lab-broker/src/broker.rs:broker}}
```

Its heart is two functions. `connect` handles a client's CONNECT, including the
takeover of a session from an older connection and the clean start:

```rust
{{#include ../../code/host/lab-broker/src/broker.rs:connect}}
```

and `accept` handles every message, retained or not, delivered at the lower of the
message's QoS and the subscriber's:

```rust
{{#include ../../code/host/lab-broker/src/broker.rs:accept}}
```

Its connections are `Peer`s as they are, so the harness puts the broker in a `Lan` with
one line. Its `main` puts it on a real port, and turns each line you type, a topic and
a payload, into a message from the broker:

```rust
{{#include ../../code/host/lab-broker/src/main.rs:main}}
```

### rust-mqtt's client

rust-mqtt is an MQTT 5 client for embedded-io-async's traits, which embassy-net's
`TcpSocket` implements. Its limits are const generics, so the client's size is known
at compile time:

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:client}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:ended}}
```

### A backlog and a collector

The readings flow as in Chapter 18: a task moves each reading into a backlog, and the
publisher takes the oldest from it. A reading leaves the backlog only when the broker
has acknowledged it.

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:shared}}
```

This is the stricter rule that Chapter 18 promised. There, TCP's acknowledgment proved
only that the collector's computer had the bytes. Here the PUBACK comes from the
broker, after it accepted the message.

### Connecting

A session with the broker begins with CONNECT:

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:connect}}
```

The will is `offline`, retained on the status topic at QoS 1. The keep-alive is 10
seconds. The session should live for 300 seconds after the connection ends, so that a
device back within five minutes finds its subscription and its message in flight
still there. Only the first connection asks for a clean start, so a reconnection
resumes the session, and the broker's CONNACK says whether it did: `session_present`.

### Announcing

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:announce}}
```

Each connection publishes the status and the settings again, retained, which replaces
whatever the will left. They are states, published again on every connection, so QoS 0
is enough. Then it subscribes to the commands at QoS 1, so that a command sent while
the device is connected arrives at least once.

### Picking up where it stopped

```rust
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:resume}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:loop}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:publisher}}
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
{{#include ../../code/firmware/ch19-protocols/src/bin/ch19_mqtt_telemetry.rs:main}}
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
{{#include ../../code/host/firmware-tests/tests/ch19_protocols.rs:mqtt}}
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
