# Preface

Embedded programming has always had a hardware tax. Before you could learn anything,
you bought a board, found the right cable, installed a vendor's tools, and then
discovered that half of what went wrong was a loose wire or a wrong pin. Rust has made
the software side of microcontrollers far better: memory safety without a garbage
collector, peripherals that the type system will not let you use twice, and `async`
code that runs on a chip with a few hundred kilobytes of RAM. The hardware tax stayed.

This book removes most of it. Nearly every program in it runs in **esp32sim**, an
open-source emulator of Espressif's ESP32 family written in Rust. It does not imitate a
chip at the level of function calls. It runs the chip's own mask ROM, the real
second-stage bootloader and your unmodified firmware image, instruction by instruction,
with models of displays, touch panels, sensors, LEDs, audio and Wi-Fi around it. The
image you run in the emulator is the image you would flash. You can finish the book
without a board; when you have one, every program in it runs there too, and every
chapter says what to try on it.

## Who this book is for

You know Rust at an intermediate level. Ownership and borrowing, traits and generics,
`Result` and `?`, closures, iterators and modules are familiar, and you have seen
`async` code, probably with tokio, without needing to know how an executor works
inside. You have seldom written `unsafe`, `Pin`, a `'static` bound on a spawned task or
`#![no_std]`; the book explains each where it first appears and assumes nothing beyond
*The Rust Programming Language*.

You have done a little embedded work: blinked an LED and a bit more, such as reading a
button, printing to a serial port or reading one I²C sensor, maybe through Arduino or
an esp-hal template. You have not yet had to deal with interrupts, DMA, linker
scripts, memory regions, executors, peripheral ownership or a datasheet's register
map. Those are what the book is about.

What you want is to write real `no_std` firmware in idiomatic Rust, with drivers,
displays, networking and the code that keeps a device running, and to understand why
it is built the way it is. The book answers "why" before "how" throughout, and
compares each new idea with something you know from a desktop program: threads and
tokio, an operating system's process and its heap, a queue between actors.

## What the book covers, and what it does not

The book follows one stack from a first `no_std` program to a finished product:
**esp-hal** for the hardware, **esp-rtos** as the scheduler, **Embassy** for async
tasks, timers and channels, **esp-radio** with **embassy-net** for Wi-Fi, and **LVGL**
through **oxivgl** for touch interfaces. Along the way it covers memory without an
operating system, I²C and SPI drivers written from datasheets and taken from crates,
DMA, displays from a small SPI panel to a 480×480 RGB panel, touch and gestures, PWM,
LEDs, encoders, the ADC and sound over I²S, HTTP, MQTT, WebSockets and TLS, Bluetooth LE
(built for a board and tested on your computer, since the emulator cannot run
esp-radio's Bluetooth controller yet), flash storage and SD cards, two cores and
interrupt priorities, watchdogs, crash records and updates over the air with rollback.
It treats testing as part of the work from Chapter 10 on: logic on your computer with
`cargo test`, drivers against mocks, and whole firmware images booted in the emulator
from a test.

Some things are deliberately left out. The book does not use ESP-IDF's `std` support
(`esp-idf-hal`, `esp-idf-svc`); Chapter 1 explains the difference and Appendix C helps
you read such code. It covers two chips, not the whole ESP32 family, though most of
what it teaches carries over (Appendix D names the others). It points to secure boot
and flash encryption without walking you through them, because both burn eFuses that
cannot be undone, and Espressif's guides are the authority there (Chapter 26). And it
is not a hardware design book: it reads schematics to find out how a board is wired,
but it does not design one.

## Two chips

Every program is written once, with the chip as a Cargo feature, and built for each
chip that can run it.

The **ESP32-S3** has two Xtensa LX7 cores. It is the main target: esp-hal has drivers
for nearly all of its peripherals, esp32sim rates its model "mature" and compares it
with silicon instruction by instruction, and the emulator models more of its boards
than any other chip's. It needs Espressif's fork of the Rust compiler, because upstream
Rust does not support Xtensa yet.

The **ESP32-S31** has two RISC-V cores and is Espressif's newest chip. It builds with
stable Rust, but everything around it is young: esp-hal says its support is "in early
stages of development", and esp32sim calls its model a "draft". Much of the book runs
on it anyway, Wi-Fi, LVGL and updates included. Where it cannot follow, because esp-hal
1.3 has no driver for a peripheral or esp32sim has no model of one, the chapter says
which, and what would have to change.

Seeing the two side by side is part of the lesson. The same Rust source builds for two
instruction sets, two memory maps and two toolchains, and you learn what a HAL
abstracts and what it cannot: addresses, interrupt controllers, peripheral sets and
the maturity of drivers. Every chapter states what runs on which chip, and
Appendix D collects the differences.

## An emulator first, and honest about its limits

The emulator is the book's bench. A chapter shows a program, runs it in esp32sim and
reads what the emulator saw: the console, the display as a PNG, the audio as a WAV file,
the network as a packet capture, the board's report of what the firmware touched.
Because emulated time is counted in the chip's own cycles, a run repeats exactly, which
makes the emulator a testing tool as well as hardware. And because esp32sim is a Rust
library, Chapter 24 turns it around: you write a model of the Lab Monitor's own board
and test the firmware against it.

An emulator checks some things and not others, and the book says which every time it
matters. esp32sim checks what your firmware *does*: its structure, the register
sequences its drivers write, its logic and its protocols. It does not check timing to
the cycle, analog behavior, radio physics or power. Where a chapter depends on
something the emulator models only in part, or not at all, an **Emulator:** note says
so, and where the emulator and a real chip may differ, an **On a board:** section says
what to check.

One more thing belongs here: what a board adds. Everything in this book, every
explanation, program and exercise, can be done and understood without a board, and
the book was written that way, against the emulator. Every output in its chapters'
main text comes from a real run, either of a program in the emulator or of a tool on
the author's computer, such as a compiler or espflash.

But the image you run in the emulator is the image you would flash, so the moment you
have a board, you can use it. Every program in the book flashes with one command, and
Appendix I lists them all, with what each one needs on a board. The book's own
programs went that way once it was written: every S3 program the book emulates was run
on a Freenove ESP32-S3 camera board, from the same flash image, and its console
compared with the emulator's, in December 2026. Where a program's logic decides the
output, the board printed what the emulator prints; where they differ, the differences
are the limits the chapters name, such as time, the speed of flash and memory, and two
cores that really run at once. The board also found two problems in the book's own
code, both fixed, and settled a question the emulator had raised: images that
Espressif's newer Rust toolchains built from esp-hal 1.2.3 failed at start-up on
silicon too, as they did in the emulator; esp-hal 1.3.0 fixes the cause (Chapter 26).
Each chapter's "On a board" section ends with a **Run on a board:** note that says what
its programs did on the board, and Appendix I records the board, the procedure and
every result. An ESP32-S31 board is expected, and other
boards may follow; their results will join the first board's there. Until then, what
the book says about the S31 rests on the emulator alone.

## The Lab Monitor

The book's examples share one product: the **Lab Monitor**, a wall panel for a small lab
or workshop. It measures temperature, humidity, pressure, light and the current of a
bench supply, and takes an 8×8 thermal image of a work area. It shows them on an LVGL
dashboard with live values, history charts, alarms and settings, or on a
single-instrument face on a round panel. It signals alarms with a ring of LEDs and
a chime (on the S3; the S31 shows them on screen), publishes its readings over MQTT,
serves a configuration page, keeps its settings and a log in flash, watches itself with
a watchdog, records its crashes, and updates itself over the air.

The chapters build it in pieces: its drivers in Chapter 9, its pipeline of tasks in
Chapter 6, a first screen in Chapter 11, the dashboard in Chapter 17, telemetry in
Chapters 18 and 19, settings in Chapter 21, robustness in Chapter 23 and its board
model in Chapter 24. Chapter 25 assembles them from one code base twice: on a
Waveshare ESP32-S3-Touch-LCD-4B for the S3 and on an Espressif ESP-Mosaico for the S31,
each extended with the Lab Monitor's sensors through a board model of the book's own.
The other examples come from the same world of instruments, sensors and workshop
equipment.

## How the book is organized

The book has five parts and nine appendices.

**Part I, From Blinky to Embassy** (Chapters 1–7), starts where you are: a blinky, a
button, a line on a serial port. It shows what `no_std` takes away and what replaces
it, how the chip boots from its mask ROM into your `main`, and why esp-hal hands you
each peripheral as a value you own. Chapter 4 makes interrupts and shared state hurt on
purpose, so that Embassy arrives in Chapter 5 as the answer to a problem you have felt.
The part ends with logging, panics and the emulator's debugging tools.

**Part II, Memory, Buses and Devices** (Chapters 8–13), connects the chip to the world:
static memory and the heap, I²C with a driver you write from a datasheet, testing on
the host and in the emulator, SPI with DMA and a first display, LEDs, PWM and
encoders, the ADC and sound.

**Part III, Displays and User Interfaces** (Chapters 14–17), moves to large panels and
framebuffers in PSRAM, touch and gestures, and LVGL from Rust, up to the Lab Monitor's
dashboard.

**Part IV, Connected and Robust Devices** (Chapters 18–23), joins Wi-Fi, speaks HTTP,
MQTT and WebSockets, secures a connection with TLS 1.3, offers a Bluetooth LE service,
stores settings and logs in flash, spreads work across two cores and interrupt
priorities, and recovers from faults and updates itself.

**Part V, Putting It Together** (Chapters 24–26), turns to the emulator as a library
and boards of your own, assembles the Lab Monitor on both chips, and takes the
firmware from the emulator to silicon.

The **appendices** are for reference: setting up your environment (A), a cheat sheet
of esp-hal and Embassy (B), reading older esp-rs code (C), the two chips side by side
(D), esp32sim (E), other UI stacks (F), a glossary (G), further reading (H), and
running the book's programs on real boards, with the record of the boards they have run
on (I).

Read Part I in order: everything after it assumes Embassy. After that, the order
matters less than it seems. Chapter 10's testing is worth reading before any chapter
after it, and each chapter names the earlier ones it builds on, so you can jump to a
topic you need and follow the references back.

## How to read a chapter

Every chapter has the same shape. It opens with the problem it solves and a list of
what you will learn, builds the ideas from small pieces, puts them together in a
program, and ends with common pitfalls, a summary and exercises with hints.

Five kinds of note recur, each with a label:

- **Emulator:** what esp32sim models here and what it does not.
- **S31:** the second chip's status, or a difference on it.
- **On a board:** what differs on silicon, and what to check there. Chapters 1 to 25
  also have an "On a board" section for readers who have one, and Chapter 26 turns
  them into a checklist.
- **Run on a board:** what the chapter's programs did on a real board (Appendix I).
- **Changed in esp-hal 1.x:** an API that older tutorials and examples show
  differently (Appendix C has more).

Code in the book comes from the repository. Every listing of a program is included
from a file that compiles, and the chapter names the crate and the program. The few
fragments that do not compile on their own, such as a trait as a crate defines it or
the shape of a call, are introduced as such in the text, and the cheat sheet in
Appendix B is made of them. The programs are named `chNN_name` after their chapter,
and their crates `chNN-slug`.

Outputs are copied from real runs, and each chapter says once which: the chip, the
board and esp32sim's revision. Most programs also have a **golden file**, the console
lines a run must print in order, which the book's tools compare with every run. So an
output in the text was not only real once: it is checked again each time the book's
checks run, as they did before every change to the code.

The book's plan, `planning/book-plan.md` in the repository, records its decisions and
the trials that checked each chapter's ground before it was written. Some chapters
cite it ("the plan's Appendix B"); you do not need it to follow the book, but it is
there if you want the full record of what was tried.

## The code and how to run it

The code is at <https://github.com/ldicocco/firmware-without-a-board>. It has three
Cargo workspaces:

- `code/firmware/`, the firmware for both chips: one crate per chapter with its
  programs, the chip-independent logic of each chapter in a `-logic` crate beside it,
  and the capstone's crates.
- `code/host/`, programs for your computer: `sim-harness`, which drives esp32sim as a
  library, the emulated tests of every chapter, the board models of Chapter 24, and the
  servers the firmware talks to (an MQTT broker, an HTTP and TLS server, a telemetry
  collector, a virtual Bluetooth central).
- `code/desktop/`, the LVGL user interfaces of Chapters 16 and 17 in a window on your
  computer, which uses nightly Rust and SDL2.

Appendix A sets up everything: both toolchains, espflash, esp32sim and the mask ROMs
in the repository's `.tools/` folder, and the C compilers LVGL needs. Then one script
builds a program for a chip, writes its flash image and boots it in the emulator:

```sh
tools/fw.py s3  run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
tools/fw.py s31 run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
```

Everything after `--` goes to esp32sim. `fw.py` picks the toolchain and target from
the chip (`cargo +esp-1.100` for the S3, `cargo +stable` for the S31), and with
`flash` instead of `run` it writes the same program to a board (Appendix I). Two more
commands run every check the book has:

```sh
python3 tools/run_examples.py --tests     # every program on its chips, then the host tests
cd code/host && cargo +stable test        # only the harness and the emulated tests
```

`run_examples.py` builds every program for the chips its first lines name, runs it in
esp32sim and compares its console with its golden file; `--only ch05` limits it to one
chapter's programs and `--chip s31` to one chip. `--tests` then runs the host tests:
the logic crates with `cargo test`, then the host workspace, whose tests boot the
firmware, press its buttons, change its sensors, cut its power and read its display.

**In a browser.** esp32sim also runs in a browser tab, compiled to WebAssembly, at
<https://mikroverk.github.io/esp32sim/>, and nothing you load there is uploaded. The
book does not publish ready-made images for it, but you can load your own build by
hand: `tools/fw.py s3 parts` (or `s31`) cuts a program's flash image into the
bootloader, partition table and application the page asks for, and Chapter 1 walks
through the form. The page runs esp32sim's own boards only. A program that needs a
board of the book's own, such as the capstone on its board model, boots there on the
plain carrier board and reports its sensors missing; for the full Lab Monitor, use the
host tests.

## Versions

The crates move fast, and much of what you find online describes older releases. The
book pins one tested combination and checks every API it names against the source of
these versions:

| Piece | Version |
| --- | --- |
| esp-hal | 1.3.0, with its `unstable` feature |
| esp-rtos | 0.5.0, with `embassy` |
| Embassy | embassy-executor 0.10.0, embassy-time 0.5, embassy-sync 0.8.0, embassy-net 0.9.1 |
| esp-radio | 1.0.0-rc.0 |
| oxivgl | 0.9.2, with oxivgl-sys 0.2.6 (LVGL 9.5.0) |
| espflash | 4.7.0 |
| esp32sim | `main` at revision `09d66784` (13 December 2026) |
| Rust for the S3 | Espressif's fork `esp-1.100` (1.100.0.0), installed by espup |
| Rust for the S31 and the host | stable 1.100.1; nightly only for `code/desktop` |

<!-- hal13: esp32sim revision after #505 merges -->

The firmware workspace's `Cargo.toml` lists the rest, and Appendix A has the tools.
esp32sim is pinned by revision because its latest release, `v0.4.0`, lacks fixes the
programs need (Appendix E); on the S31, esp-hal 1.3 also needs the model of the core's
CLINT that the book's pull request #505 adds, and on the S3, the RMT fix of its pull
request #506. The S3's toolchain is pinned by name, `esp-1.100`, the fork for Rust
1.100, which esp-hal 1.3.0 and its companion crates require. The book was first written on esp-hal 1.2.3 with the fork 1.98.1.0, because
the newer forks built esp-hal 1.2.3's start-up code into images that faulted before
`main`, in the emulator and on a board alike: a bug fixed in esp-hal 1.3.0, which
Chapter 26 traces. When you read code for other versions, Appendix C maps the old
names to these.

## Conventions

- "The S3" and "the S31" are the ESP32-S3 and the ESP32-S31. A note or a table that
  says "S31" without more is about the second chip's status.
- `chNN_name` is a program, `chNN-slug` its crate, and `--flag` an esp32sim flag
  unless the text names another tool.
- Commands run from the root of the repository unless they start with `cd`.
- "Emulated time" is the chip's time inside esp32sim; "wall time" is yours.

## License

The text of the book, its diagrams and its screen captures are © 2026 Luciano Di Cocco,
licensed under the Creative Commons Attribution-NonCommercial-ShareAlike 4.0
International License (CC BY-NC-SA 4.0). The code in the repository, including the
excerpts shown in the book, is available under the MIT license or the Apache License,
Version 2.0, at your option: use it in your own projects, commercial or not. The fonts
of the PDF are under the SIL Open Font License 1.1. One screen in Chapter 17 shows
esp32sim's own LVGL demo, whose application is MIT-licensed and whose components keep
their own licenses, as esp32sim's notice for the demo lists them.

esp32sim is MIT-licensed, unofficial and not affiliated with Espressif Systems, and
neither is this book. The chips' mask ROMs that it boots are Espressif's, published
under the Apache License 2.0.
