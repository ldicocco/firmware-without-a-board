# Chapter 1 · Firmware Without a Board

> [!NOTE]
> **Sketch, 7 December 2026.** Part I, Chapter 1; builds on the Preface. Chips: S3 yes,
> S31 yes (T1 passed; the program runs on both). Board: none. Crates: `esp-hal` 1.2.3,
> `esp-bootloader-esp-idf` 0.6.0, `esp-println` 0.18.0, `esp-backtrace` 0.20.0; espflash
> 4.7.0; esp32sim `50efed94`. Trials: T1 (done); `sim-harness` and CI for the golden
> output. Plan: Sections 2 (decisions 2, 4, 10, 12), 5, 6, 11, 12, Appendix B.

A program on your laptop starts in the middle of a story. An operating system has already
initialized the hardware, loaded your binary, given it a stack and a heap, and connected
standard output to a terminal. When `main` returns, the OS cleans up. Firmware starts at
the beginning of that story. When a microcontroller comes out of reset, there is no
loader, no file system and no terminal, only a few hundred kilobytes of RAM, a flash chip
holding your image, and a CPU that starts fetching instructions at a fixed address. Every
service you take for granted is either provided by your own program or by a small chain
of code that runs before it.

This book teaches you to write that kind of program in Rust, for Espressif's ESP32-S3
and its newer ESP32-S31, and you need neither on your desk. Every program runs in
esp32sim, an open-source emulator written in Rust that boots the chip's own mask ROM,
the real bootloader and your unmodified firmware, and models the board around the chip.
If you have a board, each chapter tells you what to try on it.

This chapter sets up the map and the tools. You will see what the esp-rs ecosystem is
made of and why the book uses its bare-metal half, what it means that one chip has an
Xtensa core and the other a RISC-V core, and what esp32sim emulates. Then you will build
the book's first firmware for both chips, turn each into a flash image, and boot it from
the mask ROM.

**In this chapter you will learn:**
- what firmware is when no operating system runs under it
- how esp-hal, esp-rtos, esp-radio and the other esp-rs crates fit together, and why the
  book does not use ESP-IDF's `std` support
- what Xtensa and RISC-V mean for a Rust programmer: targets, toolchains and `espup`
- what esp32sim emulates, from the mask ROM to the board, and how it states its coverage
- how to build `ch01_hello` for both chips, write a flash image, and boot it in esp32sim
- how to run the same firmware in a browser tab

## What firmware is

Plan:
- A program with no OS owns the CPU from reset, never returns (`fn main() -> !`), and
  talks to hardware through memory-mapped registers. Against a desktop process: no loader
  (Chapter 2), no heap unless you add one (Chapter 8), no threads (Chapters 4 and 5),
  no `println!` unless something writes bytes to a serial port.
- A HAL wraps those registers in types, so a pin or a timer is a value you own (Chapter 3).

## The esp-rs ecosystem

Espressif's chips can be programmed from Rust in two ways. One builds on ESP-IDF, the C
framework Espressif ships for all its chips, with FreeRTOS underneath: the crates
`esp-idf-hal` and `esp-idf-svc` give you Rust's `std` on top of it, with threads, a heap
and sockets. The other leaves ESP-IDF out. The crates talk to the hardware directly, the
program is `no_std`, and Rust code runs from the first instruction after the bootloader.
This book takes the second way.

| Crate | Version | Role in the book |
| --- | --- | --- |
| `esp-hal` | 1.2.3 | drivers for every peripheral; `esp_hal::init`; the entry macro |
| `esp-rtos` | 0.4.0 | the scheduler and Embassy's time driver (Chapter 5) |
| `esp-radio` | =1.0.0-beta.1 | Wi-Fi and BLE (Chapters 18–20) |
| `esp-bootloader-esp-idf` | 0.6.0 | the app descriptor ESP-IDF's bootloader requires |
| `esp-println`, `esp-backtrace` | 0.18.0, 0.20.0 | the console, the panic handler and backtraces |

Versions as in the plan's Section 6. The written chapter includes the workspace's
`[workspace.dependencies]` (anchor `versions`), which T1 pinned for all but esp-radio.

Plan:
- Why not `std` on ESP-IDF here: the book wants the reader to see what an OS would hide
  (boot, memory, interrupts, scheduling); Embassy's async model fits bare metal; one
  Cargo build, no CMake and no C framework to install. Fair to the alternative: it is a
  good choice for teams that already use ESP-IDF, and Appendix C places it.
- Names the reader meets online: `esp-hal-embassy` became esp-rtos, `esp-wifi` became
  esp-radio (Appendix C).

> [!NOTE]
> **Changed in esp-hal 1.x:** esp-hal reached 1.0 with a smaller stable API. Drivers
> that are still settling sit behind the `unstable` feature, which the book enables
> (plan, Section 6). Tutorials written for esp-hal 0.x use names that no longer exist.

## Two chips, two instruction sets

The ESP32-S3 has two Xtensa LX7 cores, an architecture Espressif licenses from Cadence;
the ESP32-S31 has two RISC-V cores. For most of your code the difference is invisible,
since esp-hal gives both the same driver types. It shows in the toolchain, in start-up
code (Chapter 2), interrupts and atomics (Chapter 4), and in how mature support is.

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| CPU | 2 × Xtensa LX7, 240 MHz | 2 × RISC-V RV32IMAFC, 320 MHz |
| Rust target | `xtensa-esp32s3-none-elf` | `riscv32imafc-unknown-none-elf` |
| Toolchain | Espressif's fork, `esp-1.98`, with `-Zbuild-std=core,alloc` | stable Rust (1.100.0 in T1) |
| esp-hal support | full driver set | "in early stages of development" |
| esp32sim status | mature | draft |

### Toolchains: `espup`, `esp-1.98` and stable

Rust's official toolchains have no Xtensa target, so the S3 needs Espressif's fork of
the compiler, which `espup` installs as a toolchain named `esp`. The book names a
version, `esp-1.98` (1.98.1.0), because `esp` is whatever `espup` installed last. The
S31 needs only stable Rust with the RISC-V target added through `rustup`.

The version matters more than it should. In Trial T1, `esp-1.98`, `esp-1.99` and
`esp-1.100` all built and linked `ch01_hello` against esp-hal 1.2.3, but only the
`esp-1.98` image ran. The images from 1.99 and 1.100 stopped about 850,000 instructions
after the bootloader jumped to them, in a nested exception inside esp-hal's default
exception handler, with a stack pointer that was already garbage. Whether silicon fails
the same way is not known yet. Until it is, the book builds the S3 with `esp-1.98`.

Plan: one workspace, one `Cargo.lock`, two toolchains; no `rust-toolchain.toml` (it
would pin one toolchain for both chips); the chip as the feature `s3` or `s31`; `fw.py`
picks toolchain, target and feature, and passes `build-std` on the command line.

## esp32sim: a chip and a board in software

Plan:
- What it runs: the mask ROM from the reset vector, ESP-IDF's second-stage bootloader
  from flash, then your app (`--boot rom`); no patched firmware. What it models: the
  SoC's peripherals and a board (`--board`): `atech14`, `custom`, `waveshare-lcd4b`,
  `waveshare-amoled18-v2` on the S3, `mosaico` on the S31 (plan, Section 9).
- How it differs from Espressif's QEMU fork and from Wokwi (check both: chips, board
  models, licensing, speed): the full boot chain, boards in Rust, a library for tests.
- Emulated time is not wall time: `ch01_hello` ran 1.5 s of emulated time in about
  1.7 s (S3) and 3 s (S31) of wall time (T1).
- Honesty about coverage: per-chip status, per-peripheral tables, and an end-of-run
  report of registers it does not model (three refused accesses on the S31, harmless).

> [!NOTE]
> **Emulator:** esp32sim checks what your firmware does: its structure, its drivers'
> register sequences, its logic and its protocols. It does not check timing to the
> cycle, analog behavior, radio physics or power. Every chapter says which of these it
> touches.

## Installing everything

Plan: a short list, details in Appendix A: `espup install --toolchain-version 1.98.1.0`,
`rustup target add riscv32imafc-unknown-none-elf`, espflash 4.7.0 (4.5.0 or newer for
the S31), esp32sim at the pinned revision, the mask ROMs (`tools/fetch-rom-elfs.sh`).

## A first run

Plan:
- A prebuilt demo first: esp32sim's quick start boots the Atech Pocket Synth and writes
  `--tft-png` and `--wav`.
- `ch01_hello` line by line: `#![no_std]`, `#![no_main]`, the `compile_error!` guards,
  `esp_app_desc!()`, `#[esp_hal::main]`, `esp_hal::init` with `CpuClock::max()`,
  `esp_hal::chip!()`, `Delay`, `Instant` (just enough; Chapters 2 and 3 return to them).
- What `tools/fw.py` runs: `cargo build`, `espflash save-image --merge` (a 4 MiB image:
  bootloader, partition table, app), then esp32sim with `--chip`, `--boot rom`, `--rom`,
  `--flash-mb 4`, `--flash-image`, `--elf`, `--console usb` and `--board none`, plus
  the reader's `--exit-on "ch01_hello: done"` and `--max-seconds 5`.

The run's console, after the ROM's and the bootloader's lines (emulated, esp32sim
`50efed94`, S3 built with `esp-1.98`, S31 with stable; the T1 images):

```text
Hello from the esp32s3!
step 1 at 500 ms
step 2 at 1000 ms
[emu] --exit-on "ch01_hello: done" matched on usb at t=1.506s
step 3 at 1500 ms
ch01_hello: done
```

The S31 prints the same with `esp32s31`, matched at `t=1.504s`. Lines from the emulator
start with `[emu]`; its final report gives instructions run, emulated time, and where
the core stopped: inside `Delay::delay_millis`, a point Chapter 3 takes up.

Plan: the same firmware in the browser. esp32sim's page (`?wasm`) takes the bootloader,
partition table and app as separate files (open question 3).

## The example

`ch01_hello` (S3, S31; `code/firmware/ch01-hello`, exists): the chip's name, three steps
half a second apart, "done", then idle. The path from source to an emulated boot.

## The Lab Monitor

None yet. The Preface introduces it; Chapter 6 builds its first piece.

## On a board

Plan: flash with `espflash flash --monitor`. The S3's console is on USB-Serial-JTAG or
a UART bridge, by board; esp-println's `auto` mode prints on both (as in the emulator,
T1). Check whether an `esp-1.99` image faults on silicon too, and report it (decision 12).

> [!IMPORTANT]
> **Open questions.** Before writing: (1) `sim-harness` and CI must exist, so the output
> above comes from a golden file and not from a manual run. (2) The `[emu]` match line
> lands between console lines, probably because the emulator's messages and the console
> go to different streams (check); decide what the book's listings and golden files capture. (3) The
> browser page takes separate bootloader, partition-table and app files, not a merged
> image: find the espflash options that write them, or split the merged image at
> 0x0, 0x8000 and 0x10000, and try it in the page with both chips. (4) Check the facts
> about Espressif's QEMU fork and Wokwi. (5) Decide open decision 6 (start from
> `esp-generate`'s output or from the hand-written crate). (6) Re-test `esp-1.99` and
> later toolchains at each revision, and report the start-up fault to esp-rs with
> esp32sim's trace. Risk: the toolchain finding is from the emulator only; if silicon
> runs 1.99 images, the fault may be esp32sim's, and the section changes.
