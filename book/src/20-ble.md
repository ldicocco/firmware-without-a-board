# Bluetooth LE

Wi-Fi connects the Lab Monitor to a network. Bluetooth LE connects it to the phone in
the hand of whoever stands in front of it. A technician walks up, opens an app, and
reads the temperature and the humidity without joining any network, and without the
device knowing anything about the building it hangs in. They can set the alarm limits
from the same app. That is what BLE is for: short, cheap, occasional conversations with
something nearby.

Most of BLE's vocabulary is about data, not radio. A device advertises that it exists.
A central, the phone, connects to it. The device then serves a small database of
attributes: services, each a group of characteristics, each a value with a UUID, some
properties and some descriptors. A thermometer is not a stream of bytes but a
characteristic called Temperature inside a service called Environmental Sensing, and
any app that knows the Bluetooth SIG's numbers can show it with the right unit. This
chapter builds exactly that service with trouble-host, a BLE host written in Rust, on
top of the controller in esp-radio.

This chapter also differs from the others in Part IV: none of it runs in the emulator.
At the book's revision, esp32sim cannot start esp-radio's Bluetooth controller. So the
chapter draws its line where BLE itself draws one. The controller is a closed library
that handles the radio. The host, the part you write and configure, talks to it over a
standard interface called HCI. The Lab Monitor's GATT server and the loop that serves
it run on your computer against a virtual controller, byte for byte as they would talk
to esp-radio's. A test plays the phone. The firmware builds for the S3, and the section
"On a board" says what to check with a real radio.

**In this chapter you will learn:**

- how BLE is organized: advertising, connections, GATT's services, characteristics and
  descriptors, and ATT underneath
- how a host (trouble-host) talks to a controller (esp-radio's) over HCI, and why that
  boundary is the place to test
- how to declare an Environmental Sensing service with trouble-host's macros, in the
  formats the Bluetooth SIG defines
- how to notify a subscribed client of changes, and check what a client writes
- how to run the real GATT server on your computer, play the phone in a test, and read
  every byte of the conversation
- what only a board can tell you: range, timing, pairing, and Wi-Fi sharing the radio

## What runs where

| Program or test | ESP32-S3 | ESP32-S31 | Your computer | What it shows |
| --- | --- | --- | --- | --- |
| `ch20_ess_peripheral` | builds; runs on a board | no | — | the Lab Monitor as a BLE peripheral |
| `ch20-ble-logic`'s tests | — | — | yes | the same server, played by a test as a phone would |

Nothing in this chapter runs in esp32sim at revision `09d66784`. Trial T6 found why
before the chapter was written (the plan's Appendix B). esp32sim's Bluetooth model,
`--ble`, replaces ESP-IDF's interface to the controller (`esp_bt_controller_init`,
`esp_vhci_host_send_packet` and their neighbors) and FreeRTOS's task creation by
symbol. esp-radio links the same closed controller but starts it through its own
functions, so the model finds nothing to replace and refuses to start:

```text
--ble: BLE requires ELF symbol esp_bt_controller_init
```

Without `--ble`, the program starts, and the controller's library spins in
`r_rwip_time_get`, which reads the Bluetooth core's own timer, for the rest of the run:
esp32sim models no such hardware for it. `ch20_ess_peripheral` prints nothing after the
bootloader's lines, because its first line comes after `BleConnector::new`, which never
returns.

The S31 does not follow. esp-radio 1.0.0-rc.0, with esp-hal 1.3, brings the S31's
Bluetooth, which 1.0.0-beta.1 lacked, but esp32sim has no S31 Bluetooth model, so this
chapter keeps its program on the S3.

Three crates hold the code:

- `ch20-ble-logic` has no chip in it: the values in the SIG's formats, the
  advertisement, the alarm limits, the GATT server and the loop that serves it. Its
  tests run on your computer.
- `ch20-ble` is the firmware for the S3: the controller, the address, and made-up
  readings.
- `code/host/lab-central` is the other end of the link: a virtual controller, a
  central that a test drives, a small GATT client, and a trace of every byte.

> [!NOTE]
> **Emulator:** esp32sim's `--ble` works for firmware built with ESP-IDF, whose
> controller interface it knows by name; its own examples use NimBLE. It models one
> unencrypted LE link and legacy advertisements, not the radio. Until it recognizes
> esp-radio's controller, Rust firmware on esp-radio cannot use it, and this chapter's
> tests stop at HCI instead.

## BLE in one picture

Two roles meet in every BLE conversation. The *peripheral* advertises and waits; the
*central* scans, chooses, and connects. The Lab Monitor is a peripheral. A phone, a
laptop or a gateway is the central. The roles say who starts the connection, not who
serves the data, although for a sensor they coincide.

### Advertising

An advertisement is a packet of at most 31 bytes that the peripheral sends on three
radio channels, again and again, every 160 ms with trouble-host's default parameters.
Its bytes are a list of *AD structures*: a length, a type, and data. The Lab Monitor
sends two:

- Flags (type 0x01): *LE General Discoverable*, so a phone lists it, and *BR/EDR Not
  Supported*, so the phone knows it is LE only.
- Complete List of 16-bit Service UUIDs (type 0x03): `0x181A`, Environmental Sensing,
  so an app can filter for devices that measure the environment.

A scanner that wants more asks with a scan request, and the peripheral answers with a
*scan response*, another 31 bytes. The Lab Monitor puts its name there,
`LabMonitor-1A2B`, which would not fit next to the rest otherwise. Neither packet needs
a connection.

### Attributes

Once connected, the central reads the peripheral's *attribute table*. Every attribute
has a 16-bit handle, a type (a UUID), a value and permissions. The types say what an
attribute is. A service declaration (`0x2800`) opens a service; a characteristic
declaration (`0x2803`) says that a characteristic follows, with its properties and the
handle of its value; and descriptors after the value add something about it. This is
the Lab Monitor's whole table, as the tests in this chapter read it:

| Handles | Attribute | What it holds |
| --- | --- | --- |
| 0x0001 | GAP service (`0x1800`) | the device's name and appearance |
| 0x0002–0x0005 | Device Name, Appearance | `LabMonitor-1A2B`; `0x0540`, Generic Sensor |
| 0x0006 | GATT service (`0x1801`) | nothing here |
| 0x0007 | Environmental Sensing (`0x181A`) | |
| 0x0008–0x000A | Temperature (`0x2A6E`) | declaration, value (read, notify), CCCD |
| 0x000B–0x000D | Humidity (`0x2A6F`) | declaration, value (read, notify), CCCD |
| 0x000E | the Lab Monitor's own service | a 128-bit UUID of the book's |
| 0x000F–0x0011 | Alarm limits | declaration, value (read, write), user description |

The protocol that reads and writes attributes by handle is ATT. It has a dozen kinds of
request: read by type, read by group type, find information, read, write, and the
peripheral's notifications and indications. GATT is the convention on top: which
types mean services and characteristics, and in which order a client asks to discover
them. The CCCD, Client Characteristic Configuration Descriptor (`0x2902`), is where a
client turns notifications on, by writing 1 into it.

If you know web services, GATT is a small typed key-value store with change
notifications, served over a link whose packets carry 23 bytes of ATT at a time unless
both sides agree on more.

## Controller and host

A BLE device has two halves. The *controller* is the radio and the link layer: it
sends advertisements on time, hops channels, acknowledges packets, and keeps the
connection alive. On the S3 it is a closed library from Espressif, the same one ESP-IDF
links, and esp-radio wraps it. The *host* does everything above: L2CAP, which carries
ATT and other protocols over the link; ATT and GATT; and the security manager for
pairing, which this chapter does not use. Here the host is trouble-host, in Rust.

Between them is HCI, the Host Controller Interface, defined by the Bluetooth Core
Specification. The host sends *commands* (set the advertising data, enable advertising,
disconnect); the controller answers each one with an *event* (Command Complete) and
reports what happens on its own (LE Connection Complete, Disconnection Complete); and
both send *ACL data*, the packets that carry L2CAP and so ATT. Standalone Bluetooth
chips speak HCI over a UART. On the S3 the two halves share the chip, and esp-radio's
`BleConnector` passes the same packets through memory.

![The layers of Chapter 20. The same code at the top in both places: serve(), which advertises, accepts and runs the requests and the notifications; LabServer, the GATT server from #[gatt_server]; trouble-host's Runner, GATT, ATT and L2CAP; and bt-hci's ExternalController, which provides the Controller trait over a Transport. HCI packets go from there either to esp-radio's BleConnector on the ESP32-S3, then to Espressif's closed BLE controller and the radio, and over the air to a phone; or, on your computer, to lab-central's VirtualController, which answers commands and keeps the advertisement, and exchanges ATT PDUs with lab-central's Central and Client, where the test plays the phone.](../images/ch20-layers.svg)

That boundary is why this chapter can test what it tests. The `bt-hci` crate defines
HCI's packets as Rust types and a `Transport` trait: read the next packet from the
controller, write one to it. esp-radio's `BleConnector` implements it. `bt-hci`'s
`ExternalController` turns any `Transport` into the `Controller` trait that
trouble-host needs, keeping track of which command is waiting for which answer.
`lab-central`'s `VirtualController` implements the same `Transport` on your computer.
Everything above it, the code in the diagram's top box, cannot tell the difference.

The crates are pinned in the workspace:

```toml
{{#include ../../code/firmware/Cargo.toml:ble}}
```

trouble-host 0.7.0 is not the newest release. It is the one built on `bt-hci` 0.9,
which esp-radio =1.0.0-rc.0's `BleConnector` implements; a later trouble-host on a
later `bt-hci` would not accept esp-radio's connector. The features keep only the
peripheral role, the GATT server, its macros, and a default pool of packet buffers.

> [!NOTE]
> **Changed in esp-hal 1.x:** older examples create the connector with
> `esp_wifi::ble::controller::BleConnector::new(&init, peripherals.BT)` after
> `esp_wifi::init`, and often build their GATT server with the `bleps` crate. With
> esp-radio, `BleConnector::new(peripherals.BT, config)` takes only the peripheral and a
> configuration, the scheduler comes from esp-rtos, and the connector implements
> `bt-hci`'s `Transport`, so any host on `bt-hci` 0.9 can use it.

## An Environmental Sensing service

The Bluetooth SIG has already decided how a thermometer should look over BLE, and
following it costs nothing: any generic BLE app shows your values with the right units.
The service is Environmental Sensing (`0x181A`). The GATT Specification Supplement
fixes the format of each characteristic:

- Temperature (`0x2A6E`): a signed 16-bit integer in hundredths of a degree Celsius,
  from -273.15 to 327.67 °C; `0x8000` means "not known".
- Humidity (`0x2A6F`): an unsigned 16-bit integer in hundredths of a percent, from 0 to
  100 %; `0xFFFF` means "not known".

Both are sent least significant byte first, like every number in BLE.

### Readings in the SIG's formats

The rest of the firmware measures in its own units. Chapter 6's pipeline keeps a
temperature in hundredths of a degree in an `i32`; the humidity, a float from Chapter
9's AHT20 driver, becomes hundredths of a percent the same way; and a sensor that did
not answer gives nothing. The logic crate converts:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/ess.rs:values}}
```

Nothing panics and nothing wraps. A reading outside the format's range is clamped to
its nearest end, and a missing one becomes the value the specification reserves for it.
The tests check the bytes against the specification's own encoding:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/ess.rs:test_values}}
```

A proptest adds that no reading at all, from `i32::MIN` to `i32::MAX`, encodes outside
the range.

A client that subscribed should hear about a change, not about every reading. Most
readings repeat the humidity of the one before, and a notification costs a packet on
the air and a wakeup on the phone. So the server compares:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/ess.rs:changes}}
```

### The server

trouble-host declares the attribute table with three macros. `#[gatt_service]` turns a
struct into a service, each field a characteristic, and `#[gatt_server]` gathers the
services into a server, adding GAP's service with the name and appearance in front:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/server.rs:server}}
```

The UUIDs of the SIG's services and characteristics come from `trouble_host::prelude` by
name, so `service::ENVIRONMENTAL_SENSING` is `0x181A` and `characteristic::TEMPERATURE`
is `0x2A6E`. The book's own service needs UUIDs that no one else uses, and those must be
128-bit: the 16-bit ones are assigned by the SIG. `1ab50000-c0de-4e20-8b1e-2026b0a0d000`
was made up for this book; a product would generate its own once and keep it.

Each `#[characteristic]` names its properties. `read` and `write` allow those
requests, and `notify` adds the CCCD, so the table above has one after each value.
The field's type decides the value's format: `i16` and `u16` are sent as two bytes,
least significant first, which is what the SIG's formats want. `#[descriptor]` adds
the alarm limits' Characteristic User Description (`0x2901`), the text a generic app
shows next to a characteristic it does not know.

The macros allocate nothing at run time. Every value lives in a static buffer that the
generated `new` function claims, and the table is sized when the program compiles.
That has a consequence you will meet in the tests: a program can build its server only
once.

### The advertisement and the address

A BLE device needs an address, and the S3 has one in its eFuses: the Bluetooth MAC
address, six bytes. The Lab Monitor does not advertise it as it is. It uses a *static
random address*, one that the device chooses and keeps for as long as it likes. The
specification marks one by setting the top two bits of its most significant byte. Taking
it from the MAC address makes it the same on every boot, so a phone that knew the device
finds it again:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/advert.rs:address}}
```

Two byte orders meet here. esp-hal gives the MAC address as people write it, most
significant byte first; HCI sends addresses least significant byte first. So
`24:58:7C:12:1A:2B` becomes `[0x2b, 0x1a, 0x12, 0x7c, 0x58, 0xe4]`, where `0xe4` is
`0x24` with its top two bits set, and a phone shows `E4:58:7C:12:1A:2B`. The name ends
in the last four hex digits, `LabMonitor-1A2B`, so that two monitors in one room can be
told apart.

The advertisement and the scan response are encoded with trouble-host's
`AdStructure`:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/advert.rs:advertisement}}
```

`encode_slice` fails if the structures do not fit their 31 bytes. Here they are seven
and seventeen bytes, which a test confirms byte by byte:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/advert.rs:test_advertisement}}
```

## Alarm limits a phone can write

The alarm limits are the one thing a client may change. They are Chapter 21's
`alarm_low` and `alarm_high` settings, in hundredths of a degree. The characteristic
holds both in four bytes, low then high, each a signed 16-bit integer like the
Temperature characteristic. A write is not trusted any more than a record read from
flash. It goes through Chapter 21's `Settings::checked`, but where loading repairs a
bad value with its default, a write is refused with an ATT error. The client should
know that its value did not take:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/limits.rs:limits}}
```

ATT has error codes for both cases. `0x0D`, Invalid Attribute Value Length, says that
the client sent the wrong number of bytes; `0x13`, Value Not Allowed, says that it sent
the right number but the device will not take them. Writing 90 °C as the high limit
gets `0x13`, because `Settings::ALARM_HIGH` ends at 85 °C, beyond what the sensors
measure; and so does a low limit above the high one. A phone app shows these errors
as they are, so the user learns that the write failed.

## The serve loop

The BLE task shares two things with the rest of the firmware. It follows the latest
reading, which it serves and notifies, and it reads and changes the settings, whose
limits a client may write. Both are `Watch`es (Chapter 6), as the settings already are
in Chapter 21:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/server.rs:shared}}
```

`Event`s go to a closure that the caller supplies. The firmware prints them; the tests
collect them and compare.

### The stack

`serve` builds the host, the server, and the loop:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/server.rs:serve}}
```

`HostResources` holds trouble-host's state for one connection and one L2CAP channel,
ATT's. Its packet buffers come from `DefaultPacketPool`, a static pool. `build` gives a
`Stack`, and the stack gives two handles. The *runner* moves HCI packets between the
controller and the host: it must run all the time, or nothing arrives. The
*peripheral* is how the application advertises and accepts. `select` runs both in one
future; the application returns only with an error, so `serve` ends only when the
runner or the application fails.

As with embassy-net in Chapter 18, the runner is the part that is easy to forget.
Every command waits for its Command Complete, and only the runner reads it, so without
the runner the first command waits forever and nothing advertises.

### Advertise, accept, serve

`connections` is the application:

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/server.rs:connections}}
```

Before each advertisement, the table gets the latest values, so the first read of a
new client returns the current temperature, not the one from when the last client
left. `advertise` sends the four commands that set up and enable advertising and
returns an `Advertiser`. `accept` waits for a central, and `with_attribute_server`
attaches the table, so that trouble-host answers the central's ATT requests from it.

The inner `loop` advertises in rounds, 30 seconds each on the board. If `accept`
always saw every connection, one endless round would do. It does not, as the tests
found out; the section "A link lost before it was accepted" below has the story.

A connection runs two futures until the central leaves: one for what the central asks,
one for what the device has to say. Neither can end the other halfway through
something that matters. Requests end only when the link has gone, and a notification
that fails ends nothing.

### Requests

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/server.rs:requests}}
```

`next` returns the connection's next event. trouble-host has already parsed the ATT
request and checked it against the table's permissions. A write to a read-only
characteristic, such as Temperature, arrives as `GattEvent::NotAllowed`, and accepting
it answers with error `0x03`, Write Not Permitted. For a write to the alarm limits, the
closure that `with_data` calls sees the bytes before anything is stored. If the limits
are valid, the task reports them, sends the new settings to the `Watch`, where Chapter
21's keeper would save them, and `accept` stores the value and answers with a Write
Response. If they are not, `reject` answers with the error and stores nothing.
Everything else, reads and the writes to the CCCDs, the table answers by itself:
`accept` on an event means "answer it as the table says".

The `send().await` is not optional. Building the reply does not send it.

### Notifications

```rust
{{#include ../../code/firmware/ch20-ble-logic/src/server.rs:notifications}}
```

Each connection takes a receiver from the readings' `Watch` and waits for the next
reading. `notify` does two things: it stores the value in the table (the `true`), so a
later read returns it, and it sends a Handle Value Notification, but only if this
client wrote 1 into the characteristic's CCCD. A client that never subscribed still
reads fresh values, and the device sends no packet it was not asked for.

A `Watch` has room for a fixed number of receivers, two here. If they were all taken,
`receiver()` would return `None`, and this function would wait forever instead of
notifying. That is a bug you would find in a test, not a state to recover from, which
is why the firmware's `Watch` has a spare. The receiver is dropped when the connection
ends, and the next connection takes it again.

## The firmware

The program for the S3 adds the chip: the heap, the controller, the address, and a
pretend sensor that warms by 0.05 °C a second:

```rust
{{#include ../../code/firmware/ch20-ble/src/bin/ch20_ess_peripheral.rs:statics}}
```

```rust
{{#include ../../code/firmware/ch20-ble/src/bin/ch20_ess_peripheral.rs:controller}}
```

`BleConnector::new` starts the controller, and the controller's library needs a heap,
as the Wi-Fi libraries did in Chapter 18. The program gives esp-alloc 64 KiB of
reclaimed RAM and 64 KiB of ordinary RAM, the same as Trial T6. Unlike the Wi-Fi
libraries, the controller's heap use was not measured, since it never started in the
emulator. On a board, `esp_alloc::HEAP.stats()` after the first connection tells you
how much of it is used.

`ExternalController<_, 20>` has slots for 20 commands waiting for their answers; the
host rarely has more than one in flight. The MAC address comes from
`efuse::interface_mac_address`, and `try_from` makes it an array without assuming its
length.

The program builds for the S3 with `tools/run_examples.py`, which runs it nowhere:
its harness line is `build-only chips=s3`. The application is 340,944 bytes. Trial
T6's program, which only started the controller, was 225,312, so trouble-host, the
server and the loop add about 115 KB.

On a board, the console shows the name the device advertises, then `advertising`, and
an event per line from then on: a central connecting, limits changed or refused, and
each disconnection with its HCI reason. The keeper prints the new limits when a phone
sets them.

## Testing without a radio

Everything in the diagram's top box is in `serve`, and `serve` takes any `Controller`.
The tests give it one that runs on your computer.

### A controller on your computer

`lab-central` implements `bt-hci`'s `Transport`. Writing turns each packet into the
bytes HCI's UART transport would carry, as a real controller's driver does, and reading
hands the host the next packet waiting for it:

```rust
{{#include ../../code/host/lab-central/src/lib.rs:transport}}
```

Behind the transport, `Link` is the controller. It answers each command the way the
Core Specification says a controller does, with a Command Complete event that carries
the command's opcode, a status, and what the command returns:

```rust
{{#include ../../code/host/lab-central/src/lib.rs:command}}
```

It is not much of a controller. It answers the commands a peripheral sends, keeps the
advertisement it was given, and reports *Unknown HCI Command* for everything else. A
host that sent a command it does not know would hear that, and the test would show
it. Its buffer size, 251 bytes in four packets, is what it tells the host in answer to
LE Read Buffer Size, and the host then sends no more than that. When the host sends
ACL data, the controller reassembles L2CAP frames, passes ATT's to the central, and
reports each packet as sent with a Number Of Completed Packets event. Without that
event a host stops sending after four packets, waiting for buffers it thinks are still
full.

The other end of the link is a `Central` that the test drives:

```rust
{{#include ../../code/host/lab-central/src/lib.rs:central}}
```

`connect` sends the host an LE Connection Complete event, as a real controller does when
a central connects, with the connection's handle, the peripheral's role, the central's
address and the connection's timing. From then on the central and the host exchange
ATT PDUs, each in an L2CAP frame on channel 4, each frame in ACL packets.

On top of the central, `Client` is a small GATT client: discovery, read, write,
subscribe, and a queue of the notifications that arrive in between. Discovering
services is a loop of Read By Group Type requests, each one starting where the last
answer ended:

```rust
{{#include ../../code/host/lab-central/src/client.rs:services}}
```

A real phone's GATT client does the same, with more care about MTUs and long values.

### A phone in a test

The test harness runs the peripheral and a script side by side on one thread:

```rust
{{#include ../../code/firmware/ch20-ble-logic/tests/common/mod.rs:harness}}
```

It is the same `serve` the firmware calls, on an `ExternalController` as in the
firmware. `block_on` from `futures-executor` runs the two futures; `select` ends when
the script does, and a peripheral that stopped first is a failure. The script has five
seconds, measured by embassy-time on the computer's clock.

embassy-time needs two features on the host. `std` gives it a clock and a timer from
the operating system, and `generic-queue-16` a queue for its timers. On the chip that
queue is the executor's, and there is no Embassy executor here. critical-section's
`std` feature makes its lock a mutex of the standard library; trouble-host and
embassy-sync use it. All three are dev-dependencies of `ch20-ble-logic`, so the
firmware never sees them.

The first test is a scanner's:

```rust
{{#include ../../code/firmware/ch20-ble-logic/tests/ble_scan.rs:scan}}
```

It reads the advertisement as the controller holds it: the random address that the host
set, the name from the scan response, and Environmental Sensing in the service list.
Then it checks every command trouble-host sent to get there. The first nine are the
host's start: reset the controller, set the address, choose the events it wants to hear,
ask how long its filter list is and how large and how many its buffers are, tell it the
host's own, and read the controller's public address. The last four are `advertise`: the
parameters, the data, the scan response, and *enable*. If a new version of trouble-host
sends something else, this test says so before a board does.

The second test is the technician's phone:

```rust
{{#include ../../code/firmware/ch20-ble-logic/tests/ble_read_notify.rs:read_notify}}
```

It finds the Temperature characteristic by its UUIDs, checks its properties, reads
21.50 °C, subscribes, and hears 21.55 °C and then 21.60 °C as the sensor's readings
change. The humidity changes too in the last reading, but the phone did not subscribe
to it: the trace holds two notifications in all, and a read gets the new humidity.

The third writes the alarm limits:

```rust
{{#include ../../code/firmware/ch20-ble-logic/tests/ble_limits.rs:limits}}
```

The valid limits arrive in the settings `Watch`, as the keeper would receive them. The
two bad writes get their error codes, and the value stays what it was. The events
show the same story from the device's side.

### One server per program

Each scenario is a file of its own in `tests/`, not a `#[test]` function in one file.
The first version had them in one, and three of four failed:

```text
`StaticCell` is already full, it can't be initialized twice.
```

`#[gatt_server]` keeps each value in a `static` `StaticCell`, which the first
`LabServer::new_with_config` fills. Rust runs a file's tests as threads of one process,
so the second test to build a server found the buffers taken. On the chip that is what
you want: a program builds its table once, and a second attempt is a bug. For tests,
Cargo builds each file in `tests/` as a program of its own, and the shared harness
lives in `tests/common/mod.rs`, which Cargo does not build as a test.

### Every byte

The tests above check results. The ATT conversation behind them is worth seeing once,
because it is what a phone does when it connects. `lab-central` records every PDU in
both directions, and a test writes the trace of a typical visit to a golden file. The
trace is not typed by hand: the test fails when the file differs from a new run, and
`SIM_BLESS=1` rewrites it. `>` is the phone, `<` the Lab Monitor, and the lines with `#`
are the test's notes:

```text
{{#include ../../code/firmware/ch20-ble-logic/golden/ble_trace.txt}}
```

Read the first exchange byte by byte. `10` is Read By Group Type Request: from handle
`0x0001` to `0xFFFF`, find groups of type `0x2800`, primary service. `11` is its
response: each entry is six bytes long (`06`), and each holds a start handle, an end
handle and a 16-bit UUID. GAP has handles 1 to 5, GATT 6, and Environmental Sensing 7
to 13 (`0x000D`), all least significant byte first. A response holds only entries of
one length, so the 128-bit service needs a second request, which starts at `0x000E`.
Its entry is 20 bytes, and the UUID reads backwards, `00 d0 a0 b0 …`, for
`1ab50000-…-2026b0a0d000`. Its group ends at `0xFFFF`, the end of the table, so the
client stops asking.

The characteristics are Read By Type Requests (`08`) for declarations (`0x2803`). Each
seven-byte entry is the declaration's handle, the properties, the value's handle and
the UUID: `08 00 12 09 00 6e 2a` is Temperature, declared at `0x0008`, readable (`0x02`)
and notifiable (`0x10`), with its value at `0x0009`. When the client asks for more, the
Lab Monitor answers with an Error Response (`01`) whose code is `0x0A`, Attribute Not
Found, which is how a discovery ends, not a failure.

The rest is short. The read returns `66 08`, 21.50 °C. Find Information (`04`) for the
handles after the value finds the CCCD at `0x000A`, and the write of `01 00` subscribes.
Then, without being asked, the Lab Monitor sends `1b 09 00 6b 08`: a notification for
handle `0x0009`, 21.55 °C. The limits' declaration has properties `0x0A`, read and
write; the write of `dc 05 f0 0a`, 1500 and 2800, is answered with a Write Response
(`13`); the reversed one with an Error Response for request `0x12` at handle `0x0010`,
code `0x13`.

Eleven round trips found one characteristic, subscribed to it, and set two limits.
Phones do the same discovery when they connect, and many keep the result for devices
they are bonded with. That is one reason a peripheral should not change its table
while phones may still remember it.

### A link lost before it was accepted

The fourth test was meant to check that the Lab Monitor advertises again when the
phone leaves. Its first version connected and disconnected at once, and it failed
after five seconds: the script never saw a second advertisement. The device's events
showed `Advertising` and nothing else, not even `Connected`.

trouble-host's runner had read both events, LE Connection Complete and Disconnection
Complete, in one go, before the application's `accept` looked. In trouble-host 0.7.0,
`accept` takes only a connection that is still being set up. This one had already
ended, so `accept` kept waiting. Meanwhile the controller had stopped advertising when
the central connected, as controllers do, so no phone could find the device again,
and nothing would wake `accept`. With legacy advertising, trouble-host has no event
that ends the wait, and `AdvertisementParameters::timeout` is not sent to the
controller.

A real radio can produce this order. A phone at the edge of range connects, and the
link fails before its first exchange: Connection Complete, then Disconnection Complete
with reason `0x3E`, *Connection Failed to be Established*. Whether the application
runs between the two depends on how quickly they follow each other. On a board the
symptom would be a Lab Monitor that now and then stops advertising and needs a reset.
On the host it happened every time.

The fix is the inner loop in `connections`. Advertising runs in rounds; when a round
ends without a connection, `with_timeout` drops the `Advertiser`, which tells the
controller to stop, and the loop advertises again. A lost link costs at most one
round. The test for it is a file of its own:

```rust
{{#include ../../code/firmware/ch20-ble-logic/tests/ble_lost_link.rs:lost_link}}
```

The tests use rounds of 250 ms, so the test finishes in about a quarter of a second.
With rounds longer than the five-second limit, it fails as the first version did. A
round on the board is 30 seconds: advertising pauses briefly twice a minute, while the
host turns it off and on again, which no phone notices.

The reconnect test now does what it was meant to, with two visits that each discover
something before they leave:

```rust
{{#include ../../code/firmware/ch20-ble-logic/tests/ble_reconnect.rs:reconnect}}
```

### What these tests do not cover

The tests stop at HCI, so everything below it is untested here:

- **The radio.** Range, interference, channels, lost packets and retransmission are the
  controller's, and the virtual one has none of them.
- **Timing.** The virtual controller delivers everything at once. A real connection
  has an interval that the central chooses, often a few tens of milliseconds, and a
  notification waits for the next connection event. A test cannot tell you how many
  notifications a second get through.
- **The MTU.** The test's client does not ask for a larger MTU, so every PDU fits 23
  bytes. Many phones ask for more right after connecting; trouble-host answers that
  itself, and this chapter's values are short enough not to care.
- **Pairing and encryption.** The Lab Monitor neither asks for them nor supports them.
- **esp-radio's controller.** Whether the closed library behaves as the virtual one
  does, answers every command trouble-host sends, and survives a week of phones, only a
  board can say.

What the tests do cover is everything the book's code decides. That includes the
attribute table as any client sees it, the formats, the checks, which notifications
are sent, and how the device behaves when a phone connects, writes, and leaves in the
order phones do. It also includes the order a radio occasionally produces.

## The Lab Monitor

In Chapter 25, the capstone's Bluetooth LE build for the S3, `lab_monitor_ble`, runs a
BLE task that calls `serve`. The lab task feeds it each reading and the settings, and a
high limit that a phone writes goes back to the lab task as a command, which checks it
and has the keeper save it, as it does for the panel's and the network's. The S31 has no
such build: esp-radio gives the S31 Bluetooth since 1.0.0-rc.0, but esp32sim does not
model it, and the firmware refuses the `ble` feature without the S3. Since esp32sim
cannot start esp-radio's controller, `lab_monitor_ble` is built and not run, the
capstone's emulated runs leave the BLE task out, and this chapter's tests remain what
checks it.

## On a board

- **A phone's scanner app** (nRF Connect, LightBlue and the like) lists
  `LabMonitor-1A2B` with Environmental Sensing in its advertisement. Connected, it shows
  Temperature and Humidity with their units, because it knows the SIG's formats, and
  the alarm limits under the user description "Alarm limits, 0.01 C". Write limits as
  hex in the app's write dialog, least significant byte first: `dc05f00a` for 15.00 and
  28.00 °C.
- **Notifications.** Subscribe in the app and watch the temperature climb by 0.05 °C a
  second. Then check the timing the tests could not: a reading comes every second, and
  the phone should show each one within a connection interval or two.
- **Pairing.** Anyone in range can write the alarm limits, which is acceptable on a
  bench and not in a building. A product would require an encrypted, bonded link for
  writes, with trouble-host's `security` feature and a characteristic marked to need
  it. Test that on a board with two phones, one bonded and one not.
- **Wi-Fi and BLE together.** The capstone uses both, and on the S3 they share one
  radio. esp-radio coordinates them with its `coex` feature, and both libraries then
  need their heap at the same time. Check the heap's peak and the BLE connection's
  stability while MQTT is sending.
- **Caching.** If you change the attribute table during development, a phone that
  bonded with the device may keep the old one and read the wrong handles. Remove the
  device in the phone's Bluetooth settings, or toggle Bluetooth, after each change to
  the table.
- **Web Bluetooth.** Chrome and Edge on desktop and Android give a web page the central
  role. A page with a button can connect to the board and show its values; the
  exercises have one.

> [!NOTE]
> **Run on a board:** Not yet. The Freenove ESP32-S3 camera board (Appendix I) ran
> every program the book emulates. `ch20_ess_peripheral` was built but not run, on the
> board as in esp32sim, because it needs a phone to talk to. Every item above is still
> to be tried.

## Common pitfalls

- **Building the server twice.** A second `LabServer::new_with_config` panics, because
  the macro's buffers are statics. Build it once in a program; in tests, give each
  scenario its own file.
- **More than 31 bytes of advertisement.** A long name, a few service UUIDs and the
  flags overflow a legacy advertisement quickly. Put the name in the scan response, as
  here, and keep the advertisement for what a scanner filters on.
- **Byte order.** The MAC address comes most significant byte first and HCI wants
  least significant first. Every number in an ATT value is least significant first,
  and so is a 128-bit UUID on the wire. When a value looks wrong in an app, check the
  order first.
- **A random address without its marker.** A static random address must have its top
  two bits set. Without them the controller may refuse it, or phones may treat it as
  something else.
- **No runner.** The runner must run the whole time the stack is used. Without it,
  `advertise` never returns: its first command's answer is never read.
- **A reply that is never sent.** `accept()?` and `reject(..)?` build the reply;
  `.send().await` sends it. A client whose write is never answered waits until its ATT
  transaction times out, after 30 seconds, and can then send nothing more on that link.
- **Waiting for `accept` forever.** In trouble-host 0.7.0, a connection that ends before
  `accept` sees it leaves `accept` waiting, and nothing advertises. Advertise in rounds.
- **Notifying without a subscriber.** `notify` sends nothing if the client did not
  write its CCCD. A test that expects notifications must subscribe first, as a phone
  does.
- **Host tests that do not link.** embassy-time on the host needs `std` and a
  `generic-queue-*` feature when no Embassy executor runs, and critical-section needs
  `std`. Without the queue, linking fails with an undefined
  `__embassy_time_queue_item_from_waker`.

## Summary

- BLE separates the controller (radio and link layer, closed on the S3) from the host
  (L2CAP, ATT, GATT), and HCI is the standard interface between them. trouble-host is
  the host here, and `bt-hci`'s `Transport` and `ExternalController` connect it to
  esp-radio's `BleConnector`.
- A peripheral advertises up to 31 bytes, plus 31 in a scan response; the Lab Monitor
  lists Environmental Sensing in the first and its name in the second, from a static
  random address made from its MAC address.
- GATT is a table of attributes with handles. trouble-host's `#[gatt_server]`,
  `#[gatt_service]` and `#[characteristic]` declare it, in static buffers, so a program
  builds its server once.
- Following the SIG's formats (Temperature `0x2A6E`, sint16 in 0.01 °C; Humidity
  `0x2A6F`, uint16 in 0.01 %) makes any BLE app show the values with their units.
- A writable characteristic gets the same checks as settings from flash, and refuses
  bad values with ATT errors `0x0D` and `0x13`. Notifications go only to subscribers,
  and only for changed values.
- The same `serve` runs on the S3 and on your computer. `lab-central` plays the
  controller and the phone at the HCI boundary, so tests check the table, the bytes,
  and the behavior across connections.
- The tests found a hang a board would have shown rarely: a link lost before `accept`
  saw it. Advertising in rounds fixes it.
- At the book's revision esp32sim cannot run esp-radio's BLE (Trial T6), and it has no
  S31 Bluetooth model, though esp-radio has S31 Bluetooth since 1.0.0-rc.0. Range,
  timing, pairing and coexistence with Wi-Fi are for a board.

## Exercises

1. Add Pressure (`0x2A6D`) to the Environmental Sensing service: an unsigned 32-bit
   value in tenths of a pascal, from the BMP280 of Chapter 9. Extend `Reading`,
   `Values` and `Changes`, and add a test that reads it through `lab-central`.
   *Hint:* `characteristic::PRESSURE` is in the prelude, and `u32` is sent as four bytes
   least significant first. The trace test will fail until you bless it again, which
   shows you the table's new handles.
2. Make the test's client exchange the MTU first, as phones do, and see what changes in
   the trace. *Hint:* `Client::exchange_mtu(247)` sends Exchange MTU Request (`02`);
   add it after `connect` in `ble_trace.rs`, run with `SIM_BLESS=1`, and compare the
   new trace with the old one in git. Then explain why the discovery's responses did
   not get longer.
3. Make the display's brightness (Chapter 21's `brightness`, 5 to 100) a writable
   characteristic of the Lab Monitor's service, refused with Value Not Allowed outside
   its range. *Hint:* follow `limits.rs`: one byte, `Settings::checked`, and
   `Field::Brightness` among its repairs; give it UUID `1ab50002-…`.
4. With a board, write a Web Bluetooth page that connects to the Lab Monitor and shows
   the temperature as it changes. *Hint:* `navigator.bluetooth.requestDevice({filters:
   [{services: ['environmental_sensing']}]})`, then
   `getPrimaryService('environmental_sensing')`, `getCharacteristic('temperature')`,
   `startNotifications()`, and `event.target.value.getInt16(0, true) / 100`. Serve the
   page from `localhost`, since Web Bluetooth needs a secure context.
5. Make `lab-central` lose a link the way a radio does at range: a `Central::fail`
   that sends LE Connection Complete and then Disconnection Complete with reason
   `0x3E`, and use it in `ble_lost_link.rs`. *Hint:* `connect` and `end_connection`
   already build both events; the new method calls one after the other, and the test's
   events should not change.
