# Capstone: The Lab Monitor on Two Chips

> [!NOTE]
> **Sketch, 7 December 2026.** Part V, second chapter. Builds on every earlier chapter,
> and most directly on Chapters 6 (the pipeline), 9 (drivers), 10 (the harness), 17 (the
> dashboard), 18 to 23 (network, BLE, storage, cores, robustness) and 24 (`lab-board`).
> Chips and boards: S3 on `waveshare-lcd4b` plus the Lab Monitor's sensors; S31 on
> `mosaico` plus the same sensors; both through `lab-board` (Trial T14). The UI is one
> LVGL crate for both chips (Trial T4, Chapter 16). Crates: all of
> Section 6 of the plan. Plan: Sections 4 (idea 3), 5.3, 8.3, 10 and 12.

Twenty-four chapters built the Lab Monitor in pieces, each in a program of its own: a
sensor pipeline here, a dashboard there, a network task, a settings store, a watchdog.
This chapter puts them into one firmware, and then builds that firmware twice: for an
ESP32-S3 on a 4-inch square touch panel, and for an ESP32-S31 on a round AMOLED. The
two boards share almost nothing at the hardware level. Different CPU architectures,
different toolchains, a parallel RGB panel against a quad-SPI one, an I²S codec on one
and a vibration motor on the other, Bluetooth on one and not the other.

They share almost everything else, and that is the point of the chapter. Since
Chapter 6 every program has kept its logic in a `no_std` crate tested on the host and
its hardware in a thin layer at the edge. In the capstone that habit pays off: the
logic crate is the Lab Monitor, the same code on both chips, and each board gets a
board-support crate that maps the product onto its pins, panels and peripherals. The
differences are real, and the chapter collects them in one place at the end, as a
review of what a HAL can hide and what it cannot.

You will build, test and run the whole thing without a board. Host tests check the
logic; an emulated golden run on each chip, on the board model of Chapter 24, checks
the firmware in CI; and the browser page runs the image with nothing installed.

**In this chapter you will learn:**
- how to structure a firmware product as logic, UI, drivers and board-support crates
- how to select a board at build time with one Cargo feature, without scattered `cfg`s
- how the Lab Monitor's tasks are mapped onto executors, priorities and cores
- how to lay out flash and memory for a product with a UI, a network and updates
- how to test the whole firmware on the host, in the emulator and in CI, on both chips
- what the two chips needed differently, and why

## The crates

Plan:
- `lab-core` (`no_std`, host-tested): readings and units, filters and thresholds, the
  alarm state machine, the connection state machine, settings and their validation,
  the supervisor's logic, history ring buffers (`heapless`), the wire formats (MQTT
  topics, JSON, `postcard` records). No esp-hal, no Embassy executor.
- `lab-drivers`: the drivers of Chapter 9 and the crates the book uses, generic over
  `embedded-hal-async`, so they compile for both targets and for the host's tests.
- `lab-ui`: the LVGL dashboard of Chapter 17 (tabs, charts, gauges, alarm list,
  settings page) and the round instrument face. One crate for both chips and the
  desktop, as T4 found possible and Chapter 16's `ch16-lab-ui` began it.
- `bsp-lcd4b` (S3) and `bsp-mosaico` (S31): pins, buses, the panel and touch drivers,
  the audio or haptic output, the radio's features, and the task map. Selected by the
  `s3` or `s31` feature of the firmware crate; everything chip-specific lives here.
- `lab-board` (host, Chapter 24) and the shared pin and address data.

## One feature, two boards

Plan:
- The firmware crate depends on both board-support crates as optional dependencies;
  `s3` enables `bsp-lcd4b`, `s31` enables `bsp-mosaico`, and `compile_error!` refuses
  none or both (as T1's crates do).
- A small trait or a set of functions each board-support crate provides (bring up the
  display, the touch, the sensors' bus, the outputs; spawn the board's tasks), so `main`
  reads the same on both chips. A trait where a type is needed, plain functions
  otherwise; no `Box<dyn Trait>` in the hot path.
- What may differ without a `cfg` in `lab-core`: capabilities as data (has BLE, has
  audio, panel shape), which the UI reads to hide what a board lacks.

## Tasks, executors and memory

Plan:
- The task map from Chapter 22 as a table: display and touch on the second core, with
  LVGL's flush on an interrupt executor there (`FROM_CPU_INTR2`, since the second core
  takes `FROM_CPU_INTR1`); sensors on an interrupt executor on core 0; network, TLS and
  storage on core 0's thread-mode executor; the supervisor feeding the RTC watchdog
  (Chapter 23's `ch23-robust`: heartbeats from the sensors, display and network tasks,
  a breadcrumb after each `.await`, a 2 s timeout). The display task on core 1 reports
  its heartbeat through the same atomics.
- Messages from Chapter 6: readings through `Watch`es, commands through `Channel`s,
  alarms through a `PubSubChannel` (the UI, MQTT, BLE and the log all subscribe).
- Memory per plan Section 7: framebuffers and LVGL's draw buffers in PSRAM (the
  `waveshare-lcd4b` run needs `--flash-mb 16 --psram-mb 8`; the Mosaico has 16 MiB in
  its package), esp-radio's and LVGL's heaps in internal RAM, everything else static.
  A heap and stack report printed at start-up and kept in the golden files.
- The flash layout: bootloader, partition table, `otadata`, two app slots, the settings
  and log partitions, sized for 16 MiB on both boards. Chapter 23's slots are 1.875 MiB
  in a 4 MiB flash; the capstone with LVGL needs larger ones.

## What the firmware does

Plan:
- Senses: AHT20 or SHT21, BMP280, TCS34725, INA226, AMG8833 on both boards through
  `lab-board`; tilt from the S3 board's IMU where present, heading from the Mosaico's
  BMM150.
- Shows: the dashboard (S3) or the round instrument face (S31), with the alarm list and
  the settings page.
- Acts: an alarm tone through the S3 board's ES8311 codec on I²S (check the codec's
  bring-up in Rust), a haptic pulse on the Mosaico's motor.
- Connects: Wi-Fi, SNTP, MQTT telemetry, the configuration page with its live view, and
  on the S3 the BLE Environmental Sensing service.
- Keeps itself safe: settings and calibration in flash, the event log, the supervised
  watchdog, the crash record and boot history in RTC fast memory (logged to the event log
  at each boot, the last crash on the dashboard's status line), safe mode after three
  crashes in a row (sensors off, outputs in safe states, network and updater on), and
  updates over the air from Chapter 23: checked while they download, confirmed once
  online and the sensors have answered, rolled back by the application (espflash's
  bootloader has no rollback, T8; decision 9 of the plan keeps it so), with a page on the
  configuration site showing both slots. The capstone closes the window that Chapter 23
  left open between `activate_next_partition`'s two `otadata` writes: before it
  activates, the updater writes a marker of its own to a sector that says an update was
  just selected, and the boot decision treats a selected image with that marker as
  `New` (Chapter 23's Exercise 4). The window before a new image claims itself stays
  open.

## Testing the product

Plan:
- Host: `cargo test` on `lab-core` and `lab-drivers` (with `embedded-hal-mock`).
- Emulator, through the harness and `LabBoard`, on each chip: boot, a scripted day in a
  few emulated minutes (a lab warming up, a supply drawing too much, the network lost and
  back, a settings change from the page), the alarm lines, panel frames read through
  the library (as `--tft-png` writes them), an update with a rollback served by the
  test (as `firmware-tests/tests/ch23_robust.rs` does), and power cut at many moments
  around `activate_next_partition`, each next boot starting either the old version or
  the new one on trial (the marker's test, as Chapter 21 cut around a save). Golden
  files per chip. On the
  S31, the watchdog and crash-record tests stay out: in esp32sim its RTC watchdog does
  not count and a reset clears LP memory (T8).
- CI: builds both chips with their toolchains (`fw.py`), runs the host tests and the
  emulated runs, and keeps the images as artifacts.
- What the tests cannot catch, carried from each chapter's "Emulator" notes into one
  list for the reader to check on a board (Chapter 26).

## Running it in the browser

Plan:
- esp32sim's page loads your own bootloader, partition table and app for the S3 and for
  `mosaico`. The Lab Monitor boots there on the plain board: the extra sensors of
  `lab-board` are not part of the page's build, so the firmware must show "sensor
  missing" rather than fail (a design rule that the chapter turns into a test).
- A link per chip from the book (open decision 8).

## Two chips, two dialects: a review

Plan: a table of what each chip needed, with the chapter that explains it.

| Concern | ESP32-S3 | ESP32-S31 | Chapter |
| --- | --- | --- | --- |
| Toolchain | `esp-1.98`, `build-std` | stable Rust | 1, Appendix A |
| Panel | ST7701S over LCD_CAM RGB | CO5300 over QSPI, TE | 14 |
| LEDs | RMT | SPI bit stream | 12 |
| Sound or touch feedback | I²S tone | haptic motor; no I²S in esp-hal 1.2.3 | 12, 13 |
| Bluetooth LE | board only (T6); tested on the host | no | 20 |
| Watchdog and crash record | RTC watchdog and RTC fast memory, emulated (T8) | same code; built, not emulated (T8) | 23 |
| Sleep | esp-hal driver; board only (the emulated S3 never wakes, T8) | none in esp-hal 1.2.3 | 23 |
| LVGL binding | oxivgl, RGB565 swapped into the framebuffer | oxivgl, strips straight to the CO5300 | 16, 17 |

## The code

- `code/firmware/lab-core/`, `lab-drivers/`, `lab-ui/`,
  `bsp-lcd4b/`, `bsp-mosaico/`, and the firmware crate (name to decide).
- `code/host/lab-board/` and `code/host/tests/` with the capstone's golden runs.

## On a board

- The Waveshare ESP32-S3-Touch-LCD-4B and the ESP-Mosaico are real boards; the sensors
  are breakout boards wired to each board's I²C bus, at the addresses `lab-board` uses
  (check which connector each board brings out).
- Check the capstone against Chapter 26's checklist before trusting it on a wall.

> [!IMPORTANT]
> **Open questions.** T6 failed: BLE runs on a board only, so the emulated runs leave
> the BLE task out (Chapter 20). T8 is done (Chapter 23: updates on both chips, the
> watchdog emulated on the S3 only; decision 9 keeps the rollback in the application,
> with espflash's bootloader). Depends on T14
> (`lab-board` on both chips). Check: the ES8311's bring-up for the alarm tone on
> `waveshare-lcd4b` (Chapter 13 used `atech14`'s amplifier, which needs no codec);
> whether the S3 board keeps a tilt sensor for the leveling page (`waveshare-lcd4b` has
> no IMU, so it would come from `lab-board`); whether the browser page can run
> `lab-board` (it cannot today, unless the board goes upstream or the book builds its
> own WebAssembly module); the status ring on `waveshare-lcd4b` (the board has no
> WS2812, so `lab-board` adds one or the ring becomes an on-screen indicator). Risk: the
> capstone carries every earlier risk; it is written last.
