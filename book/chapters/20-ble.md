# Chapter 20 · Bluetooth LE

> [!NOTE]
> **Sketch, 7 December 2026.** Part IV, third chapter. Builds on Chapters 5 and 6
> (tasks and channels), 8 (the heap, which esp-radio needs) and 10 (the harness), and
> on Chapter 18 for esp-radio. Chips: S3 only, per Trial T6. The S31 cannot follow:
> esp-radio 1.0.0-beta.1 brings the S31's Wi-Fi and 802.15.4 but not Bluetooth, and
> esp32sim has no S31 Bluetooth model. Boards: `none` and `waveshare-lcd4b` (S3).
> Crates: `esp-radio` =1.0.0-beta.1 (feature `ble`), `trouble-host` and `bt-hci`
> (0.8.0 and the matching `bt-hci`, to check in T6). Emulator: `--ble`, the raw ATT seam
> (esp32sim #455) and Web Bluetooth (#457), both merged on 6 December 2026. Plan:
> Sections 5.3, 6, 9 and 10; open decision 2.

Wi-Fi connects the Lab Monitor to a network. Bluetooth LE connects it to the phone or
laptop in the hand of whoever stands in front of it. A technician walks up, opens a page
or an app, and reads the temperature, humidity and pressure without joining any network
and without the device knowing anything about the building's infrastructure. That is
what BLE is for: short, cheap, occasional conversations with something nearby.

BLE has a vocabulary of its own, and most of it is about data, not radio. A device
advertises that it exists. A central connects to it. The device then exposes a GATT
database: services, each a group of characteristics, each a value with a UUID, some
properties (read, write, notify) and descriptors. A thermometer is not a stream of
bytes but a characteristic called Temperature inside a service called Environmental
Sensing, and any client that knows the Bluetooth SIG's numbers can read it. This chapter
builds exactly that service, with trouble-host, a BLE host stack written in Rust, on
top of esp-radio's controller.

The emulator gives the chapter its testing story. esp32sim's `--ble` replaces the chip's
closed Bluetooth controller with a packet-level one and puts a virtual central next to
the device. A script can connect, discover, read and subscribe; a host test can speak
raw ATT to your GATT server through the library; and the browser page can hand a real
Web Bluetooth page the emulated device as if it were across the room. This chapter is
also the one with the largest open risk in Part IV, and its card and its last section
say so.

**In this chapter you will learn:**
- how BLE is organized: advertising, connections, GATT, services, characteristics,
  descriptors and notifications
- how a host stack (trouble-host) talks to a controller (esp-radio) over HCI
- how to build an Environmental Sensing service from the SIG's assigned numbers
- how to notify a connected client when a value changes, and respect its subscription
- how to drive the device from a script, from a host test over raw ATT, and from a Web
  Bluetooth page
- what the emulator leaves out: radio, timing, pairing and encryption

## BLE in one picture

Plan:
- Roles: peripheral and central, advertiser and scanner. The Lab Monitor is a
  peripheral; a phone, a laptop or a browser page is the central.
- Advertising: legacy advertisements of 31 bytes, the flags, the local name, the
  service UUIDs; scan responses.
- GATT: a database of attributes with handles. Services, characteristics with
  properties, the Client Characteristic Configuration descriptor that turns
  notifications on. ATT is the protocol underneath: read, write, notify, MTU exchange.
- The comparison the reader knows: GATT is a tiny typed key-value store with change
  notifications, served over a link with a very small packet size.

## Controller and host: esp-radio and trouble-host

Plan:
- The split: the controller (closed, in esp-radio's blob) handles the link layer; the
  host (trouble-host, Rust) does L2CAP, ATT, GATT and the security manager. HCI is the
  interface between them, and `bt-hci` its types.
- esp-radio's `BleConnector` (in `esp_radio::ble::controller`) as the HCI transport,
  wrapped for trouble-host (check the adapter type and its buffer counts).
- trouble-host's resources, the advertising loop, accepting a connection, and the GATT
  server declared with its macros (check every name against the pinned version).
- Memory: the heap that esp-radio needs again, and trouble-host's static pools.

## An Environmental Sensing service

The Bluetooth SIG has already decided how a thermometer should look over BLE, and
following it costs nothing: any generic BLE tool will display your values with the
right units. The service is Environmental Sensing (`0x181A`). Temperature (`0x2A6E`)
is a signed 16-bit value in hundredths of a degree Celsius, Humidity (`0x2A6F`) an
unsigned 16-bit value in hundredths of a percent, and Pressure (`0x2A6D`) an unsigned
32-bit value in tenths of a pascal, all little-endian. The conversions belong in the
logic crate, where a host test can check them against the specification's examples.

Plan:
- The service with read and notify on each characteristic; a Battery Service is not
  needed (the Lab Monitor is mains-powered).
- Values flow from the sensor pipeline (Chapter 6) through a `Watch`; the BLE task
  notifies only subscribed clients and only on change.
- A writable characteristic of the book's own (a 128-bit UUID) for the alarm threshold,
  validated before it reaches the settings task.

## Driving it from a script

Plan:
- `--ble --elf app.elf`, then script lines: `ble connect`, `ble discover`, `ble read
  HANDLE`, `ble subscribe CCC_HANDLE`, `ble write HANDLE HEX`, `ble disconnect`. The
  `[ble]` lines report advertising data and discovered handles.
- `--ble-nearby` for other devices around the station, which the device would hear if it
  scanned.

> [!NOTE]
> **Emulator:** the virtual controller models one unencrypted LE link, legacy
> advertisements and an ATT MTU of 23, so writes are at most 20 bytes. It does not
> model RF, physical connection timing or the controller's registers, and its security
> manager answers Pairing Not Supported. A service that requires encryption cannot be
> read in the emulator; the chapter's service does not require it.

## A host test over raw ATT

Plan:
- The raw ATT seam (#455): the first `ble att PDU` starts a session in which the test,
  not the emulator's peer, runs the GATT procedures. Through the library the test
  claims the guest's ATT (`Session::claim_att`) and takes events (`take_att`,
  `ble::peer::AttEvent`).
- A test in the harness: discover the service by UUID, read Temperature after a scripted
  sensor value, subscribe and receive two notifications, write a threshold out of range
  and expect an error response. ATT PDUs built and parsed by a small host-side helper.
- Why this layer matters: it tests the GATT database as any client would see it, which
  a unit test of the logic crate cannot.

## A Web Bluetooth page

Plan:
- Web Bluetooth gives a browser page the central role. esp32sim's launcher
  (`web/webble/`) replaces the page's `navigator.bluetooth` with one whose GATT client
  is the emulator's virtual central, running the WebAssembly build of the emulator.
- The book's page: `requestDevice` with the Environmental Sensing filter, read and
  subscribe, show the three values. The same page works unchanged against a real
  board in Chrome.
- esp32sim's own demo for comparison: `examples/s3-ble-candle` (ESP-IDF with NimBLE),
  driven by the unchanged PLAYBULB Candle page.

## The example

- `ch20_ess_peripheral` (S3): advertises `LabMonitor-xxxx`, serves Environmental
  Sensing and the threshold characteristic, notifies on change. Run with a script, with
  the harness's raw-ATT test, and from the book's Web Bluetooth page.

## The Lab Monitor

The BLE Environmental Sensing service of Section 10 of the plan, S3 only. On the
capstone's S31 build the BLE task is compiled out by the board-support crate, and the
dashboard says why.

## On a board

- Range, interference and connection intervals; a phone's BLE scanner app shows the
  advertisement and the service with units.
- Pairing and bonding: a service that changes settings should require an encrypted
  link on a real device, which the emulator cannot test.
- Wi-Fi and BLE on one radio (esp-radio's `coex` feature) matter on silicon only.

> [!IMPORTANT]
> **Open questions.** T6 decides whether the chapter runs in the emulator, and the
> risk is concrete. esp32sim's `--ble` hooks functions by their ESP-IDF names in the
> ELF (`esp_bt_controller_init`, `esp_bt_controller_enable`,
> `esp_vhci_host_register_callback`, `esp_vhci_host_send_packet`,
> `esp_vhci_host_check_send_available`, `xTaskCreatePinnedToCore`, `vTaskDelay`,
> `_bt_controller_bss_start` and `_end`) and starts a FreeRTOS task. esp-radio
> 1.0.0-beta.1 calls the blob's `API_vhci_host_*` directly and has its own scheduler
> shims, so those names are likely absent. T6 must check the symbols of an esp-radio
> BLE build; if they are missing, the fallback is an esp32sim change (issue and pull
> request, D14) or open decision 2 (host logic plus "on a board"). Also check:
> trouble-host's version against esp-radio's `bt-hci` 0.9.0 (the registry has
> trouble-host 0.7.0 on `bt-hci` 0.9; the plan names 0.8.0); whether esp32sim's
> `web/webble/` launcher can load a page of the book's own (it accepts only
> `playbulb-candle` as `?demo=` today, while `?fw=` picks the firmware), which may need
> an upstream change or a page that imports the launcher's modules.
