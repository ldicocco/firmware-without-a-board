# Chapter 26 · From Emulator to Silicon

> [!NOTE]
> **Sketch, 7 December 2026; updated 8 December 2026 after Chapter 25.** Part V, last
> chapter. Builds on Chapter 1 (images and toolchains), Chapter 7 (debugging and
> reporting an emulator bug), every chapter's "On a board" notes, and Chapter 25 (the
> firmware to take to hardware, `lab-monitor`, and its list of what to measure). Chips: S3 and S31,
> on a board; nothing here runs in the emulator except the comparisons. Boards: any S3
> development board, the Waveshare ESP32-S3-Touch-LCD-4B, the ESP-Mosaico (S31). Tools:
> `espflash` 4.7.0 (the S31 from 4.5.0), `cargo bloat` (check that it handles the
> book's targets). Trials: none; it needs a board, which the T1 run did not have. Plan:
> Sections 2 (decisions 2 and 12), 5.1, 13 and Appendix B (T1).

Everything in this book so far has run on a chip that does not exist: an ESP32-S3 or
ESP32-S31 made of Rust, booting the real mask ROM and bootloader on your computer. That
was a choice, not a compromise. It let you learn without a board, run every program the
same way every time, see inside the chip, and test firmware in CI. But firmware is
written for silicon, and sooner or later the Lab Monitor has to hang on a wall.

This chapter is about that step. Most of your firmware will simply work: the emulator
runs the same image, from the same ROM, through the same bootloader, and the drivers
talk to the same registers. What changes is everything the emulator told you it does
not model. Time becomes physical, so a loop that was fast enough may not be. Analog
inputs are noisy, radios lose packets, power supplies sag, and a strapping pin held
low by a sensor can stop the chip from booting at all. Each chapter's "On a board" note
has been collecting these, and here they become a checklist.

The chapter ends where the book's method is tested hardest: when the emulator and the
board disagree. One of the book's own findings is waiting for exactly that test. In
Trial T1, images built with Espressif's Rust toolchains 1.99 and 1.100 faulted at
start-up in esp32sim, and nobody has yet run them on silicon. You will learn how to
decide which side is wrong, and how to report it so that the right people can fix it.

**In this chapter you will learn:**
- how to flash and monitor a real board with espflash, on both chips
- what changes on hardware: timing, analog, RF, power and boot strapping
- how to check a chapter's program on a board, with a checklist per chapter
- how to measure and reduce binary size and build time, and how to version firmware
- where secure boot and flash encryption fit, and why they need care
- how to decide whether the emulator or the board is right when they disagree, and how
  to report it

## Flashing a real board

Plan:
- `espflash flash --monitor` with the ELF, `--chip esp32s3` or `esp32s31`, `--port`,
  and the book's partition table (`--partition-table`); `espflash monitor` and
  `espflash board-info`. The same espflash 4.7.0 that writes the emulator's images
  (`save-image`), so the bytes on the board are the bytes the emulator booted.
- Ports: the S3's built-in USB-Serial-JTAG versus a USB-to-UART bridge on UART0, and
  what esp-println's automatic console does with each (T1: on the S3 it prints on both).
- Download mode: holding BOOT while resetting, and why a board's auto-reset circuit
  usually does it for you.
- A `flash` command for `tools/fw.py` that uses the same build as `run` (to add). It
  must pass the flash size, as `fw.py` already does for images whose partition table
  reaches past espflash's 4 MiB default (Chapter 25's ends at 6.1 MiB, so `8mb`; both
  of its boards have 16 MiB).

> [!NOTE]
> **S31:** espflash supports the S31 from 4.5.0, and esp-hal calls its support "in
> early stages". esp32sim's S31 model is a draft whose models are not qualified against
> silicon, and its Mosaico demo has not been run on a physical board. Expect more
> differences on the S31 than on the S3, whose model esp32sim checks in lock-step
> against a real chip over JTAG.

## What changes on hardware

Plan, one subsection each:
- **Timing.** The emulator's time is functional: instruction counts, not cache misses,
  flash wait states, PSRAM bursts or bus contention between cores. Re-measure every
  figure the book labeled as emulated (frame times, handshake durations, late frames).
- **Analog.** ADC noise, attenuation and calibration (Chapter 13), the codec's real
  output, and the AMOLED's real brightness.
- **RF.** Range, interference, coexistence of Wi-Fi and BLE on one radio, and real
  encryption on the air (Chapters 18 to 20).
- **Power.** Current draw, brown-outs, and what sleep saves (Chapter 23).
- **Boot strapping.** Strapping pins sampled at reset decide the boot mode and flash
  voltage (check the S3's and the S31's lists in their data sheets); a sensor or a
  button on one of them can stop the board from booting. In the emulator they come
  from `--strap`.
- **Watchdogs and randomness.** Timer-group watchdogs fire on silicon; the random
  generator is truly random while the radio runs.

## A checklist per chapter

Plan: a table built from every chapter's "On a board" note.

| Chapter | Check on a board | Emulator's gap |
| --- | --- | --- |
| 9 | each sensor's address and its real readings | analog behavior of the sensor |
| 11, 14 | panel timing, tearing, frame rate | bus timing, the panel's physics |
| 18, 19 | joins, reconnects, handshake time | RF, real latency |
| 22 | late frames under real contention | parallel execution |
| 23 | current, brown-outs, watchdog resets | power, timer-group watchdogs |
| 25 | the stack guard firing on an overflow; WPA2's join time; the ES8311's sound; the ring on GPIO 15 through a level shifter; the MPU-6500's address (AD0 high); the BLE build's heap with both radios; the configuration page from a real browser (its request head within picoserve's 1 KiB) and the S3's main stack with the page open, against the emulated 5.1 KiB of margin | data watchpoints, the codec's registers, the BLE controller, a real browser |

The full table covers every chapter; this is its shape.

## Size, build time and versions

Plan:
- Binary size from T1: `ch01_hello` is 87 KiB on the S3 and 45 KiB on the S31,
  `t1_embassy` 96 KiB and 63 KiB (plan Appendix B). The capstone's application image
  is 1,453,456 bytes on the S3 and 1,526,128 on the S31 (version 1.1.0, with the
  configuration page) (Chapter 25's update logs), in 3 MiB slots.
- RAM as well as flash: Chapter 25's S3 build has 24.6 KiB of main stack left beside
  LVGL's pool and buffers, esp-radio's statics and the configuration page's two server
  tasks (34.5 KiB before the page), of which the emulated runs left 5.1 KiB untouched,
  and its BLE build had to halve the draw buffers to link. Measure the stack's high-water mark on the board (Chapter 25's
  Exercise 4), where esp-hal's stack guard also works.
- `opt-level = "s"`, fat LTO and one codegen unit (the workspace's profiles), what each
  saves, and `cargo bloat` to find what is large (check with `build-std` on the S3).
- Build time: T1 built the S31's `ch01_hello` in 17 s from clean on stable Rust; the S3
  also builds `core` and `alloc`. Separate target directories per toolchain (`fw.py`).
- Versioning: the app descriptor's version from the crate's version, a git hash from
  `build.rs`, and the version the OTA check of Chapter 23 compares.

## Secure boot and flash encryption

Plan:
- What each protects: secure boot lets only signed images run; flash encryption keeps
  the flash's contents unreadable off the chip. Both are configured in eFuses.
- Pointers only: Espressif's documentation for each chip, and the state of support in
  the esp-rs tools in 2026 (check espflash's and esp-bootloader-esp-idf's support).

> [!IMPORTANT]
> eFuses can be written once. Enabling secure boot or flash encryption with the wrong
> key or settings can leave a board that no longer accepts new firmware. Practice on a
> spare board, keep the keys safe, and read Espressif's guide for your chip first.

## When the emulator and the board disagree

The emulator is a model, and models are wrong in places; silicon is the reference, but
silicon runs your firmware too, and your firmware may be the thing that is wrong. When
the two disagree, neither wins by default. You narrow the difference down until one
side can be shown to contradict a document: the chip's technical reference manual, the
behavior of ESP-IDF on silicon, or the emulator's own stated coverage.

Plan:
- A procedure: reproduce with the smallest image; run the same bytes on both; find the
  first point where they diverge (`--trace-fn`, `--log-periph` in the emulator; a probe
  or GPIO markers on the board); check the register or instruction against the TRM;
  decide; report.
- The case from T1: `ch01_hello` built with `esp-1.99` or `esp-1.100` stops in esp32sim
  850,300 instructions after the bootloader's jump, in a nested exception
  (`exccause=29`) inside esp-hal's `__default_naked_exception`, after 85 exceptions,
  while the `esp-1.98` build runs. If the same image fails on a board, the toolchain or
  esp-hal is at fault and the report goes to esp-rs, with esp32sim's trace as evidence.
  If it runs on a board, the emulator mis-executes something the newer toolchain emits,
  and the report goes to esp32sim. The chapter runs that check and reports the result.
- Writing the report: versions, the exact image, the command, the first divergence,
  and what you checked (Chapter 7's #280 as the model).
- What the book does meanwhile: it keeps `esp-1.98` (decision 12) until the cause is
  known, and says so in Appendix A.

## The example

No new program. The chapter flashes `ch01_hello`, a chapter program per part, and the
capstone onto real boards, and runs T1's three S3 images on silicon.

## The Lab Monitor

The capstone on real hardware: the S3 board and, where available, the ESP-Mosaico, with
the sensors on the bus, checked against the checklist. From Chapter 25, to measure on
silicon what the emulator measured:
- The first join: WPA2's PBKDF2 held the emulated S3's only core for 515 ms (21,722
  SHA blocks); the supervisor starts after it. Time it on the board, with and without
  a stored derived key (Chapter 25's Exercise 2), and time a rejoin after the router
  comes back, which did not trip the supervisor in the emulator.
- The lost router: esp-radio reported `BeaconTimeout` 17.5 s after the access point
  went off the air in the emulator; check the time on a board.
- The chime: the ES8311 model answers its identity only, so the first real check of
  the codec's registers is a speaker. The S31 has no sound until esp-hal has an I²S
  driver for it.
- The second core: on the S3 the obstacle was RAM, not the emulator; on the S31, the
  emulated hang of LVGL on core 1 beside esp-radio (plan Section 14) is worth trying on
  an ESP-Mosaico, which would say whether the emulator or esp-rtos is at fault.
- The marker: cut the power by hand during an update (a relay on the supply, timed from
  the "read back" line) and check that every boot starts the old version or the new one
  on trial, as `ch25_updates.rs` does in the emulator.

## On a board

This whole chapter is the "On a board" note of the book. A reader without a board can
read it as the list of what the emulator has been standing in for.

> [!IMPORTANT]
> **Open questions.** Needs an S3 board (and an ESP-Mosaico for the S31 parts), which
> the plan's trials have not had. Run T1's `esp-1.99` and `esp-1.100` images on silicon
> and report the result to esp-rs or esp32sim. Check: espflash 4.7.0's flags for the
> partition table and the target partition; `cargo bloat` on the Xtensa target with
> `build-std`; the strapping pins of both chips; secure boot and flash encryption
> support in the esp-rs tools. Decide whether `fw.py` gains a `flash` command.
