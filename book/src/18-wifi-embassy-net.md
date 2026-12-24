# Wi-Fi and embassy-net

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
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_scan_join.rs:main}}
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
{{#include ../../code/firmware/Cargo.toml:network}}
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
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_scan_join.rs:scan}}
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
{{#include ../../code/firmware/ch18-wifi/src/lib.rs:settings}}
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
{{#include ../../code/firmware/ch18-wifi/src/link.rs:station}}
```

Joining is then two calls. `set_config` hands the configuration to the driver, and
`connect_async` returns once the station has found the access point, authenticated,
associated and finished WPA2's four-way handshake, which proves to both sides that
they know the same passphrase:

```rust
{{#include ../../code/firmware/ch18-wifi/src/link.rs:join}}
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
{{#include ../../code/firmware/ch18-wifi-logic/src/link.rs:join_error}}
```

`ch18_scan_join` joins with `link::join` and prints the result:

```rust
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_scan_join.rs:join}}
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
{{#include ../../code/host/firmware-tests/tests/ch18_wifi.rs:wrong_passphrase}}
```

`Air` is the harness's description of what the chip's radio hears, built from the same
specs as esp32sim's flags:

```rust
{{#include ../../code/host/sim-harness/src/air.rs:air}}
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
{{#include ../../code/firmware/ch18-wifi/src/link.rs:net_task}}
```

The `Stack` is a handle on the same state: small, `Copy`, and passed to every task
that opens a socket or asks for an address. This is the shape you met in Chapter 6:
one task owns the work, the others hold a handle and wait. `embassy_net::new` makes
both:

```rust
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_scan_join.rs:stack}}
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
{{#include ../../code/firmware/ch18-wifi-logic/src/sntp.rs:request}}
```

The answer is the same shape, filled in by the server. Four things in it matter: the
mode must be 4, a server's answer; a stratum of 0 is a "kiss-o'-death", the server
asking you to go away, with a four-letter reason in the reference ID; a leap indicator
of 3 means the server's own clock is not set; and the transmit timestamp, at byte 40,
is the time the server sent the answer. Each failure is a variant of `SntpError`:

```rust
{{#include ../../code/firmware/ch18-wifi-logic/src/sntp.rs:error}}
```

`parse` checks them in order and reads the time:

```rust
{{#include ../../code/firmware/ch18-wifi-logic/src/sntp.rs:parse}}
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
{{#include ../../code/firmware/ch18-wifi-logic/src/clock.rs:clock}}
```

Keeping an offset, rather than setting a clock, means a reading can be stamped
from its uptime at any moment, including readings taken before the network was up:
the uptime is recorded when the reading is taken, and the wall time is worked out when
the reading is sent.

### UDP on embassy-net

`time::sync` puts it together over the network:

```rust
{{#include ../../code/firmware/ch18-wifi/src/time.rs:sync}}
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
{{#include ../../code/firmware/ch18-wifi-logic/src/telemetry.rs:backlog}}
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
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_tcp_telemetry.rs:shared}}
```

```rust
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_tcp_telemetry.rs:sampler}}
```

The backlog is behind a blocking mutex, held only while a reading goes in or comes
out, never across an `await`. `NEW_READING` wakes the sender. A `Signal` keeps only
that something happened, not how often, which is all the sender needs: it looks at the
backlog when it wakes.

### Sending

`send_waiting` is the loop that sends:

```rust
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_tcp_telemetry.rs:send_waiting}}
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
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_tcp_telemetry.rs:sender}}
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
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_tcp_telemetry.rs:main}}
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
{{#include ../../code/host/lab-collector/src/main.rs:collector}}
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
{{#include ../../code/firmware/ch18-wifi-logic/src/link.rs:state}}
```

The state travels in a `Watch` from Chapter 6, which keeps the latest value and lets
up to four receivers wait for it to change:

```rust
{{#include ../../code/firmware/ch18-wifi/src/link.rs:watch}}
```

A receiver has two ways to wait, and the sender uses both. `get_and(pred)` returns at
once if the current state already passes, which is how "wait until online" must
work, since the link may have come up before the sender looked. `changed_and(pred)`
waits for a *new* value that passes, which is how `offline` waits for the link to go
down while a connection is open: the state that was current when the connection
started does not count.

### The connection task

```rust
{{#include ../../code/firmware/ch18-wifi/src/link.rs:connection}}
```

Each pass of the loop joins, waits up to ten seconds for an address, and publishes
`Online`. Then it waits for one of two things: the driver's report that the station
lost the access point (`wait_for_disconnect_async`), or another task's report that
nothing gets through. Either way it goes back to the top and joins again.

When joining fails, it waits before the next attempt, longer after each failure:

```rust
{{#include ../../code/firmware/ch18-wifi-logic/src/link.rs:backoff}}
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
{{#include ../../code/firmware/ch18-wifi/src/link.rs:unreachable}}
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
{{#include ../../code/host/sim-harness/src/sim.rs:set_air}}
```

The test also needs a collector it can see into and restart, so the harness has one,
`Collector`, which plugs into esp32sim's NAT as a *transport*: where the NAT would
open a socket on your computer, it calls the collector instead, all inside the test's
process and in emulated time. It accepts connections to its port at any address,
keeps what each one sends, resolves every name to the gateway, and can close all its
connections at once, as a server that restarts. The test then plays a bad afternoon:

```rust
{{#include ../../code/host/firmware-tests/tests/ch18_wifi.rs:telemetry}}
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
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_setup_ap.rs:main}}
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
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_setup_ap.rs:dhcp}}
```

The server binds port 67 on every address, leases up to four addresses from .50 up,
names the device as the gateway, and runs forever. Its time source is a closure
returning seconds since boot: leases expire by it.

To see the exchange from the server's side, the socket is wrapped. `Logged` implements
edge-nal's `UdpReceive` and `UdpSend` by passing every call through, and decodes each
reply on the way out:

```rust
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_setup_ap.rs:logged}}
```

That is the decorator pattern with traits: the server takes any type that implements
the traits, so a wrapper that adds logging needs no change in the server.

### The page

```rust
{{#include ../../code/firmware/ch18-wifi/src/bin/ch18_setup_ap.rs:serve}}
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
