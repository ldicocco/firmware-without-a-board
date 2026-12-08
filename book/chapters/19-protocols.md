# Chapter 19 · Application Protocols: HTTP, MQTT, WebSockets and TLS

> [!NOTE]
> **Sketch, 7 December 2026.** Part IV, second chapter. Builds on Chapter 18 (the stack
> and sockets), Chapter 8 (the heap, for the `serde_json` comparison), Chapter 6
> (channels) and Chapter 10 (the harness, which here also runs the servers on the host).
> Chips: S31 yes (cube-exploration ran a WebSocket client over TLS 1.3 with embedded-tls
> on the emulated S31); S3: Wi-Fi, DHCP, DNS and TCP pass (Trial T5, Chapter 18), TLS
> to confirm here. Boards: as Chapter 18. Crates: `serde`,
> `postcard` 1.1, `serde-json-core`, `serde_json` (with `alloc`), `picoserve`,
> `reqwless`, `rust-mqtt` (versions to pin here), `embedded-tls` 0.19.0. Plan:
> Sections 6, 7 (the JSON row), 9 and 10.

Chapter 18 gave the Lab Monitor sockets: it can open a TCP connection and send bytes.
Bytes are not yet a conversation. A broker expects MQTT packets, a browser expects HTTP,
and a server on the internet expects TLS before it will say anything at all. This
chapter puts the protocols on top of the sockets, one at a time, and asks the same
three questions of each: how many bytes of RAM it costs, whether it needs the heap, and
what happens when the network goes away in the middle.

Most of these protocols are text or simple framing, and the hard part is not the
parsing but the shape of the program around it. A server has to serve a page while the
sensors keep sampling; an MQTT client has to keep its connection alive with pings while
it waits for the next reading; a TLS handshake computes for a long time and must not
starve the display. Embassy's tasks and channels from Chapters 5 and 6 carry all of
this, and the chapter ends with a cost that Chapter 22 will fix.

Everything runs in the emulator against real programs on your computer: a browser
opening the device's configuration page through `--hostfwd`, a Mosquitto broker
receiving its telemetry through the NAT, and a TLS server whose certificate the device
checks. The harness of Chapter 10 starts those programs for the tests, so a golden run
needs no internet.

**In this chapter you will learn:**
- how to serialize data with serde in `no_std`: `postcard`, `serde-json-core`, and
  `serde_json` with `alloc`, and what each costs
- how to serve a configuration page and a small JSON API from the device with picoserve
- how to fetch from an HTTP server with reqwless
- how MQTT works and how to send telemetry to a broker with rust-mqtt
- how a WebSocket upgrades an HTTP connection, and when it beats MQTT
- how TLS 1.3 works on a microcontroller with embedded-tls: certificates, random numbers
  and memory
- how to choose a protocol for a device like the Lab Monitor

## Serialization: three ways to say the same thing

Plan:
- One `Reading` struct with `#[derive(Serialize, Deserialize)]` in the logic crate,
  encoded three ways: `postcard` (compact binary, for device to device and flash),
  `serde-json-core` (JSON into a fixed buffer, `heapless::String` fields), `serde_json`
  with `alloc` (JSON into a `String`, the familiar API).
- A table measured from the chapter's own builds: encoded size, code size added to the
  image, and whether the heap is touched. Plan Section 7's rule: each allocation says why.
- Host tests that round-trip all three, and one that feeds malformed input.

## An HTTP server: the configuration page

Plan:
- HTTP/1.1 in five minutes: request line, headers, body, `Content-Length`, keep-alive.
- picoserve: a router, handlers as async functions, state shared through a reference,
  a fixed number of connection tasks, each with its own buffers (check the 2026 API and
  its embassy-net integration). Static HTML compiled into the image with
  `include_str!`.
- A form that changes the alarm thresholds and the network name; the values go over a
  channel to the settings task (stored in Chapter 21).
- In the emulator: `--hostfwd tcp:127.0.0.1:8080-:80`, then `http://127.0.0.1:8080/` in
  your browser. A request made before the firmware listens is reset (Chapter 18).

## An HTTP client

Plan:
- reqwless over embassy-net's TCP and DNS: a GET of a small JSON document (the time
  zone and the lab's name from a server on the host), parsed with `serde-json-core`
  (check reqwless's client types and buffer sizes).
- What the response buffer's size limits, and how a large body must be streamed.

## MQTT: telemetry to a broker

Plan:
- The model: a broker, topics, publish and subscribe, QoS 0 and 1, retained messages,
  the keep-alive and the last will. Why it suits telemetry: the device dials out, so no
  inbound port is needed, and many readers share one stream.
- rust-mqtt's client (check the version for embassy-net 0.9 and its buffer API):
  connect, publish one reading per topic (`lab/<id>/temperature`), subscribe to
  `lab/<id>/set/#` for remote settings, ping on time.
- The broker: Mosquitto on the host. The NAT dials the address the firmware names, and
  10.0.2.2 (the gateway) does not reach the host's loopback, so the firmware dials the
  host's LAN address, or the harness gives the NAT a transport of its own that maps the
  gateway to 127.0.0.1, as cube-exploration's `HostLoopback` does.
- Reconnecting after Chapter 18's lost network, with the last will announcing it.

## WebSockets

Plan:
- The upgrade: an HTTP request with `Sec-WebSocket-Key`, the answer's accept hash
  (SHA-1 and base64), then frames: opcodes, masking from client to server, pings.
- Live values on the configuration page: the device pushes one JSON message per
  reading to every open page (picoserve's WebSocket support, check).
- A case study: cube-exploration wrote its own RFC 6455 client in a host-tested
  `no_std` module (375 lines with comments) rather than adopt a crate whose async API
  did not fit embassy-net's sockets. The point for the reader: a small protocol is a
  logic crate you can test against the RFC's own examples.
- MQTT or WebSocket: one broker for many readers against a direct line to one page.

## TLS 1.3 with embedded-tls

TLS is the protocol that costs the most on a small device, and it is worth knowing
where the cost goes. The handshake agrees on keys with elliptic-curve arithmetic,
checks the server's certificate chain with a signature check per certificate, and only
then sends your first byte. embedded-tls does all of it in Rust, without an allocator,
in buffers you hand it. It speaks only TLS 1.3, so the server must offer it.

Plan:
- `TlsConfig` with the server name, `TlsContext`, `TlsConnection::new(socket, read
  buffer, write buffer)` and `open` (names checked in 0.19.0; the record buffer sizes,
  check). The cipher suite `Aes128GcmSha256` with P-256.
- Certificates: what an anchor is, and what embedded-tls's verifier checks. It takes
  one anchor, which must have signed the last certificate the server sends, and builds
  no path, so the device keeps one anchor per chain shape (cube-exploration, D-94). Its
  `rsa` feature for chains signed with RSA. `UnsecureProvider` skips verification, and
  the book uses it only to show why you must not.
- Random numbers: the handshake needs real ones. esp-hal's `Rng`; Espressif documents
  the generator as true random while the radio is on. esp-hal 1.2.3 has no `Trng` for
  the S31 (esp-hal's `main` does).
- Memory: the record buffers, the stack depth of the handshake, and the image growth,
  each measured.
- The handshake's time: it computes for 120 to 270 ms of emulated time without
  yielding (cube-exploration, Section 5.2 of the plan). Every other task on the same
  executor waits. The chapter shows the symptom; Chapter 22 fixes it.
- Reads are not cancel-safe (a record's header is read into a local), so a connection
  is split into a reader and a writer task rather than used inside `select`.

> [!NOTE]
> **Emulator:** esp32sim models the AES, SHA and RSA accelerators, and ESP-IDF's TLS
> uses them. embedded-tls computes in software (check whether any of its providers can
> use esp-hal's accelerators), so in this chapter they stay idle; the `[emu] crypto:`
> line shows it. esp32sim's random numbers repeat from run to run, which is right for
> golden tests and wrong for keys: a device must never derive a long-lived secret from
> them in the emulator.

## Choosing a protocol

Plan:
- A table: HTTP server, HTTP client, MQTT, WebSocket, raw TCP; who dials whom, inbound
  ports, RAM, heap, fit for telemetry, configuration and live views.
- The Lab Monitor's choice: MQTT for telemetry, HTTP for configuration, a WebSocket for
  the live page, TLS wherever the far end is not on the bench.

## The example

- `ch19_config_page`: picoserve serves the settings form and a WebSocket of live
  readings; opened from the host browser through `--hostfwd`.
- `ch19_mqtt_telemetry`: publishes the Lab Monitor's readings to Mosquitto on the host
  and takes threshold changes from a subscribed topic.
- `ch19_tls_fetch`: resolves a name, opens TLS 1.3 to a test server with its own CA
  (generated in `code/host/`), checks the chain, fetches one JSON document, and prints
  how long the handshake took in emulated time.
- Chips: S31 yes; S3 yes for the network (T5), TLS to confirm. Golden runs use `--net none,epoch=S` where nothing must
  leave the emulator, and the harness's servers otherwise.

## The Lab Monitor

Telemetry over MQTT, the configuration page with its live view, and TLS for a broker
off the bench. The settings the page changes are stored in Chapter 21; the late frames
the handshake causes are fixed in Chapter 22.

## On a board

- A real broker on the LAN or in the cloud, and real certificates with expiry dates:
  check validity only once the device knows the time (SNTP, Chapter 18).
- Latency and lost packets that the emulator's NAT does not add; test reconnects by
  switching the access point off.
- The handshake's duration in wall time at 240 MHz (S3) and 320 MHz (S31), compared
  with the emulated figure.

> [!IMPORTANT]
> **Open questions.** Pin picoserve, reqwless and rust-mqtt against embassy-net
> 0.9.1 and embedded-io-async 0.7, and check that each builds for both targets; none is
> in the plan's Section 6 yet. Check picoserve's WebSocket support and its connection
> model. Decide how the harness reaches the host's servers (the LAN address, or a
> `NatTransport` that maps 10.0.2.2 to loopback, which would be a candidate upstream
> change; Chapter 18's harness has `Collector`, a `NatTransport` inside the test, to
> build on). Measure embedded-tls's buffers, stack and image cost, and whether its
> handshake can use the chip's accelerators. Decide the TLS server for the golden run
> (rustls on the host). Plan inconsistency: Section 11's entry names WebSockets only
> in the title; this sketch gives them a section.
