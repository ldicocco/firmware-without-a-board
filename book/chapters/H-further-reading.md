# Appendix H · Further Reading

The references most useful alongside this book and after it, grouped by topic. The
crates move quickly, and much of what you find online describes older releases. For
anything version-specific, the documentation of the version you use is the authority,
and the crate's source in `~/.cargo/registry/src/` is the last word. Appendix C helps
with code written for older releases.

## This book's code

- **The book's repository**, <https://github.com/ldicocco/firmware-without-a-board>.
  Every program in the book, the host workspace with `sim-harness`, the board models and
  the emulated tests, the golden files, and the tools that build and run them
  (`tools/fw.py`, `tools/run_examples.py`, and `tools/board_run.py` for a board).
  Appendix A sets it up, and Appendix I runs it on a board.

## Embedded Rust

- **The Rust Programming Language**, <https://doc.rust-lang.org/book/>. The book this
  one assumes you know: ownership, traits and generics, error handling, closures,
  iterators and modules.
- **The Embedded Rust Book**, <https://docs.rust-embedded.org/book/>. The Rust
  Embedded Working Group's introduction: `no_std`, peripherals as owned values,
  static guarantees, interrupts and concurrency. It uses an ARM microcontroller, but
  the ideas of Chapters 2 to 4 are all there.
- **The Embedonomicon**, <https://docs.rust-embedded.org/embedonomicon/>. How a `no_std`
  binary is put together from nothing: the linker script, the entry point, the
  vector table, the memory layout. Read it after Chapter 2 if you want to know what
  esp-hal's start-up code does for you.
- **embedded-hal**, <https://github.com/rust-embedded/embedded-hal>, with its
  documentation at <https://docs.rs/embedded-hal> and
  <https://docs.rs/embedded-hal-async>. The traits every driver in Chapter 9 is
  written against.
- **The Rustonomicon**, <https://doc.rust-lang.org/nomicon/>. For the `unsafe` code
  underneath statics, DMA buffers and interrupt handlers.
- **Asynchronous Programming in Rust**, <https://rust-lang.github.io/async-book/>. The
  general model of futures, `poll` and wakers that Chapter 5 applies to a
  microcontroller.
- **defmt**, <https://defmt.ferrous-systems.com/>. The book of the logging framework
  Chapter 7 compares with `log`. Its repository, <https://github.com/knurling-rs/defmt>,
  holds `defmt-print`, the decoder Chapter 7 installs.
- **proptest**, <https://proptest-rs.github.io/proptest/>. The book of the
  property-testing crate of Chapter 10: strategies, shrinking, and how failing cases are
  kept so they run again.
- **embedded-hal-mock**, <https://docs.rs/embedded-hal-mock>. The mock buses, pins and
  delays that Chapter 10's driver tests check transactions against.

## The esp-rs ecosystem

- **The Rust on ESP Book**, <https://docs.espressif.com/projects/rust/book/>.
  Espressif's guide to Rust on its chips: toolchains, espup, espflash, the crates of
  the esp-hal ecosystem and how they fit together.
- **esp-rs documentation**, <https://docs.espressif.com/projects/rust/>. The entry
  point to the API documentation of every esp-rs crate, among them:
  - esp-hal, <https://docs.espressif.com/projects/rust/esp-hal/latest/>
  - esp-rtos, <https://docs.espressif.com/projects/rust/esp-rtos/latest/>
  - esp-radio, <https://docs.espressif.com/projects/rust/esp-radio/latest/>
  - esp-alloc, <https://docs.espressif.com/projects/rust/esp-alloc/latest/>
  - esp-println, <https://docs.espressif.com/projects/rust/esp-println/latest/>
  - esp-backtrace, <https://docs.espressif.com/projects/rust/esp-backtrace/latest/>

  "latest" follows the newest release. The book uses esp-hal 1.3.0; if the pages
  have moved on, select that version, or read the source in your registry.
- **esp-hal's repository**, <https://github.com/esp-rs/esp-hal>, and its examples,
  <https://github.com/esp-rs/esp-hal/tree/main/examples>. The examples on `main` may
  use API newer than 1.3.0. The repository's README rates each driver as stable or
  unstable, the ratings Appendix D uses, and its issues and pull requests,
  <https://github.com/esp-rs/esp-hal/issues>, are the first place to search when
  esp-hal misbehaves: Chapter 26's start-up fault was already there, with its fix
  (#6497).
- **espflash**, <https://github.com/esp-rs/espflash>, and **esp-generate**,
  <https://github.com/esp-rs/esp-generate>, the project generator many esp-hal
  projects start from.

## Embassy

- **Embassy**, <https://embassy.dev>. The project's site, with its book: the executor,
  time, synchronization, and the design ideas behind them. Chapters 5 and 6 cover the
  same ground on the ESP32-S3 and ESP32-S31.
- **API documentation**, <https://docs.embassy.dev/embassy-time>,
  <https://docs.embassy.dev/embassy-sync> and <https://docs.embassy.dev/embassy-net>.
  These pages let you pick the crate version, which matters with Embassy's frequent
  releases.
- **The Embassy repository**, <https://github.com/embassy-rs/embassy>, whose examples
  for other chip families show the same APIs in other settings.
- **smoltcp**, <https://github.com/smoltcp-rs/smoltcp>. The TCP/IP stack under
  embassy-net (Chapter 18). Its documentation explains sockets, their buffers and the
  limits a small stack sets.
- **edge-net**, <https://github.com/ivmarkov/edge-net>. The home of `edge-dhcp` and
  `edge-nal`, which serve addresses on the Lab Monitor's setup access point, since
  embassy-net has a DHCP client only (Chapter 18).

## Displays and user interfaces

- **embedded-graphics**, <https://github.com/embedded-graphics/embedded-graphics>, with
  its documentation at <https://docs.rs/embedded-graphics>. Its README lists display
  drivers and companion crates (Appendix F).
- **mipidsi**, <https://github.com/almindor/mipidsi>. The panel driver of Chapter 11,
  with the list of controllers it supports and their options.
- **LVGL 9.5 documentation**, <https://docs.lvgl.io/9.5/>. The reference for LVGL's
  widgets, styles, layouts and drivers, for the release that oxivgl-sys 0.2.6 builds.
  Pages for other releases describe other APIs.
- **lv_font_conv**, <https://github.com/lvgl/lv_font_conv>. LVGL's own font converter,
  a Node.js program, for the cases beyond the simple one that the book's
  `tools/lv_font.py` covers (Chapter 17).
- **oxivgl**, <https://crates.io/crates/oxivgl>. The crate's page links its
  repository and documentation; Chapter 16 pins its version.
- **Slint**, <https://github.com/slint-ui/slint>. The Rust-native toolkit Appendix F
  compares with LVGL.

## Networking and protocols

The standards behind Chapters 18 and 19, and the repositories of the crates that
implement them. Read each where a chapter points into it, rather than cover to cover.

- **RFC 8446, TLS 1.3**, <https://www.rfc-editor.org/rfc/rfc8446>. The handshake that
  Chapter 19 walks through and Chapter 22 measures: key shares, the server's
  certificate, and the keys both sides derive.
- **RFC 6455, The WebSocket Protocol**, <https://www.rfc-editor.org/rfc/rfc6455>. The
  upgrade handshake and frame header that `ch19-protocols-logic` implements, with the
  examples its tests use as they are.
- **RFC 4330, SNTP version 4**, <https://www.rfc-editor.org/rfc/rfc4330>. The packet
  that Chapter 18's hand-written client sends, and the rule that carries its timestamps
  past 2036.
- **MQTT Version 5.0**, <https://docs.oasis-open.org/mqtt/mqtt/v5.0/mqtt-v5.0.html>.
  OASIS's standard: QoS, retained messages, the will, sessions, and the reason codes
  a broker answers with (Chapter 19).
- **Eclipse Mosquitto**, <https://mosquitto.org/>. An MQTT 5 broker to run on your
  computer, which the Lab Monitor's firmware works with as it does with the tests'
  broker (Chapter 19).
- **Wireshark**, <https://www.wireshark.org/>. Opens the captures that esp32sim's
  `--pcap` writes (Chapter 18).
- **The protocol crates**: embedded-tls, <https://github.com/drogue-iot/embedded-tls>;
  picoserve, <https://github.com/sammhicks/picoserve>; reqwless,
  <https://github.com/drogue-iot/reqwless>; and rust-mqtt,
  <https://github.com/obabec/rust-mqtt>. Their READMEs and examples show the options
  Chapter 19 leaves out. The book pins each exactly, so read the release it uses.
- **serde**, <https://serde.rs/>, with **postcard**,
  <https://github.com/jamesmunns/postcard>, and **serde-json-core**,
  <https://github.com/rust-embedded-community/serde-json-core>.
  serde's book explains the derives and their attributes; postcard's repository
  documents the wire format that Chapter 19 sends and Chapter 21 stores.

## Bluetooth LE

- **TrouBLE**, <https://embassy.dev/trouble>, and its repository,
  <https://github.com/embassy-rs/trouble>. The BLE host of Chapter 20, with examples for
  other chips that use the same API.
- **Bluetooth Core Specification**,
  <https://www.bluetooth.com/specifications/specs/core-specification/>. The standard
  itself: advertising, HCI, ATT and GATT. It is long; read the parts Chapter 20 names
  when a trace surprises you.
- **Assigned Numbers** and the **GATT Specification Supplement**,
  <https://www.bluetooth.com/specifications/assigned-numbers/> and
  <https://www.bluetooth.com/specifications/gss/>. The 16-bit UUIDs of services and
  characteristics (Environmental Sensing `0x181A`, Temperature `0x2A6E`) and the
  format of each value, such as Temperature's `sint16` in 0.01 °C (Chapter 20).
- **Web Bluetooth**, <https://webbluetoothcg.github.io/web-bluetooth/>. The draft
  specification of the browser API of Chapter 20's exercise, which needs a secure
  context such as `localhost`.
- **nRF Connect for Mobile**,
  <https://www.nordicsemi.com/Products/Development-tools/nRF-Connect-for-mobile>. A
  phone app that scans, connects, reads characteristics and subscribes to them: the
  quickest check of a BLE device on a board (Chapter 20).

## Storage

- **sequential-storage**, <https://github.com/tweedegolf/sequential-storage>. The
  crate behind the Lab Monitor's settings and event log (Chapter 21). Its README
  describes the layout on flash and what survives a power cut.
- **embedded-sdmmc**, <https://github.com/rust-embedded-community/embedded-sdmmc-rs>.
  The FAT library of Chapter 21's SD card.
- **SD Association, simplified specifications**,
  <https://www.sdcard.org/downloads/pls/>. The Physical Layer Simplified Specification
  describes the card's commands and its start at 400 kHz, which `sdio` follows over
  esp-hal's SDMMC driver (Chapter 21).

## The chips

Espressif's datasheets describe a chip's features, pins and electrical
characteristics. The technical reference manuals (TRMs) describe every peripheral
register by register, and they are what you read when a driver does not do what you
expect, or when you write one.

- **ESP32-S3 datasheet**,
  <https://www.espressif.com/sites/default/files/documentation/esp32-s3_datasheet_en.pdf>
- **ESP32-S3 Technical Reference Manual**,
  <https://www.espressif.com/sites/default/files/documentation/esp32-s3_technical_reference_manual_en.pdf>
- **ESP32-S31 datasheet**,
  <https://www.espressif.com/sites/default/files/documentation/esp32-s31_datasheet_en.pdf>
- **ESP32-S31 Technical Reference Manual**,
  <https://www.espressif.com/sites/default/files/documentation/esp32-s31_technical_reference_manual_en.pdf>

These links are the ones esp-hal 1.3.0's README gives. Datasheets of the devices the
book drives (the TMP102, the AHT20, the CO5300 and the others) come from their
manufacturers; Chapter 9 shows how to read one.

- **ESP-IDF Programming Guide**,
  <https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/>. Espressif's C
  framework, which the book does not use. Its documentation is still worth knowing: it
  explains the boot process, the partition table, OTA updates and many peripherals in
  more prose than the TRMs.
- **esp-mosaico-bsp**, <https://github.com/esp-mosaico/esp-mosaico-bsp>. The board
  support package for the ESP-Mosaico, the S31 board of the book, and the source of
  the pins and devices esp32sim models for it.

## On a board

What Chapter 26 points to. Espressif's ESP-IDF guides describe the chip's security
features in full; the esp-rs tools do not configure them, so these pages are the
authority before any eFuse is burned. The links are for the S3; the S31's pages are
previews while ESP-IDF supports it as one.

- **Security overview**,
  <https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/security/security.html>.
  Secure boot, flash encryption, eFuses and download mode, and how they fit together.
- **Secure Boot v2**,
  <https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/security/secure-boot-v2.html>.
  Signing keys, the order of steps, and what cannot be undone.
- **Flash encryption**,
  <https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/security/flash-encryption.html>.
  Development and release modes, and reflashing an encrypted board.
- **Anti-rollback**,
  <https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/api-reference/system/ota.html#anti-rollback>.
  The app descriptor's secure version against the eFuse counter.
- **esptool**, <https://docs.espressif.com/projects/esptool/en/latest/esp32s3/>, with
  `espsecure` (signing and encryption of images) and `espefuse` (reading and burning
  eFuses).
- **JTAG debugging**,
  <https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/api-guides/jtag-debugging/index.html>,
  and Espressif's OpenOCD, <https://github.com/espressif/openocd-esp32>. The S3's
  built-in USB-JTAG adapter with OpenOCD and GDB. **probe-rs**, <https://probe.rs>, is
  a debugger written in Rust that supports the S3 as well.
- **espflash's README**, <https://github.com/esp-rs/espflash>. Ports, configuration
  files (`espflash.toml`, `espflash_ports.toml`) and the WSL notes.
- **cargo-bloat**, <https://github.com/RazrFalcon/cargo-bloat>. What takes space in a
  binary, by function or by crate.
- **SOURCE_DATE_EPOCH**, <https://reproducible-builds.org/docs/source-date-epoch/>. The
  convention for timestamps in reproducible builds.

## esp32sim

- **The repository**, <https://github.com/mikroverk/esp32sim>. Its `docs/` folder is
  the emulator's manual: `quick-start.md` and `getting-started.md` to begin,
  `cli.md` for every flag, `boards.md` for every board, `peripherals.md` and
  `esp32s31.md` for what each chip models, `architecture.md` for how it is built,
  `socket-board.md` for boards in another process, `networking-howto.md` for the
  virtual access points and the NAT, and `adding.md` for adding a board or a device;
  `hardware-testing.md` describes how its S3 model is compared with silicon,
  instruction by instruction over JTAG (Chapter 26). The book pins release 0.5.0
  (Appendix E), and the release's tarball carries `quick-start.md`,
  `getting-started.md` and `cli.md`.
- **The browser page**, <https://mikroverk.github.io/esp32sim/>. The emulator in a tab,
  with demos and a form for your own firmware.
- **Issues**, <https://github.com/mikroverk/esp32sim/issues>. Where to report a
  difference between the emulator and silicon, with a firmware image and the command
  line (Chapters 7 and 26).
- **esp-rom-elfs**, <https://github.com/espressif/esp-rom-elfs>. Espressif's mask ROM
  images, which esp32sim boots.
- **GTKWave**, <https://github.com/gtkwave/gtkwave>, and **PulseView**,
  <https://sigrok.org/wiki/PulseView>. Waveform viewers for the VCD files that
  esp32sim's `--vcd` writes (Chapters 1 and 3).
- **Other emulators.** Espressif's fork of QEMU, <https://github.com/espressif/qemu>,
  and Wokwi, <https://wokwi.com/>, which Chapter 1 compares with esp32sim.

## From the same author

- ***Bevy Beyond Games*, Volume 2, Chapter 14, "ESP32 Nodes"**,
  <https://github.com/ldicocco/bevy-beyond-games>, a free book on Bevy with its code
  and PDF. The chapter runs esp-hal firmware with Embassy on an emulated ESP32-S3, as
  nodes that feed a digital twin on the desktop. It is where the author first ran
  esp-hal in esp32sim, and the Lab Monitor can be connected to that twin as an
  exercise. Nothing in this book depends on it.
