# Chapter 20 · Bluetooth LE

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
esp32sim 0.5.0 cannot start esp-radio's Bluetooth controller. So the chapter draws its
line where BLE itself draws one. The controller is a closed library that handles the
radio. The host, the part you write and configure, talks to it over a standard interface
called HCI. The Lab Monitor's GATT server and the loop that serves it run on your
computer against a virtual controller, byte for byte as they would talk to esp-radio's.
A test plays the phone. The firmware builds for the S3, and the section "On a board"
says what to check with a real radio.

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

Nothing in this chapter runs in esp32sim 0.5.0. Trial T6 found why before the chapter
was written (`code/firmware/trials/t6-ble`). esp32sim's Bluetooth model, `--ble`,
replaces ESP-IDF's interface to the controller (`esp_bt_controller_init`,
`esp_vhci_host_send_packet` and their neighbors) and FreeRTOS's task creation by symbol.
esp-radio links the same closed controller but starts it through its own functions, so
the model finds nothing to replace and refuses to start:

```text
--ble: BLE requires ELF symbol esp_bt_controller_init
```

Without `--ble`, the program starts, and the controller's library spins in
`r_rwip_time_get`, which reads the Bluetooth core's own timer, for the rest of the run:
esp32sim models no such hardware for it. `ch20_ess_peripheral` prints nothing after the
bootloader's lines, because its first line comes after `BleConnector::new`, which never
returns.

The S31 does not follow. esp-radio supports the S31's Bluetooth, together with its
Wi-Fi, but esp32sim has no S31 Bluetooth model, so this chapter keeps its program on the
S3.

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
# Bluetooth LE (Chapter 20). trouble-host is a BLE host in Rust: GAP, L2CAP, ATT
# and GATT over any controller that speaks HCI. 0.7.0 is the release on bt-hci
# 0.9, the HCI types esp-radio's controller uses. Without its central role.
trouble-host = { version = "0.7.0", default-features = false, features = [
    "peripheral",
    "gatt",
    "derive",
    "default-packet-pool",
] }
bt-hci = "0.9.0"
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
/// What the sensors measured; `None` when a sensor did not answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// Hundredths of a degree Celsius.
    pub centi_celsius: Option<i32>,
    /// Hundredths of a percent of relative humidity.
    pub centi_percent: Option<u32>,
}

/// The values of the Temperature (0x2A6E) and Humidity (0x2A6F)
/// characteristics, as they go over the air, least significant byte first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Values {
    /// sint16, in 0.01 degrees Celsius.
    pub temperature: i16,
    /// uint16, in 0.01 percent.
    pub humidity: u16,
}

/// Temperature's "value is not known".
pub const TEMPERATURE_UNKNOWN: i16 = i16::MIN;
/// Humidity's "value is not known".
pub const HUMIDITY_UNKNOWN: u16 = u16::MAX;

impl Values {
    /// Before the first reading: both values unknown.
    pub const UNKNOWN: Self = Self {
        temperature: TEMPERATURE_UNKNOWN,
        humidity: HUMIDITY_UNKNOWN,
    };
}

impl From<Reading> for Values {
    fn from(reading: Reading) -> Self {
        Self {
            temperature: reading
                .centi_celsius
                .map_or(TEMPERATURE_UNKNOWN, temperature),
            humidity: reading.centi_percent.map_or(HUMIDITY_UNKNOWN, humidity),
        }
    }
}

/// Temperature's range is -273.15 to 327.67 degrees; a reading outside it
/// is sent as the nearest end.
fn temperature(centi_celsius: i32) -> i16 {
    i16::try_from(centi_celsius.clamp(-27_315, i32::from(i16::MAX))).unwrap_or(i16::MAX)
}

/// Humidity's range is 0 to 100 percent.
fn humidity(centi_percent: u32) -> u16 {
    u16::try_from(centi_percent.min(10_000)).unwrap_or(10_000)
}
```

Nothing panics and nothing wraps. A reading outside the format's range is clamped to
its nearest end, and a missing one becomes the value the specification reserves for it.
The tests check the bytes against the specification's own encoding:

```rust
#[test]
fn readings_become_the_sigs_formats() {
    let reading = Reading {
        centi_celsius: Some(2150),
        centi_percent: Some(4520),
    };
    let values = Values::from(reading);
    assert_eq!(values.temperature.to_le_bytes(), [0x66, 0x08]);
    assert_eq!(values.humidity.to_le_bytes(), [0xa8, 0x11]);
}

#[test]
fn a_missing_or_impossible_reading_is_marked_or_clamped() {
    let missing = Values::from(Reading::default());
    assert_eq!(missing, Values::UNKNOWN);
    assert_eq!(missing.temperature.to_le_bytes(), [0x00, 0x80]);
    let wild = Values::from(Reading {
        centi_celsius: Some(-40_000),
        centi_percent: Some(10_350),
    });
    assert_eq!((wild.temperature, wild.humidity), (-27_315, 10_000));
}
```

A proptest adds that no reading at all, from `i32::MIN` to `i32::MAX`, encodes outside
the range.

A client that subscribed should hear about a change, not about every reading. Most
readings repeat the humidity of the one before, and a notification costs a packet on
the air and a wakeup on the phone. So the server compares:

```rust
/// The values that differ from the last ones sent: a client is notified of a
/// change, not of every reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub temperature: Option<i16>,
    pub humidity: Option<u16>,
}

impl Values {
    /// What changed since `before`; everything, when nothing was sent yet.
    #[must_use]
    pub fn changes_since(self, before: Option<Self>) -> Changes {
        Changes {
            temperature: changed(self.temperature, before.map(|b| b.temperature)),
            humidity: changed(self.humidity, before.map(|b| b.humidity)),
        }
    }
}

/// `now`, if it differs from `then`.
fn changed<T: PartialEq + Copy>(now: T, then: Option<T>) -> Option<T> {
    (then != Some(now)).then_some(now)
}
```

### The server

trouble-host declares the attribute table with three macros. `#[gatt_service]` turns a
struct into a service, each field a characteristic, and `#[gatt_server]` gathers the
services into a server, adding GAP's service with the name and appearance in front:

```rust
/// The attributes the Lab Monitor serves, after GAP's own (its name and
/// appearance), which the macro adds.
#[gatt_server]
pub struct LabServer {
    pub environment: EnvironmentalSensing,
    pub lab: LabService,
}

/// The SIG's Environmental Sensing service (0x181A).
#[gatt_service(uuid = service::ENVIRONMENTAL_SENSING)]
pub struct EnvironmentalSensing {
    /// Temperature (0x2A6E): sint16, 0.01 degrees Celsius.
    #[characteristic(uuid = characteristic::TEMPERATURE, read, notify)]
    pub temperature: i16,
    /// Humidity (0x2A6F): uint16, 0.01 percent.
    #[characteristic(uuid = characteristic::HUMIDITY, read, notify)]
    pub humidity: u16,
}

/// The book's own service, with 128-bit UUIDs of its own.
#[gatt_service(uuid = "1ab50000-c0de-4e20-8b1e-2026b0a0d000")]
pub struct LabService {
    /// The alarm limits: low, then high, each a sint16 in 0.01 degrees.
    #[descriptor(
        uuid = descriptors::CHARACTERISTIC_USER_DESCRIPTION,
        read,
        value = "Alarm limits, 0.01 C"
    )]
    #[characteristic(uuid = "1ab50001-c0de-4e20-8b1e-2026b0a0d000", read, write)]
    pub alarm_limits: [u8; limits::LEN],
}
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
/// A static random address from the chip's Bluetooth MAC address. esp-hal
/// gives the MAC most significant byte first; HCI wants the address least
/// significant byte first, and a static random address has the top two bits
/// of its most significant byte set. The same chip gets the same address on
/// every boot, so a phone that knew it finds it again.
#[must_use]
pub fn static_address(mac: [u8; 6]) -> [u8; 6] {
    let mut address = mac;
    address.reverse();
    address[5] |= 0b1100_0000;
    address
}

/// The name a scanner shows: the address's last four hex digits as a phone
/// writes the address, most significant byte first.
#[must_use]
pub fn name(address: [u8; 6]) -> Name {
    let mut name = Name::new();
    // 11 + 4 characters: the name always fits.
    let _ = write!(name, "LabMonitor-{:02X}{:02X}", address[1], address[0]);
    name
}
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
/// The advertisement: general discoverable, LE only, and the service a
/// scanner can filter on. The name goes in the scan response, which only a
/// scanner that asks receives, to keep the advertisement short.
#[must_use]
pub fn advertising_data() -> heapless::Vec<u8, LEGACY_LEN> {
    let services = [service::ENVIRONMENTAL_SENSING.to_u16().to_le_bytes()];
    encode(&[
        AdStructure::Flags(LE_GENERAL_DISCOVERABLE | BR_EDR_NOT_SUPPORTED),
        AdStructure::CompleteServiceUuids16(&services),
    ])
}

/// The scan response: the complete local name.
#[must_use]
pub fn scan_response(name: &str) -> heapless::Vec<u8, LEGACY_LEN> {
    encode(&[AdStructure::CompleteLocalName(name.as_bytes())])
}

/// AD structures encoded into one legacy payload. What does not fit is left
/// out, as trouble-host refuses it: the structures here are short.
fn encode(structures: &[AdStructure<'_>]) -> heapless::Vec<u8, LEGACY_LEN> {
    let mut buf = [0; LEGACY_LEN];
    let len = AdStructure::encode_slice(structures, &mut buf).unwrap_or(0);
    buf.get(..len)
        .and_then(|bytes| heapless::Vec::from_slice(bytes).ok())
        .unwrap_or_default()
}
```

`encode_slice` fails if the structures do not fit their 31 bytes. Here they are seven
and seventeen bytes, which a test confirms byte by byte:

```rust
#[test]
fn the_advertisement_lists_environmental_sensing() {
    let data = advertising_data();
    // Flags: length 2, type 0x01, LE General Discoverable and no BR/EDR.
    // Complete 16-bit service UUIDs: length 3, type 0x03, 0x181A.
    assert_eq!(data.as_slice(), [2, 0x01, 0x06, 3, 0x03, 0x1a, 0x18]);
    let response = scan_response("LabMonitor-1A2B");
    assert_eq!(response.len(), 2 + 15);
    assert_eq!(&response[..2], [16, 0x09]);
}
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
/// The characteristic's length in bytes.
pub const LEN: usize = 4;

/// The limits of `settings` as the characteristic holds them.
#[must_use]
pub fn encode(settings: &Settings) -> [u8; LEN] {
    let [l0, l1] = settings.alarm_low.to_le_bytes();
    let [h0, h1] = settings.alarm_high.to_le_bytes();
    [l0, l1, h0, h1]
}

/// Why a write was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not four bytes.
    Length,
    /// A limit outside what the sensors measure, or the low one not below
    /// the high one.
    NotAllowed,
}

/// The ATT error a client receives for each.
impl From<Refused> for AttErrorCode {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Length => Self::INVALID_ATTRIBUTE_VALUE_LENGTH,
            Refused::NotAllowed => Self::VALUE_NOT_ALLOWED,
        }
    }
}

/// `settings` with the limits a client wrote, if they are valid.
pub fn apply(settings: &Settings, written: &[u8]) -> Result<Settings, Refused> {
    let [l0, l1, h0, h1] =
        <[u8; LEN]>::try_from(written).map_err(|_| Refused::Length)?;
    let wanted = Settings {
        alarm_low: i16::from_le_bytes([l0, l1]),
        alarm_high: i16::from_le_bytes([h0, h1]),
        ..settings.clone()
    };
    let (checked, repairs) = wanted.checked();
    if repairs
        .iter()
        .any(|field| matches!(field, Field::AlarmLow | Field::AlarmHigh))
    {
        Err(Refused::NotAllowed)
    } else {
        Ok(checked)
    }
}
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
/// What the BLE task shares with the rest of the firmware: the latest reading,
/// which it serves and notifies, and the settings, whose alarm limits a client
/// may change. Both are `Watch`es with room for `N` receivers.
pub struct Shared<'a, const N: usize> {
    pub readings: &'a Watch<CriticalSectionRawMutex, Reading, N>,
    pub settings: &'a Watch<CriticalSectionRawMutex, Settings, N>,
}

/// What happened, for the firmware's console and the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Advertising,
    Connected,
    LimitsChanged {
        low: i16,
        high: i16,
    },
    LimitsRefused(limits::Refused),
    /// The connection ended; the HCI reason, such as 0x13 when the central
    /// left.
    Disconnected {
        reason: u8,
    },
}
```

`Event`s go to a closure that the caller supplies. The firmware prints them; the tests
collect them and compare.

### The stack

`serve` builds the host, the server, and the loop:

```rust
/// Runs the peripheral on `controller` until the stack fails; `report` hears
/// each [`Event`]. Call it once in a program: the server's values live in
/// statics, which the `#[gatt_server]` macro fills only once.
pub async fn serve<C: Controller, const N: usize>(
    controller: C,
    advertising: Advertising,
    shared: Shared<'_, N>,
    mut report: impl FnMut(Event),
) -> Result<(), ServeError<C::Error>> {
    // One connection, one L2CAP channel (ATT's).
    let mut resources: HostResources<C, DefaultPacketPool, 1, 1> = HostResources::new();
    let stack = trouble_host::new(controller, &mut resources)
        .set_random_address(Address::random(advertising.address))
        .build();
    let mut runner = stack.runner();
    let mut peripheral = stack.peripheral();

    let name = advert::name(advertising.address);
    let server = LabServer::new_with_config(GapConfig::Peripheral(PeripheralConfig {
        name: &name,
        appearance: &appearance::sensor::GENERIC_SENSOR,
    }))
    .map_err(ServeError::Table)?;

    // The runner moves HCI packets between the controller and the host; the
    // other future is the application.
    let application = connections(
        &mut peripheral,
        &server,
        &name,
        advertising.round,
        &shared,
        &mut report,
    );
    match select(runner.run(), application).await {
        Either::First(result) => Ok(result?),
        Either::Second(Err(error)) => Err(error),
        Either::Second(Ok(never)) => match never {},
    }
}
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
/// Advertise, accept, serve until the central leaves; forever.
async fn connections<C: Controller, const N: usize>(
    peripheral: &mut Peripheral<'_, C, DefaultPacketPool>,
    server: &LabServer<'_>,
    name: &str,
    round: Duration,
    shared: &Shared<'_, N>,
    report: &mut impl FnMut(Event),
) -> Result<Infallible, ServeError<C::Error>> {
    let adv_data = advert::advertising_data();
    let scan_data = advert::scan_response(name);
    loop {
        // What a client reads first: the latest values and limits.
        let values = shared
            .readings
            .try_get()
            .map_or(Values::UNKNOWN, Values::from);
        server.set(&server.environment.temperature, &values.temperature)?;
        server.set(&server.environment.humidity, &values.humidity)?;
        let settings = shared.settings.try_get().unwrap_or_default();
        server.set(&server.lab.alarm_limits, &limits::encode(&settings))?;

        report(Event::Advertising);
        let connection = loop {
            let advertisement = Advertisement::ConnectableScannableUndirected {
                adv_data: &adv_data,
                scan_data: &scan_data,
            };
            let advertiser = peripheral
                .advertise(&AdvertisementParameters::default(), advertisement)
                .await?;
            // In rounds: trouble-host 0.7's accept() waits forever if the
            // connection ends before it sees it, and then nothing advertises.
            // Dropping the advertiser stops a round; the loop starts the next.
            if let Ok(accepted) = with_timeout(round, advertiser.accept()).await {
                break accepted?;
            }
        };
        let connection = connection.with_attribute_server(server)?;
        report(Event::Connected);

        let reason = match select(
            requests(server, &connection, shared.settings, report),
            notifications(server, &connection, shared.readings),
        )
        .await
        {
            Either::First(reason) => reason?,
            Either::Second(never) => match never {},
        };
        report(Event::Disconnected { reason });
    }
}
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
/// The central's requests, until it leaves: the alarm limits' writes are
/// checked here; everything else the server answers from its table.
async fn requests<P: PacketPool, const N: usize>(
    server: &LabServer<'_>,
    connection: &GattConnection<'_, '_, P>,
    settings: &Watch<CriticalSectionRawMutex, Settings, N>,
    report: &mut impl FnMut(Event),
) -> Result<u8, Error> {
    let limits_handle = server.lab.alarm_limits.handle;
    loop {
        match connection.next().await {
            GattConnectionEvent::Disconnected { reason } => return Ok(reason.into()),
            GattConnectionEvent::Gatt {
                event: GattEvent::Write(write),
            } if write.handle() == limits_handle => {
                let current = settings.try_get().unwrap_or_default();
                let reply =
                    match write.with_data(|_, data| limits::apply(&current, data)) {
                        Ok(new) => {
                            report(Event::LimitsChanged {
                                low: new.alarm_low,
                                high: new.alarm_high,
                            });
                            settings.sender().send(new);
                            write.accept()?
                        }
                        Err(refused) => {
                            report(Event::LimitsRefused(refused));
                            write.reject(refused.into())?
                        }
                    };
                reply.send().await;
            }
            GattConnectionEvent::Gatt { event } => event.accept()?.send().await,
            _ => {}
        }
    }
}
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
/// Each new reading, as notifications of the values that changed. trouble-host
/// sends one only if the central subscribed, and stores the value either way,
/// so a read returns it too.
async fn notifications<P: PacketPool, const N: usize>(
    server: &LabServer<'_>,
    connection: &GattConnection<'_, '_, P>,
    readings: &Watch<CriticalSectionRawMutex, Reading, N>,
) -> Infallible {
    // Every receiver of the Watch is taken: nothing to follow.
    let Some(mut receiver) = readings.receiver() else {
        match core::future::pending::<Infallible>().await {}
    };
    let environment = &server.environment;
    let mut sent = None;
    loop {
        let values = Values::from(receiver.changed().await);
        let changes = values.changes_since(sent);
        // Temperature first; the first error ends the round.
        let notified: Result<(), Error> = async {
            if let Some(temperature) = changes.temperature {
                environment
                    .temperature
                    .notify(connection, &temperature, true)
                    .await?;
            }
            if let Some(humidity) = changes.humidity {
                environment
                    .humidity
                    .notify(connection, &humidity, true)
                    .await?;
            }
            Ok(())
        }
        .await;
        if notified.is_err() {
            // The link is going away; `requests` will hear why and end it.
            match core::future::pending::<Infallible>().await {}
        }
        sent = Some(values);
    }
}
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
/// The latest reading, for the BLE task and one other receiver.
static READINGS: Watch<CriticalSectionRawMutex, Reading, 2> = Watch::new();
/// The settings, which a central may change: Chapter 21's `Watch`.
static SETTINGS: Watch<CriticalSectionRawMutex, Settings, 2> = Watch::new();
```

```rust
// esp-radio's controller, behind HCI. ExternalController turns the byte
// transport into the Controller trait trouble-host needs, with room for
// 20 commands in flight.
let connector = match BleConnector::new(peripherals.BT, Default::default()) {
    Ok(connector) => connector,
    Err(error) => {
        println!("ble: no controller: {error:?}");
        return;
    }
};
let controller: ExternalController<_, 20> = ExternalController::new(connector);

let mac = efuse::interface_mac_address(InterfaceMacAddress::Bluetooth);
let Ok(mac) = <[u8; 6]>::try_from(mac.as_bytes()) else {
    println!("ble: the MAC address is not six bytes");
    return;
};
let address = advert::static_address(mac);
println!("ble: {} on the {}", advert::name(address), esp_hal::chip!());

let shared = Shared {
    readings: &READINGS,
    settings: &SETTINGS,
};
let report = |event: Event| println!("ble: {event}");
let advertising = Advertising::new(address);
if let Err(error) = serve(controller, advertising, shared, report).await {
    println!("ble: stopped: {error}");
}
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
its harness line is `build-only chips=s3`. The application is 348,064 bytes. Trial
T6's program, which only starts the controller, is 230,320 built the same way, so
trouble-host, the server and the loop add about 118 KB.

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
impl embedded_io::ErrorType for VirtualController {
    type Error = MalformedHci;
}

impl Transport for VirtualController {
    /// The next packet for the host: an event or ACL data, once there is one.
    async fn read<'a>(
        &self,
        rx: &'a mut [u8],
    ) -> Result<ControllerToHostPacket<'a>, MalformedHci> {
        let packet = poll_fn(|cx| {
            let mut link = self.0.borrow_mut();
            match link.to_host.pop_front() {
                Some(packet) => Poll::Ready(packet),
                None => {
                    link.host_waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        })
        .await;
        // A host whose buffer is too small for the packet cannot read it.
        let (filled, _) = rx
            .split_at_mut_checked(packet.len())
            .ok_or(MalformedHci(FromHciBytesError::InvalidSize))?;
        filled.copy_from_slice(&packet);
        let (packet, _) = ControllerToHostPacket::from_hci_bytes(filled)?;
        Ok(packet)
    }

    /// A command or ACL data from the host, as the bytes HCI's UART transport
    /// would carry.
    async fn write<T: HostToControllerPacket>(
        &self,
        packet: &T,
    ) -> Result<(), MalformedHci> {
        let mut bytes = Vec::with_capacity(packet.size() + 1);
        // Writing to a Vec cannot fail.
        let Ok(()) = WithIndicator::new(packet).write_hci(&mut bytes);
        let mut link = self.0.borrow_mut();
        match bytes.split_first() {
            Some((1, command)) => link.command(command),
            Some((2, acl)) => link.acl_from_host(acl),
            _ => {}
        }
        Ok(())
    }
}
```

Behind the transport, `Link` is the controller. It answers each command the way the
Core Specification says a controller does, with a Command Complete event that carries
the command's opcode, a status, and what the command returns:

```rust
/// Answers an HCI command: opcode (2 bytes), length (1), parameters.
fn command(&mut self, bytes: &[u8]) {
    let [lo, hi, _len, params @ ..] = bytes else {
        return;
    };
    let opcode = u16::from_le_bytes([*lo, *hi]);
    self.commands.push(opcode);
    match opcode {
        opcode::RESET => {
            self.advertising = false;
            self.complete(opcode, status::SUCCESS, &[]);
        }
        opcode::READ_BD_ADDR => {
            let address = self.public_address;
            self.complete(opcode, status::SUCCESS, &address);
        }
        opcode::LE_READ_BUFFER_SIZE => {
            let [len_lo, len_hi] = ACL_LEN.to_le_bytes();
            self.complete(opcode, status::SUCCESS, &[len_lo, len_hi, ACL_PACKETS]);
        }
        opcode::LE_READ_FILTER_ACCEPT_LIST_SIZE => {
            self.complete(opcode, status::SUCCESS, &[8]);
        }
        opcode::LE_READ_LOCAL_SUPPORTED_FEATURES => {
            self.complete(opcode, status::SUCCESS, &[0; 8]);
        }
        opcode::LE_SET_RANDOM_ADDRESS => {
            self.random_address = params.try_into().ok();
            self.complete(opcode, status::SUCCESS, &[]);
        }
        opcode::LE_SET_ADVERTISING_DATA | opcode::LE_SET_SCAN_RESPONSE_DATA => {
            let data = match params.split_first() {
                Some((&len, data)) => data.get(..usize::from(len)).unwrap_or(data),
                None => &[],
            };
            if opcode == opcode::LE_SET_ADVERTISING_DATA {
                self.advertising_data = data.to_vec();
            } else {
                self.scan_response = data.to_vec();
            }
            self.complete(opcode, status::SUCCESS, &[]);
        }
        opcode::LE_SET_ADVERTISING_ENABLE => {
            self.advertising = params.first() == Some(&1);
            self.wake_central();
            self.complete(opcode, status::SUCCESS, &[]);
        }
        opcode::DISCONNECT => self.disconnect_command(opcode),
        // The controller keeps no buffers for the host to count.
        opcode::HOST_NUMBER_OF_COMPLETED_PACKETS => {}
        opcode::SET_EVENT_MASK
        | opcode::SET_EVENT_MASK_PAGE_2
        | opcode::LE_SET_EVENT_MASK
        | opcode::HOST_BUFFER_SIZE
        | opcode::LE_SET_ADVERTISING_PARAMETERS
        | opcode::LE_CLEAR_FILTER_ACCEPT_LIST => {
            self.complete(opcode, status::SUCCESS, &[]);
        }
        // What a controller says about a command it does not have.
        _ => self.complete(opcode, status::UNKNOWN_COMMAND, &[]),
    }
}

/// Command Complete: one more command may be sent, this one's opcode, its
/// status, and what it returns.
fn complete(&mut self, opcode: u16, status: u8, returns: &[u8]) {
    let [lo, hi] = opcode.to_le_bytes();
    let mut params = vec![1, lo, hi, status];
    params.extend_from_slice(returns);
    self.event(0x0e, &params);
}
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
/// What the peripheral advertises, once it does.
pub async fn advertisement(&self) -> Advertisement {
    poll_fn(|cx| {
        let mut link = self.0.borrow_mut();
        if link.advertising {
            Poll::Ready(Advertisement {
                address: link.random_address.unwrap_or(link.public_address),
                random: link.random_address.is_some(),
                data: link.advertising_data.clone(),
                scan_response: link.scan_response.clone(),
            })
        } else {
            link.central_waker = Some(cx.waker().clone());
            Poll::Pending
        }
    })
    .await
}

/// Connects to the advertising peripheral: its controller stops
/// advertising and tells its host, with LE Connection Complete, that a
/// central connected.
pub fn connect(&self) -> Result<(), LinkError> {
    let mut link = self.0.borrow_mut();
    if !link.advertising {
        return Err(LinkError::NotAdvertising);
    }
    link.advertising = false;
    link.connected = true;
    link.disconnected = None;
    link.to_central.clear();
    let [handle_lo, handle_hi] = HANDLE.to_le_bytes();
    let mut params = vec![0x01, status::SUCCESS, handle_lo, handle_hi];
    // The peripheral's role, the central's random address.
    params.extend_from_slice(&[0x01, 0x01, 0x11, 0x22, 0x33, 0x44, 0x55, 0xc6]);
    // A 30 ms interval (24 × 1.25 ms), no latency, a 4 s supervision
    // timeout (400 × 10 ms), and the central's clock accuracy.
    params.extend_from_slice(&[24, 0, 0, 0, 0x90, 0x01, 0]);
    link.event(0x3e, &params);
    Ok(())
}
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
/// Every primary service: Read By Group Type over all handles, again and
/// again from where the last answer ended, until the server finds no more.
pub async fn services(&self) -> Result<Vec<Service>, AttError> {
    let mut services = Vec::new();
    let mut start = 0x0001;
    loop {
        let mut request = vec![att::READ_BY_GROUP_TYPE_REQ];
        request.extend(le(start));
        request.extend(le(0xffff));
        request.extend(le(PRIMARY_SERVICE));
        let answer = match self.request(&request).await {
            Err(error) if error.code() == Some(ATTRIBUTE_NOT_FOUND) => break,
            answer => answer?,
        };
        // The response, the length of each entry, then start, end and UUID
        // in each.
        let [att::READ_BY_GROUP_TYPE_RSP, len, entries @ ..] = answer.as_slice()
        else {
            return Err(unexpected(&answer));
        };
        for entry in list_entries(entries, *len) {
            let [s0, s1, e0, e1, uuid @ ..] = entry else {
                return Err(unexpected(&answer));
            };
            services.push(Service {
                start: u16::from_le_bytes([*s0, *s1]),
                end: u16::from_le_bytes([*e0, *e1]),
                uuid: Uuid::from_le_bytes(uuid)
                    .ok_or_else(|| unexpected(&answer))?,
            });
        }
        // On past the last service found; a server that goes back ends the
        // search instead of looping.
        match services.last().and_then(|last| last.end.checked_add(1)) {
            Some(next) if next > start => start = next,
            _ => break,
        }
    }
    Ok(services)
}
```

A real phone's GATT client does the same, with more care about MTUs and long values.

### A phone in a test

The test harness runs the peripheral and a script side by side on one thread:

```rust
/// What the rest of the firmware shares with the BLE task, and what it
/// reported.
pub struct Lab {
    pub readings: Watch<CriticalSectionRawMutex, Reading, 2>,
    pub settings: Watch<CriticalSectionRawMutex, Settings, 2>,
    events: RefCell<Vec<Event>>,
}

impl Lab {
    pub fn new() -> Self {
        let lab = Self {
            readings: Watch::new(),
            settings: Watch::new(),
            events: RefCell::new(Vec::new()),
        };
        lab.settings.sender().send(Settings::default());
        lab
    }

    /// Runs the peripheral and `script`, the phone, side by side until the
    /// script ends; five seconds at most.
    pub fn run(&self, script: impl AsyncFnOnce(&Central)) {
        let (transport, central) = lab_central::link(MAC);
        // As on the S3: HCI bytes behind bt-hci's ExternalController.
        let controller: ExternalController<_, 10> = ExternalController::new(transport);
        let shared = Shared {
            readings: &self.readings,
            settings: &self.settings,
        };
        let advertising = Advertising {
            address: advert::static_address(MAC),
            round: ROUND,
        };
        let report = |event| self.events.borrow_mut().push(event);
        let peripheral = serve(controller, advertising, shared, report);
        let phone = with_timeout(Duration::from_secs(5), script(&central));
        match block_on(select(peripheral, phone)) {
            Either::First(result) => panic!("the peripheral stopped: {result:?}"),
            Either::Second(Err(_)) => panic!("the script did not finish in 5 s"),
            Either::Second(Ok(())) => {}
        }
    }

    pub fn events(&self) -> Vec<Event> {
        self.events.borrow().clone()
    }

    pub fn reading(&self, centi_celsius: i32, centi_percent: u32) {
        self.readings.sender().send(Reading {
            centi_celsius: Some(centi_celsius),
            centi_percent: Some(centi_percent),
        });
    }
}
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
#[test]
fn a_scanner_finds_the_lab_monitor() {
    let lab = Lab::new();
    lab.run(async |central| {
        let advertisement = central.advertisement().await;
        assert!(advertisement.random);
        assert_eq!(advertisement.to_string(), "E4:58:7C:12:1A:2B");
        assert_eq!(advertisement.name().as_deref(), Some("LabMonitor-1A2B"));
        assert_eq!(advertisement.services(), [0x181a]);
        // What the host told the controller, in order, before it advertised.
        assert_eq!(
            central.commands(),
            [
                opcode::RESET,
                opcode::LE_SET_RANDOM_ADDRESS,
                opcode::SET_EVENT_MASK,
                opcode::SET_EVENT_MASK_PAGE_2,
                opcode::LE_SET_EVENT_MASK,
                opcode::LE_READ_FILTER_ACCEPT_LIST_SIZE,
                opcode::LE_READ_BUFFER_SIZE,
                opcode::HOST_BUFFER_SIZE,
                opcode::READ_BD_ADDR,
                opcode::LE_SET_ADVERTISING_PARAMETERS,
                opcode::LE_SET_ADVERTISING_DATA,
                opcode::LE_SET_SCAN_RESPONSE_DATA,
                opcode::LE_SET_ADVERTISING_ENABLE,
            ]
        );
    });
    assert_eq!(lab.events(), [Event::Advertising]);
}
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
#[test]
fn a_phone_reads_the_temperature_and_hears_it_change() {
    let lab = Lab::new();
    lab.reading(2150, 4520);
    lab.run(async |central| {
        central.advertisement().await;
        central.connect().unwrap();
        let phone = Client::new(central);
        let temperature = phone
            .find(ENVIRONMENTAL_SENSING, TEMPERATURE)
            .await
            .unwrap();
        assert_eq!(
            temperature.properties,
            properties::READ | properties::NOTIFY
        );
        // 21.50 degrees: 2150 = 0x0866, least significant byte first.
        assert_eq!(
            phone.read(temperature.value_handle).await.unwrap(),
            [0x66, 0x08]
        );

        phone.subscribe(&temperature).await.unwrap();
        lab.reading(2155, 4520);
        let notification = phone.notification().await.unwrap();
        assert_eq!(notification.handle, temperature.value_handle);
        assert_eq!(notification.value, [0x6b, 0x08]);
        // The humidity did not change, and nobody subscribed to it: the next
        // notification is the next temperature.
        lab.reading(2160, 4530);
        let notification = phone.notification().await.unwrap();
        assert_eq!(notification.value, [0x70, 0x08]);
        // The new humidity was stored but not notified: a read returns it,
        // and the link carried two notifications in all.
        let humidity = phone.find(ENVIRONMENTAL_SENSING, HUMIDITY).await.unwrap();
        assert_eq!(
            phone.read(humidity.value_handle).await.unwrap(),
            [0xb2, 0x11]
        );
        let notifications = central
            .trace()
            .iter()
            .filter(|entry| {
                matches!(entry, Entry::Pdu { sender: Sender::Peripheral, bytes }
                    if bytes.first() == Some(&0x1b))
            })
            .count();
        assert_eq!(notifications, 2);
    });
}
```

It finds the Temperature characteristic by its UUIDs, checks its properties, reads
21.50 °C, subscribes, and hears 21.55 °C and then 21.60 °C as the sensor's readings
change. The humidity changes too in the last reading, but the phone did not subscribe
to it: the trace holds two notifications in all, and a read gets the new humidity.

The third writes the alarm limits:

```rust
#[test]
fn a_phone_sets_the_alarm_limits_and_bad_ones_are_refused() {
    let lab = Lab::new();
    lab.run(async |central| {
        central.advertisement().await;
        central.connect().unwrap();
        let phone = Client::new(central);
        let limits = phone.find(LAB_SERVICE, ALARM_LIMITS).await.unwrap();
        let handle = limits.value_handle;
        let defaults = limits::encode(&Settings::default());
        assert_eq!(phone.read(handle).await.unwrap(), defaults);
        // Its user description, for a generic app to show.
        let descriptors = phone.descriptors(&limits).await.unwrap();
        assert_eq!(descriptors, [(handle + 1, Uuid::Short(0x2901))]);
        let description = phone.read(handle + 1).await.unwrap();
        assert_eq!(description, b"Alarm limits, 0.01 C");

        // 15.00 to 28.00 degrees.
        let wanted = [0xdc, 0x05, 0xf0, 0x0a];
        phone.write(handle, &wanted).await.unwrap();
        assert_eq!(phone.read(handle).await.unwrap(), wanted);

        // Two bytes, then a low limit above the high one.
        let short = phone.write(handle, &[0xdc, 0x05]).await.unwrap_err();
        assert_eq!(short.code(), Some(0x0d));
        let swapped = phone
            .write(handle, &[0xf0, 0x0a, 0xdc, 0x05])
            .await
            .unwrap_err();
        assert_eq!(swapped.code(), Some(0x13));
        assert_eq!(phone.read(handle).await.unwrap(), wanted);
    });
    let settings = lab.settings.try_get().unwrap();
    assert_eq!((settings.alarm_low, settings.alarm_high), (1500, 2800));
    assert_eq!(
        lab.events(),
        [
            Event::Advertising,
            Event::Connected,
            Event::LimitsChanged {
                low: 1500,
                high: 2800
            },
            Event::LimitsRefused(Refused::Length),
            Event::LimitsRefused(Refused::NotAllowed),
        ]
    );
}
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
# Which primary services are there, from handle 1 on?
> Read By Group Type Request  10 01 00 ff ff 00 28
< Read By Group Type Response 11 06 01 00 05 00 00 18 06 00 06 00 01 18 07 00
                              0d 00 1a 18
> Read By Group Type Request  10 0e 00 ff ff 00 28
< Read By Group Type Response 11 14 0e 00 ff ff 00 d0 a0 b0 26 20 1e 8b 20 4e
                              de c0 00 00 b5 1a
# Which characteristics has Environmental Sensing?
> Read By Type Request        08 07 00 0d 00 03 28
< Read By Type Response       09 07 08 00 12 09 00 6e 2a 0b 00 12 0c 00 6f 2a
> Read By Type Request        08 0c 00 0d 00 03 28
< Error Response              01 08 0c 00 0a
# Read the temperature.
> Read Request                0a 09 00
< Read Response               0b 66 08
# Subscribe: find its descriptors, write 1 into the CCCD.
> Find Information Request    04 0a 00 0a 00
< Find Information Response   05 01 0a 00 02 29
> Write Request               12 0a 00 01 00
< Write Response              13
# The sensor reads 21.55 degrees.
< Handle Value Notification   1b 09 00 6b 08
# Which characteristics has the Lab Monitor's own service?
> Read By Type Request        08 0e 00 ff ff 03 28
< Read By Type Response       09 15 0f 00 0a 10 00 00 d0 a0 b0 26 20 1e 8b 20
                              4e de c0 01 00 b5 1a
> Read By Type Request        08 10 00 ff ff 03 28
< Error Response              01 08 10 00 0a
# Set the alarm limits to 15.00 and 28.00 degrees.
> Write Request               12 10 00 dc 05 f0 0a
< Write Response              13
# Set them the wrong way round.
> Write Request               12 10 00 f0 0a dc 05
< Error Response              01 12 10 00 13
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
#[test]
fn a_link_lost_before_it_was_accepted_costs_one_round() {
    let lab = Lab::new();
    lab.run(async |central| {
        central.advertisement().await;
        // Connection Complete and Disconnection Complete reach the host
        // together: the application never sees this connection.
        central.connect().unwrap();
        central.disconnect();
        let lost = Instant::now();
        // The round ends, and the next one advertises again.
        central.advertisement().await;
        assert!(lost.elapsed() <= ROUND * 2);
        central.connect().unwrap();
        let phone = Client::new(central);
        phone
            .find(ENVIRONMENTAL_SENSING, TEMPERATURE)
            .await
            .unwrap();
    });
    assert_eq!(lab.events(), [Event::Advertising, Event::Connected]);
}
```

The tests use rounds of 250 ms, so the test finishes in about a quarter of a second.
With rounds longer than the five-second limit, it fails as the first version did. A
round on the board is 30 seconds: advertising pauses briefly twice a minute, while the
host turns it off and on again, which no phone notices.

The reconnect test now does what it was meant to, with two visits that each discover
something before they leave:

```rust
#[test]
fn the_monitor_advertises_again_when_the_phone_leaves() {
    let lab = Lab::new();
    lab.run(async |central| {
        for _ in 0..2 {
            central.advertisement().await;
            central.connect().unwrap();
            let phone = Client::new(central);
            phone
                .find(ENVIRONMENTAL_SENSING, TEMPERATURE)
                .await
                .unwrap();
            central.disconnect();
            assert_eq!(central.disconnected(), Some(Disconnected::ByCentral));
        }
        central.advertisement().await;
    });
    let visit = [
        Event::Advertising,
        Event::Connected,
        // 0x13: Remote User Terminated Connection.
        Event::Disconnected { reason: 0x13 },
    ];
    assert_eq!(
        lab.events(),
        [&visit[..], &visit[..], &[Event::Advertising]].concat()
    );
}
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
such build: esp-radio gives the S31 Bluetooth, but esp32sim does not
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
> **Run on a board:** Not yet. The Freenove ESP32-S3 camera board (Appendix I) ran every
> program the book emulates, in two runs. `ch20_ess_peripheral` was built for both and
> run in neither, on the board as in esp32sim, because it needs a phone to talk to.
> Every item above is still to be tried.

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
- esp32sim 0.5.0 cannot run esp-radio's BLE (Trial T6), and it has no S31 Bluetooth
  model, though esp-radio has S31 Bluetooth. Range, timing, pairing and coexistence
  with Wi-Fi are for a board.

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
