# Appendix H · Further Reading

The references most useful alongside this book and after it, grouped by topic. The
crates move quickly, and much of what you find online describes older releases. For
anything version-specific, the documentation of the version you use is the authority,
and the crate's source in `~/.cargo/registry/src/` is the last word. Appendix C helps
with code written for older releases.

## Embedded Rust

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
  Chapter 7 compares with `log`.

## The esp-rs ecosystem

- **The Rust on ESP Book**, <https://docs.espressif.com/projects/rust/book/>. Espressif's
  guide to Rust on its chips: toolchains, espup, espflash, the crates of the esp-hal
  ecosystem and how they fit together.
- **esp-rs documentation**, <https://docs.espressif.com/projects/rust/>. The entry
  point to the API documentation of every esp-rs crate, among them:
  - esp-hal, <https://docs.espressif.com/projects/rust/esp-hal/latest/>
  - esp-rtos, <https://docs.espressif.com/projects/rust/esp-rtos/latest/>
  - esp-radio, <https://docs.espressif.com/projects/rust/esp-radio/latest/>
  - esp-alloc, <https://docs.espressif.com/projects/rust/esp-alloc/latest/>
  - esp-println, <https://docs.espressif.com/projects/rust/esp-println/latest/>
  - esp-backtrace, <https://docs.espressif.com/projects/rust/esp-backtrace/latest/>
  - esp-storage, <https://docs.espressif.com/projects/rust/esp-storage/latest/>

  "latest" follows the newest release. The book uses esp-hal 1.2.3; if the pages
  have moved on, select that version, or read the source in your registry.
- **esp-hal's repository**, <https://github.com/esp-rs/esp-hal>, and its examples,
  <https://github.com/esp-rs/esp-hal/tree/main/examples>. The examples on `main` may
  use API newer than 1.2.3. The repository's README holds the peripheral support
  tables per chip that Appendix D summarizes.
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
- **TrouBLE**, <https://embassy.dev/trouble>, the Bluetooth LE host of Chapter 20.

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

These links are the ones esp-hal 1.2.3's README gives. Datasheets of the devices the
book drives (the TMP102, the AHT20, the CO5300 and the others) come from their
manufacturers; Chapter 9 shows how to read one.

- **ESP-IDF Programming Guide.** Espressif's C framework, which the book does not use.
  Its documentation is still worth knowing: it explains the boot process, the
  partition table, OTA updates and many peripherals in more prose than the TRMs.
- **esp-mosaico-bsp**, <https://github.com/esp-mosaico/esp-mosaico-bsp>. The board
  support package for the ESP-Mosaico, the S31 board of the book, and the source of
  the pins and devices esp32sim models for it.

## esp32sim

- **The repository**, <https://github.com/mikroverk/esp32sim>. Its `docs/` folder is
  the emulator's manual: `quick-start.md` and `getting-started.md` to begin,
  `cli.md` for every flag, `boards.md` for every board, `peripherals.md` and
  `esp32s31.md` for what each chip models, `architecture.md` for how it is built,
  `socket-board.md` for boards in another process, and `adding.md` for adding a
  board or a device. The book pins `main` at `50efed94` (Appendix E).
- **The browser page**, <https://mikroverk.github.io/esp32sim/>. The emulator in a tab,
  with demos and a form for your own firmware.
- **Issues**, <https://github.com/mikroverk/esp32sim/issues>. Where to report a
  difference between the emulator and silicon, with a firmware image and the command
  line (Chapter 7).
- **esp-rom-elfs**, <https://github.com/espressif/esp-rom-elfs>. Espressif's mask ROM
  images, which esp32sim boots.

## Displays and user interfaces

- **embedded-graphics**, <https://github.com/embedded-graphics/embedded-graphics>, with
  its documentation at <https://docs.rs/embedded-graphics>. Its README lists display
  drivers and companion crates (Appendix F).
- **LVGL documentation.** The reference for LVGL's widgets, styles, layouts and
  drivers, on LVGL's own site. Pick the documentation for LVGL 9, the version oxivgl
  binds.
- **oxivgl**, <https://crates.io/crates/oxivgl>. The crate's page links its
  repository and documentation; Chapter 16 pins its version.
- **Slint**, <https://github.com/slint-ui/slint>. The Rust-native toolkit Appendix F
  compares with LVGL.

## From the same author

- ***Bevy Beyond Games*, Volume 2, Chapter 14, "ESP32 Nodes".** esp-hal firmware with
  Embassy on an emulated ESP32-S3, as nodes that feed a digital twin on the desktop.
  It is where the author first ran esp-hal in esp32sim, and the Lab Monitor can be
  connected to that twin as an exercise. Nothing in this book depends on it.
