# Chapter 18 · Wi-Fi and embassy-net

> [!NOTE]
> **Sketch, 7 December 2026.** Part IV, first chapter. Builds on Chapters 5 (Embassy and
> esp-rtos), 6 (channels and `Watch`), 8 (the heap) and 10 (the harness). Chips: S31 yes,
> shown by cube-exploration (esp-radio joining esp32sim's virtual access point, DHCP, DNS
> and TLS 1.3 on the emulated S31, at esp32sim `b460f2a5`); S3 waits for Trial T5. Boards:
> `none` and `mosaico` (S31), `none` and `waveshare-lcd4b` (S3); the network is the
> emulator's, not the board's. Crates: `esp-radio` =1.0.0-beta.1 (feature `wifi`),
> `embassy-net` 0.9, `esp-alloc` 0.11, `static_cell`. Plan: Sections 5.2, 5.3, 6, 7 and 9.

Until now every program in this book has lived inside its own chip. It read sensors,
drew on a panel and printed to a console, and nothing outside the board knew it existed.
A Lab Monitor that only shows its values on the wall is useful; one that sends them to a
server, takes its time from the network and can be configured from a laptop is far more
useful. This chapter connects the device to a network.

Two layers make that happen, and they are separate crates for a good reason. The radio
layer, esp-radio, starts Espressif's Wi-Fi driver, scans, joins an access point and
moves Ethernet frames in and out. The network layer, embassy-net on top of smoltcp,
knows nothing about radios: it takes frames from any driver and gives you DHCP, DNS,
and TCP and UDP sockets that you `await`, as you would a tokio socket. The same
embassy-net code runs over Ethernet or a USB network adapter, and that split is what
lets the chapter test most of its logic without a radio.

The emulator makes this chapter unusual. esp32sim puts a virtual access point on the
air, with a small network behind it: DHCP, DNS, SNTP, and a NAT that relays your
firmware's TCP and UDP connections to your computer's real network. You can watch
every frame in a pcap file or in the browser page's Network panel, start a server on
the device and open it from your browser with `--hostfwd`, and make a run reproducible
by keeping it off the internet. What the emulator does not give you is radio physics:
signal strength, interference and range are a board's problem, and the chapter says
where.

**In this chapter you will learn:**
- what esp-radio does, why it needs a heap, and how to start its Wi-Fi controller
- how to scan for networks and join one, and what the disconnect reasons mean
- how embassy-net's stack and runner fit into Embassy, and how DHCP brings it up
- how to resolve names and use TCP and UDP sockets, and how to get the time with SNTP
- how to recover from a lost network without restarting the device
- how to run the network in esp32sim: `--wifi`, the NAT, `--hostfwd`, pcap and the page
- how soft-AP mode serves a setup page to a device that knows no network yet

## Two layers: the radio and the stack

Plan:
- The picture: application tasks → embassy-net (`Stack`, sockets) → a driver trait →
  esp-radio's Wi-Fi interface → Espressif's closed Wi-Fi libraries → the MAC and the
  radio. A diagram (`ch18-layers.dot`).
- Why the radio is a closed library (`esp-wifi-sys-*`), what esp-radio wraps around it
  (an OS adapter for the blob: tasks, queues, timers, memory), and why that is the one
  place in the book where a heap is required. Plan Section 7: "esp-radio's drivers
  require one". What happens without `heap_allocator!` (check the failure mode).
- On a laptop the OS glues driver and TCP/IP stack together; here `main` does it.

## Starting the radio and joining a network

Plan:
- `esp_radio::wifi::WifiController::new(peripherals.WIFI, Default::default())`, the
  station interface (`Interface::station()`), and the configuration as
  `Config::Station(StationConfig)` set with `set_config`. Every name checked against
  esp-radio 1.0.0-beta.1 before writing; the builder methods of `StationConfig` (check).
- Scanning with `scan_async` and what each result carries (SSID, channel, signal,
  security). Joining with `connect_async`, which returns once the station is
  associated and the four-way handshake is done.
- Disconnect reasons (`DisconnectReason`): which mean "wrong passphrase" and which
  mean "not found". cube-exploration's grouping: authentication failures and handshake
  timeouts are a wrong passphrase, everything else a network not found.
- The connection task: one task owns the controller, waits on
  `wait_for_disconnect_async`, and reports state to the rest of the firmware over a
  `Watch` (Chapter 6), so the display can show "offline" without knowing about radios.

> [!NOTE]
> **Changed in esp-hal 1.x:** older tutorials use `esp-wifi` with an `EspWifiController`
> and an explicit `init` that takes a timer and the RNG. In 2026 the crate is esp-radio,
> beta.2 is yanked, and the book pins `=1.0.0-beta.1`. Appendix C maps the old names.

## embassy-net: the stack, the runner and DHCP

The network stack has to run all the time, not only when your code reads a socket: it
answers ARP, renews the DHCP lease and retransmits lost TCP segments. In embassy-net
that work is a `Runner`, and you give it a task of its own whose only job is to call
`run()` forever. Your code holds the `Stack`, a cheap handle that you copy into every
task that needs the network. This is the same pattern as Chapter 6's channels: one
task owns the state, the others hold a handle and wait.

Plan:
- `embassy_net::new(driver, config, resources, seed)` returns `(Stack, Runner)`.
  `StackResources<N>` in a `StaticCell`; N is the number of sockets plus DHCP and DNS
  (check the count rule). The seed from the chip's RNG.
- `Config::dhcpv4(Default::default())`, then `stack.wait_link_up()` and
  `stack.wait_config_up()`, and `config_v4()` for the address. A static address for
  comparison.
- Features: `dhcpv4`, `dns`, `tcp`, `udp`, `medium-ethernet`, `proto-ipv4` (check).

## Names, sockets and time

Plan:
- DNS: `stack.dns_query(name, DnsQueryType::A)`; esp32sim's 10.0.2.3 forwards to the
  host's resolver.
- TCP: `TcpSocket` with buffers the caller owns (static, never allocated), `connect`,
  `set_timeout`, `embedded-io-async`'s `Read` and `Write`. A client that sends one line
  per reading to a server on the host.
- UDP: `UdpSocket` with its metadata buffers; a datagram per reading as the cheaper
  alternative, and what you lose (delivery, order).
- SNTP: one UDP exchange to a server, a 48-byte packet, and the conversion from NTP's
  1900 epoch. Written by hand in the logic crate (host-tested), or a crate (check
  `sntpc` with embassy-net 0.9). Keeping wall time as an offset from `Instant`.

## When the network goes away

Plan:
- The states: down, joining, joined without an address, up. A state machine in the
  chapter's logic crate, tested on the host: retries with growing delays and a cap, as
  cube-exploration's `cube-core` does for its channel.
- Sockets after a lost link: what embassy-net reports, closing and reopening, and why
  a TCP connection rarely survives a new DHCP lease.
- Testing it: the harness takes the access point off the air and puts it back through
  esp32sim's library, as cube-exploration's `cube_board::air` does; the CLI has no
  script command for that (check).

## The network in the emulator

esp32sim's `--wifi ssid=lab,psk=lab-pass` puts an access point on the air and a whole
network behind it. Your station gets 10.0.2.15, the gateway is 10.0.2.2 and the
resolver 10.0.2.3, and outbound connections leave through ordinary sockets on your
computer, with no root rights and no virtual network device. Give `--wifi` several
times for several access points (up to eight), and `--wifi-nearby` for networks that a
scan lists but that cannot be joined.

Plan:
- `--net none,epoch=S`: the subnet still answers DHCP, DNS and SNTP, nothing leaves
  the emulator, and SNTP gives a fixed time, so a run is reproducible. Every golden test
  in this part uses it.
- `--hostfwd tcp:127.0.0.1:8080-:80`: a browser on the host reaches a server on the
  device. The SYN comes from 10.0.2.2. A connection made before the firmware listens
  is reset, as with QEMU.
- `--pcap FILE` (emulated-time stamps, readable while the run goes on) and the `--web`
  page's Network panel with its dissector. One capture of the DHCP exchange and one of
  a TCP session, read in Wireshark.
- `--debug net`, `--debug wifi-frames` and the end-of-run `[emu] wifi/net/nat` lines.
- What a wrong passphrase looks like: the access point drops message 2 of the
  handshake and resends message 1 every second, as hostapd does (esp32sim #449, #450,
  filed by the author).

> [!NOTE]
> **Emulator:** the virtual air carries frames, not radio waves. Frames are plaintext
> framed as CCMP, there is one station, no roaming, no power save, no WPA3, and no
> multicast or mDNS across the NAT, so `name.local` does not resolve. Signal strength
> is whatever the access point's spec says. ICMP echo is answered inside the emulator,
> so a ping proves nothing about reachability.

## Soft-AP mode for first-time setup

Plan:
- The problem: a new device knows no network, so it opens one of its own and serves a
  setup page. esp-radio's `Config::AccessPoint` and `Interface::access_point()`, and a
  DHCP server on the device (check which crate; embassy-net has no server).
- In the emulator: `--wifi-sta ssid=LabMonitor-Setup,psk=...` is a virtual laptop that
  joins the device's access point, and `--hostfwd` through it opens the device's page
  from the host browser. The page itself is Chapter 19's.
- `Config::AccessPointStation` and esp32sim's `examples/wifi-apsta` for both at once.

## The example

- `ch18_scan_join`: scans, prints what it heard, joins the network named in its
  configuration, waits for DHCP and prints its address; run with two `--wifi` access
  points and one `--wifi-nearby`. A second run with a wrong passphrase shows the
  disconnect reason.
- `ch18_tcp_telemetry`: resolves a host name, takes the time over SNTP, and sends one
  line per sensor reading over TCP to a listener on the host (a small Python or Rust
  program in `code/host/`), reconnecting after a lost network. A pcap of the run goes
  with the chapter.
- Chips: S31 first (`--chip s31`, bare module, then `mosaico`); the S3 when T5 passes.

## The Lab Monitor

The network task and the connection state machine of the Lab Monitor: it joins the
network in its settings (Chapter 21 stores them), shows its state on the dashboard
through a `Watch`, and keeps the time from SNTP for the history charts' axis.
Telemetry over MQTT is Chapter 19's.

## On a board

- Range, interference and a weak signal: watch the RSSI that a scan reports and the
  reconnects in a day's log; none of it happens in the emulator.
- Power: the radio dominates the current draw (Chapter 23).
- Antennas: a PCB antenna next to a metal case is not the same antenna in free air.

> [!IMPORTANT]
> **Open questions.** T5: does esp-radio 1.0.0-beta.1 join a `--wifi` access point on
> the emulated S3 (the same closed libraries esp32sim already runs under ESP-IDF, but
> through esp-radio's OS adapter), with DHCP, DNS, TCP and TLS? On the S31, confirm the
> CLI path (`--chip s31 --wifi ...` with an espflash image), since cube-exploration
> booted through the library. Check every esp-radio name above, the embassy-net
> features and socket counts, the heap size esp-radio needs (cube-exploration's
> firmware grew its heap to 160 KiB with Wi-Fi; measure ours) and the image size
> against the partition (cube-exploration needed a 1.5 MB app partition). Choose the
> SNTP path and the soft-AP DHCP server. Decide how the harness drops the access point.
> Risk: esp-radio is a beta, and a beta.2 or 1.0 during writing may rename things.
