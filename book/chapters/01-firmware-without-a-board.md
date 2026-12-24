# Chapter 1 · Firmware Without a Board

A program on your laptop starts in the middle of a story. Before your `main` runs, an
operating system has initialized the hardware, loaded your binary from a file, given it
a stack and a heap, and connected its standard output to a terminal. When `main`
returns, the operating system cleans up after it. Firmware starts at the beginning of
that story. When a microcontroller comes out of reset there is no loader, no file
system and no terminal: only a few hundred kilobytes of RAM, a flash chip that holds
your image, and a CPU that fetches its first instruction from a fixed address. Every
service you are used to is either part of your own program or part of the short chain
of code that runs before it.

This book teaches you to write that kind of program in Rust, for Espressif's ESP32-S3
and its newer sibling, the ESP32-S31, and you need neither of them on your desk. Nearly
every program in the book runs in esp32sim, an open-source emulator of the ESP32 family
written in Rust. It boots the chip's own mask ROM, the real second-stage bootloader and
your unmodified firmware, and it models the board around the chip: buttons, LEDs,
displays, sensors, a Wi-Fi access point. The image you run in the emulator is the image
you would flash. If you do have a board, every chapter tells you what to try on it.

This chapter draws the map and sets up the tools. You will see what the Rust ecosystem
for Espressif's chips is made of and which half of it the book uses, what it means
for you that one chip has an Xtensa core and the other a RISC-V core, and what esp32sim
emulates and what it does not. Then you will run someone else's firmware, build the
book's first program for both chips, turn each build into a flash image, boot it from
the mask ROM, and run the same image in a browser tab.

**In this chapter you will learn:**

- what firmware is when no operating system runs underneath it
- how esp-hal, esp-rtos, esp-radio and the other esp-rs crates fit together, and why
  the book does not use ESP-IDF's `std` support
- what Xtensa and RISC-V mean for a Rust programmer: targets, toolchains and `espup`
- what esp32sim emulates, from the mask ROM to the board, and how it reports what it
  does not
- how to build `ch01_hello` for both chips, write a flash image and boot it in esp32sim
- how to read a boot log, from the ROM's first line to your program's
- how to run the same firmware in esp32sim's browser page

## What firmware is

Think about what happens when you run a Rust program on your computer. The shell asks
the kernel to start it; the kernel reads the executable, maps its code and data into a
fresh address space, sets up a stack, and jumps to a small piece of start-up code from
the C runtime, which calls Rust's runtime, which calls your `main`. When you call
`println!`, the standard library makes a system call that hands bytes to the kernel,
which passes them to a terminal. When you allocate a `Vec`, the allocator asks the
kernel for pages. When `main` returns, the process exits and the kernel takes back
everything it owned.

On a microcontroller, none of those layers exists unless you bring it. Firmware is the
program that owns the CPU from the moment the chip comes out of reset until power goes
away. Four differences shape everything that follows in this book.

- **It never returns.** There is nobody to return to. Your entry point has the type
  `fn main() -> !`, and the last thing it does is loop forever, or sleep until an
  interrupt wakes it.
- **It talks to hardware through memory.** A peripheral, such as a UART, a timer or an
  I²C controller, appears to the CPU as a block of *registers* at fixed addresses.
  Writing a value to one address starts a transfer; reading another tells you whether
  it has finished. There is no driver underneath you: the driver is a library in your
  program.
- **It has no standard library.** Rust's `std` assumes an operating system: files,
  threads, sockets, a heap. Firmware is written against `core`, the part of the
  standard library that needs none of those, and adds `alloc` only if it sets up a heap.
  Chapter 2 is about exactly that boundary.
- **It is one program.** There are no processes and no memory protection between parts
  of your code. Concurrency comes from interrupts (Chapter 4) and from an async
  executor that you link in like any other crate (Chapter 5).

What you get in exchange is control. You know what runs, when, and in how much memory.
A temperature sample is taken when your timer says so, not when a scheduler you have
never read gets around to it. That control is why embedded Rust is worth learning:
the compiler's checks for ownership and lifetimes, which on a desktop protect you from
data races and use-after-free bugs, here also protect you from two parts of your
firmware driving the same pin.

A *HAL*, a hardware abstraction layer, is what makes this practical. It wraps the
registers of each peripheral in types, so that a pin or a timer is a value your program
owns and passes around, and the compiler can check that only one part of the program
uses it. Chapter 3 starts there.

## The esp-rs ecosystem

Espressif's chips can be programmed from Rust in two ways, and you will meet both when
you search the web.

The first builds on **ESP-IDF**, the C framework Espressif ships for all its chips,
with FreeRTOS as its operating system. The crates `esp-idf-hal` and `esp-idf-svc` put
Rust's `std` on top of it: you get threads, a heap, files on flash and sockets, and
you build with Cargo while ESP-IDF's CMake build runs underneath.

The second leaves ESP-IDF out. The crates talk to the hardware directly, the program is
`no_std`, and your Rust code runs from the first instruction after the bootloader. This
is the half of the ecosystem the book uses, and the crates you will depend on are
these:

| Crate | Version | Role in the book |
| --- | --- | --- |
| `esp-hal` | 1.3.0 | drivers for every peripheral, `esp_hal::init`, the entry macro |
| `esp-rtos` | 0.5.0 | a small scheduler and Embassy's time driver (Chapter 5) |
| `esp-radio` | 1.0.0-rc.0 | Wi-Fi and Bluetooth LE (Chapters 18 to 20) |
| `esp-bootloader-esp-idf` | 0.7.0 | the descriptor ESP-IDF's bootloader looks for in an image |
| `esp-println`, `esp-backtrace` | 0.19.0, 0.21.0 | console output, the panic handler, backtraces |

Around them sit crates that are not Espressif's: Embassy, the async runtime the book
uses from Chapter 5 on; `embedded-hal`, the traits that let one sensor driver work on
any chip (Chapter 9); `heapless` and `static_cell` for memory you size at compile time
(Chapter 8); and LVGL's Rust bindings for user interfaces (Chapter 16).

Why the bare-metal half? Partly because it is the better tool for what this book
teaches. The book wants you to see what an operating system would hide: how the chip
boots, where your variables live, what an interrupt does, how a scheduler decides what
runs. With ESP-IDF underneath, all of that is real but out of view. Embassy's async
model, which the book uses from Chapter 5 on, also fits bare metal naturally: tasks
that wait for a timer or an interrupt cost a few hundred bytes each, not a thread's
stack. And the build is Cargo only, with no C framework to install.

That is not a judgment on the other half. If your team already writes ESP-IDF code in
C, or needs a component that exists only there, `std` on ESP-IDF lets you add Rust to
that project one module at a time. Appendix C shows how its code differs from the
book's, so you can read both.

> [!NOTE]
> **Changed in esp-hal 1.x:** esp-hal reached version 1.0 with a deliberately small
> stable API. Drivers whose API is still settling are behind the `unstable` feature,
> which the book turns on for every crate. Much of what you find online was written for
> esp-hal 0.x and uses names that no longer exist (`ClockControl`, `IO::new`,
> `#[entry]`), and two crates were renamed or merged: `esp-hal-embassy` became part of
> esp-rtos, and `esp-wifi` became esp-radio. Appendix C maps the old names to the new.

## Two chips, two instruction sets

The two chips in this book look alike from a distance: two CPU cores, Wi-Fi and
Bluetooth LE on the chip, a few hundred kilobytes of RAM, external flash and optional
PSRAM. Up close they differ where it matters to a compiler.

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| CPU | 2 × Xtensa LX7, up to 240 MHz | 2 × RISC-V (RV32IMAFC), up to 320 MHz |
| Rust target | `xtensa-esp32s3-none-elf` | `riscv32imafc-unknown-none-elf` |
| Toolchain | Espressif's fork of Rust (`esp-1.100`), with `-Zbuild-std` | stable Rust |
| esp-hal support | the full driver set | a growing subset (Appendix D) |
| esp32sim support | mature | draft, and growing fast |

The **ESP32-S3** has been on the market since 2021 and is the best-supported chip in
both esp-hal and esp32sim: displays, audio, cameras, and more of esp32sim's boards than
any other chip.
Its cores are Xtensa LX7, an architecture Espressif licenses from Cadence. The
**ESP32-S31** is new. Its cores implement RISC-V, the open instruction set, with the
multiply (`M`), atomic (`A`), single-precision floating-point (`F`) and compressed
(`C`) extensions; the target name spells them out. esp-hal supports a subset of its
peripherals so far, and esp32sim models it on a bare module and on Espressif's
ESP-Mosaico board. The book follows the S3 first and the S31 wherever the crates and
the emulator allow; every chapter says which programs run where, and Appendix D puts
the two chips side by side.

For most of your code the difference is invisible. esp-hal gives both chips the same
driver types, so a program that blinks an LED or reads a sensor is the same source for
both. The instruction set shows in four places: the toolchain, which comes next; the
start-up code that runs before `main` (Chapter 2); how interrupts and atomic
operations work (Chapter 4); and the size of your images, which you will see at the
end of this chapter.

### Toolchains: `espup`, `esp-1.100` and stable

Rust's official releases include RISC-V targets, so the S31 needs nothing but stable
Rust and one `rustup target add`. They do not include Xtensa. Espressif maintains a
fork of the Rust compiler, with its own build of LLVM, that does, and a tool called
`espup` installs it, together with the GCC linker for Xtensa. No precompiled `core`
library exists for the target, so Cargo compiles `core` and `alloc` from source along
with your program, which is what the flag `-Zbuild-std=core,alloc` asks for.

`espup` names the toolchain it installs `esp`, and replaces it with the newest version
on every update. The book names a version instead: `esp-1.100`, Espressif's Rust
1.100.0.0, because esp-hal 1.3.0 and its companion crates need Rust 1.100. The version
has mattered more than it should. In the trial that set up the book's workspace, on
esp-hal 1.2.3, toolchains `esp-1.98`, `esp-1.99` and `esp-1.100` all compiled and
linked this chapter's program, but only the image from `esp-1.98` ran. The images from
the two newer toolchains stopped in their own start-up code, moments after the
bootloader jumped to them (some 850,000 instructions after power-on, most of them the
ROM's and the bootloader's), inside the runtime's exception handler, with a stack
pointer that was already garbage. A real S3 board later failed the same way, so the
fault lay in what the newer toolchains built from esp-hal 1.2.3's start-up code, not in
the emulator: a known bug, fixed in esp-hal 1.3.0, which is why the book builds the
S3 with `esp-1.100` and esp-hal 1.3.0 together. Chapter 26 tells the whole case.

### One workspace, two toolchains

All firmware in the book lives in one Cargo workspace, `code/firmware/`, with one
`Cargo.lock`. Each program can be built for either chip, and the chip is a Cargo
feature: `s3` or `s31`, exactly one. The workspace has no `rust-toolchain.toml`,
because that file pins a single toolchain and the two chips need different ones.
Instead, a small script, `tools/fw.py`, picks the toolchain, the target and the feature
from the chip's name, and keeps one target directory per toolchain so the two builds
never mix:

```sh
tools/fw.py s3  build -p ch01-hello --bin ch01_hello
#   cargo +esp-1.100 build ... --target xtensa-esp32s3-none-elf --features s3 -Zbuild-std=core,alloc
tools/fw.py s31 build -p ch01-hello --bin ch01_hello
#   cargo +stable build ... --target riscv32imafc-unknown-none-elf --features s31
```

You can run those `cargo` commands yourself; the script only saves you from typing
them, and it prints each one before it runs it.

## esp32sim: a chip and a board in software

esp32sim is the reason you do not need a board for this book, so it is worth knowing
what it does and how far to trust it.

### What it runs

An emulator can start a program in two ways. It can load the program's code into
memory and jump to its entry point, skipping everything that comes before; that is
quick, and it hides every bug in the boot. Or it can do what the chip does. esp32sim
does the second when you give it `--boot rom`. It loads the chip's **mask ROM**, the
code Espressif burned into the silicon, which you download as an ELF file from
Espressif's `esp-rom-elfs` repository. It resets the emulated CPU to the ROM's reset
vector, and from there everything runs as on the chip: the ROM reads the
**second-stage bootloader** from flash and starts it; the bootloader reads the
**partition table**, finds your **application**, maps it into the address space and
jumps to it. None of that code is patched or replaced. If a register the boot depends
on were modeled wrongly, the boot would fail in the emulator as it would on a board.

Around the chip, esp32sim models a **board**: what is wired to the pins. On the S3 you
can choose among several real boards (`--board`):

| `--board` | Chip | What is on it | Used in |
| --- | --- | --- | --- |
| `none` | both | a bare module: flash, PSRAM, the console | most of Part I |
| `atech14` | S3 | buttons, an encoder, WS2812 LEDs, a small display, audio | Chapters 3, 5, 12, 13 |
| `custom` | S3 | sensors and displays you pick, on the buses you pick | Chapters 6, 9 to 11, 15 |
| `waveshare-lcd4b` | S3 | a 480×480 touch display, audio | Chapters 14 to 17, 24, 25 |
| `mosaico` | S31 | a round touch display, IMU, compass, battery gauge | Chapters 3, 5, 8, 9, 11, 12, 14 to 17, 24, 25 |

There are more, listed in Appendix E, and Chapter 24 shows you how to build a board of
your own in Rust, which is how the book's capstone gets the exact sensors it needs.

### Time in the emulator

esp32sim keeps the chip's time, not yours. Its clock is the number of CPU cycles the
emulated chip has executed, so a program that waits half a second waits exactly
120 million cycles on an S3 at 240 MHz, however long that takes on your computer. A
run of this chapter's program covers 1.5 seconds of emulated time; on the author's
laptop that took 1.7 seconds of wall time for the S3 and 3.1 seconds for the S31. A
program that mostly sleeps runs faster than real time, because esp32sim skips ahead
while the CPU waits for an interrupt; a program that computes all the time runs
slower.

Because nothing in a run depends on your computer's clock, a run repeats exactly: the
same image, the same flags and the same inputs give the same console output, down to
the instruction count. That is what makes the emulator useful for tests, which is
the subject of Chapter 10.

### How it compares

Two other ways to run ESP32 firmware without hardware are widely used, and they make
different trade-offs.

- **Espressif's fork of QEMU** emulates the CPU, memory and a set of peripherals of the
  ESP32, ESP32-S3, ESP32-C3 and ESP32-C6. It is maintained by Espressif and integrated
  into ESP-IDF's tools (`idf.py qemu`). It emulates the chip rather than a board:
  apart from a virtual display of its own, nothing is wired to the pins, no buttons, no
  sensors, no real display controllers.
- **Wokwi** is a hosted simulator, in the browser and in VS Code, for the ESP32 family
  and other microcontrollers, with a library of parts you wire up in a diagram. It
  supports Rust projects, both `std` and `no_std`. It is a commercial product rather
  than an open-source program.

esp32sim sits between them. Like QEMU, it is open source (under the MIT license) and
runs on your machine; like Wokwi, it models boards, and it runs in a browser page too.
What sets it apart for this book is that it boots the real ROM and bootloader, that its
boards are Rust code you can extend, and that it is a library as well as a program, so
a Rust test can boot your firmware and check what it prints and draws. It is also the
only one of the three that emulates the ESP32-S31.

### What it does not do

An emulator is only as good as its models, and esp32sim is honest about its models.
Each chip has a status page in esp32sim's documentation and a table of which
peripherals are modeled. At the end of every run, esp32sim reports the registers your
firmware touched that its model does not implement. You will see such a report on the
S31 later in this chapter. When a chapter of this book depends on something the
emulator does not model, the chapter says so.

> [!NOTE]
> **Emulator:** esp32sim checks what your firmware *does*: its structure, the register
> sequences its drivers write, its logic and its protocols. It does not check timing to
> the cycle, analog behavior, radio physics or power consumption. A program that works
> in the emulator still needs a board before you ship it; Chapter 26 is about that step.

## Installing everything

Appendix A walks through the installation, with a table of the problems readers have
met and their fixes. In short, you need:

1. **Stable Rust** with the S31's target:
   `rustup target add riscv32imafc-unknown-none-elf`.
2. **Espressif's toolchain for the S3**, installed with `espup` as `esp-1.100`, and its
   environment script, which puts the Xtensa linker on your `PATH`:
   `. ~/export-esp-1.100.sh` in every new shell (or `. ~/export-esp.sh`, espup's
   default name, if you installed it without `--export-file`).
3. **espflash** 4.7.0, which writes flash images (4.5.0 or newer is required for the
   S31).
4. **esp32sim** 0.5.0, the release the book pins, from its prebuilt binary (or built
   from source), and a clone of its repository next to the book's, with its browser
   page and sample firmware.
5. **The mask ROMs**, which a script in esp32sim's repository fetches.
6. **The book's repository**, with `espflash`, `esp32sim` and the ROMs in its `.tools/`
   folder, where `tools/fw.py` looks for them first.

When Appendix A is done, this command from the root of the book's repository should
end with the line `ch01_hello: done`:

```sh
tools/fw.py s31 run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
```

The rest of this chapter explains what that command did.

## A first run: someone else's firmware

Before you build anything, run a firmware that exists already, to see the emulator
on its own. esp32sim's repository includes the images of a real product's firmware:
the Pocket Synth of the Atech 14-port kit, a small synthesizer with a display, a rotary
encoder, buttons and LEDs, built with PlatformIO. It is not Rust, and that is the
point: esp32sim runs whatever a board would run.

Change to your esp32sim checkout, which Appendix A puts next to the book's repository,
and run:

```sh
cd ../esp32sim
FW=web/wasm/fw/public
../firmware-without-a-board/.tools/bin/esp32sim --boot rom \
    --rom ../firmware-without-a-board/.tools/roms/esp32s3_rev0_rom.elf \
    --bootloader $FW/atech-bootloader.bin --ptable $FW/atech-ptable.bin \
    --app $FW/atech-firmware.bin --script $FW/atech-script1.txt \
    --tft-png synth.png --wav synth.wav --max-seconds 5
```

The chip is the S3 and the board `atech14`, both esp32sim's defaults. The three images
are the ones a PlatformIO build writes: the bootloader, the partition table and the
application. The script plays the part of a user, at emulated times:

```text
# seconds  command
1.5  press btn1 150
2.2  knob cw 2
2.8  press btn1 150
3.4  press btn2 120
4.0  serial {"action":"set_note","value":"9"}
4.3  press btn1 150
5.0  stop
```

Each line acts on the board at an emulated time: a button pressed for 150 ms, the
encoder turned two detents clockwise, a line of text sent into the serial console. The
firmware logs what it sees as JSON, and the run ends with a report. On the author's
laptop the five emulated seconds took under two seconds. Afterwards, `synth.png` holds
what the display showed at the end, the title "POCKET SYNTH" over the note the script
played, and `synth.wav` holds five seconds of the synthesizer's audio, which the
firmware sent to the board's amplifier over I²S. Both files are in esp32sim's checkout;
`cd ../firmware-without-a-board` takes you back to the book's, where the rest of the
chapter runs.

Two things in the output look like errors, and neither is. The ROM's banner, from
`ESP-ROM:esp32s3-20210327` to `entry 0x403c98b8`, appears twice: the S3's ROM prints
on two consoles, UART0 and USB-Serial-JTAG, and esp32sim shows both. The two consoles
come back later in this chapter; with `--console usb` the banner would appear once. And
the run ends with a register dump, a few lines per core with the program counter, a
field named `exccause` and the contents of the registers. It looks like a crash
report, but esp32sim prints it at the end of every run unless you pass `--no-dump`.
Here the run simply stopped at the five-second mark, wherever the cores happened to
be, and `exccause=4` names only the last exception they took, an ordinary interrupt.
Chapter 7 reads such a dump when a program stops where it should not.

Every board's model works this way: it turns what the chip does on its pins into
something you can look at or listen to, and turns your script into what a person would
do with the board. Chapter 3 presses the same board's buttons for your own program.

## Your first firmware: `ch01_hello`

The book's first program does very little, on purpose. It says which chip it runs on,
counts three steps half a second apart on the chip's own clock, says it is done, and
then idles forever. Everything interesting about it is in how it gets from source code
to a running chip.

### The crate

The program is the crate `ch01-hello` in the firmware workspace, with one binary,
`ch01_hello`. Its manifest:

```toml
[package]
name = "ch01-hello"
description = "Chapter 1: the first firmware, for the ESP32-S3 and the ESP32-S31"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish.workspace = true

[[bin]]
name = "ch01_hello"
path = "src/bin/ch01_hello.rs"
test = false
bench = false

[dependencies]
esp-hal = { workspace = true }
esp-bootloader-esp-idf = { workspace = true }
esp-println = { workspace = true }
esp-backtrace = { workspace = true }

# The chip: exactly one.
[features]
s3 = [
    "esp-hal/esp32s3",
    "esp-bootloader-esp-idf/esp32s3",
    "esp-println/esp32s3",
    "esp-backtrace/esp32s3",
]
s31 = [
    "esp-hal/esp32s31",
    "esp-bootloader-esp-idf/esp32s31",
    "esp-println/esp32s31",
    "esp-backtrace/esp32s31",
]
```

The `[[bin]]` section turns off `test` and `bench` for the binary. Cargo's test harness
needs `std`, which this target does not have, so `cargo test` on the workspace would
otherwise fail on every firmware binary. (Chapter 10 shows where the tests go instead.)

The dependencies come from the workspace, which pins one tested combination of
versions for every firmware crate in the book:

```toml
# One tested combination (Trial T1, 7 December 2026). Every Espressif crate
# needs the chip as a feature, which each firmware crate sets through its
# `s3` and `s31` features.
[workspace.dependencies]
esp-hal = { version = "~1.3.0", features = ["unstable"] }
esp-rtos = { version = "0.5.0", features = ["embassy"] }
esp-bootloader-esp-idf = "0.7.0"
esp-println = "0.19.0"
esp-backtrace = { version = "0.21.0", features = ["panic-handler", "println"] }
esp-alloc = "0.12.0"
embassy-executor = "0.10.0"
embassy-time = "0.5.2"
embassy-sync = "0.8.0"
embassy-futures = "0.1.2"
embassy-embedded-hal = "0.6.0"
critical-section = "1.2.0"
static_cell = "2.1.1"
heapless = "0.9.4"
allocator-api2 = { version = "0.3.1", default-features = false, features = ["alloc"] }
embedded-hal-async = "1.0.0"
log = "0.4.35"
# Sensor drivers (Chapter 9), all async, all on stable Rust.
embedded-aht20 = { version = "0.3.1", features = ["async"] }
edrv-bme280 = "0.1.1"
ina226 = { version = "0.3.0", features = ["async"] }
bq27220-async = "0.1.0"
# `sqrtf` and the other math functions that `core` lacks.
libm = "0.2.16"
# Displays (Chapter 11): a panel driver, drawing, and an SPI device for one bus.
mipidsi = "0.10.0"
embedded-graphics = "0.8.2"
embedded-hal = "1.0.0"
embedded-hal-bus = "0.3.0"
# LVGL 9.5 (Chapters 16 and 17), pinned exactly: oxivgl is pre-1.0 and says it
# is not API-stable. `oxivgl-sys` compiles LVGL's C sources for the chip.
oxivgl = { version = "=0.9.2", default-features = false }
oxivgl-sys = { version = "=0.2.6", default-features = false }
# The network (Chapters 18 and 19). esp-radio wraps Espressif's closed Wi-Fi
# libraries; it is a release candidate, so 1.0.0-rc.0 is pinned exactly. embassy-net
# is the TCP/IP stack on smoltcp, with only the protocols the book uses.
esp-radio = { version = "=1.0.0-rc.0", features = ["wifi"] }
embassy-net = { version = "0.9.1", features = [
    "medium-ethernet",
    "proto-ipv4",
    "dhcpv4",
    "dns",
    "tcp",
    "udp",
] }
embedded-io-async = "0.7.0"
# A DHCP server for the setup access point (Chapter 18), which embassy-net does
# not have: edge-dhcp, on embassy-net through edge-nal-embassy.
edge-dhcp = "0.8.1"
edge-nal = "0.7.0"
edge-nal-embassy = { version = "0.9.1", default-features = false, features = [
    "proto-ipv4",
    "medium-ethernet",
    "udp",
] }
# Application protocols (Chapter 19). Serialization: serde without `std`, and
# three encoders to compare. Pre-1.0 protocol crates are pinned exactly.
serde = { version = "1.0.230", default-features = false, features = ["derive"] }
postcard = { version = "1.2.0", default-features = false }
serde-json-core = { version = "0.7.0", default-features = false, features = ["heapless"] }
serde_json = { version = "1.0.157", default-features = false, features = ["alloc"] }
# An HTTP server with WebSockets, an HTTP client, an MQTT 5 client, TLS 1.3.
picoserve = { version = "=0.21.0", default-features = false, features = ["embassy", "ws"] }
reqwless = { version = "=0.14.0", default-features = false }
# rust-mqtt's `alloc` gives each received packet its own buffer on the heap.
rust-mqtt = { version = "=0.6.0", default-features = false, features = ["v5", "alloc"] }
embedded-tls = { version = "=0.19.0", default-features = false }
# The random numbers embedded-tls asks for, in the trait version it uses.
rand_core = { version = "0.6.4", default-features = false }
# SHA-1 for the WebSocket handshake's accept key, written by hand in Chapter 19.
sha1_smol = "1.0.1"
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
# Storage (Chapter 21). esp-hal's `flash` driver reads, writes and erases the
# flash chip.
# esp-bootloader-esp-idf reads the partition table on top of it (its
# `unstable-hal` feature), and its `embedded-storage` feature gives each
# partition embedded-storage's NOR flash traits. sequential-storage keeps a
# key-value map and a queue on any NOR flash, through the async traits of
# embedded-storage-async (embassy-embedded-hal's `BlockingAsync` adapts the
# blocking flash). The SD card: esp-hal's SDMMC host under the `sdio` crate's
# card, and embedded-sdmmc's FAT on top.
embedded-storage = "0.3.2"
embedded-storage-async = "0.4.2"
sequential-storage = "=8.0.2"
sdio = "0.5.4"
block-device-driver = "0.2.0"
aligned = "0.4.3"
embedded-sdmmc = { version = "0.10.0", default-features = false }
# Two cores and priorities (Chapter 22). p256 is the curve of Chapter 19's TLS
# handshakes, from the crate embedded-tls computes with: here it is the
# handshake's work without the network.
p256 = { version = "0.13.2", default-features = false, features = ["ecdh", "ecdsa"] }
# Power, watchdogs and updates (Chapter 23). SHA-256 in software, to check an
# update image as it arrives, on the host as on the chip.
sha2 = { version = "0.11.3", default-features = false }
# Atomics that esp-hal lets live in RTC memory that a reset keeps
# (`#[esp_hal::ram(unstable(rtc_fast, persistent))]`).
portable-atomic = { version = "1.15.0", default-features = false }
```

The `features` section is how the crate chooses its chip. Every Espressif crate needs
to know which chip it is built for, because registers, interrupts and memory maps
differ, and each crate takes the chip as a feature of its own: `esp-hal/esp32s3`,
`esp-println/esp32s3` and so on. The crate's own features, `s3` and `s31`, switch all
of them on together, so that `--features s3` is the only thing a build has to say.

### The program

Here is the whole program:

```rust
//! Chapter 1's first firmware: it says which chip it runs on, counts three
//! half-second steps on the chip's clock, and stops.
//!
//! From the repository's root: `tools/fw.py s3 run -p ch01-hello --bin ch01_hello`
//! (or `s31` for the ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::time::Instant;
use esp_println::println;

// The application descriptor that ESP-IDF's second-stage bootloader looks
// for in every image.
esp_bootloader_esp_idf::esp_app_desc!();

#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    println!("Hello from the {}!", esp_hal::chip!());

    let delay = Delay::new();
    let start = Instant::now();
    for step in 1..=3 {
        delay.delay_millis(500);
        println!("step {step} at {} ms", start.elapsed().as_millis());
    }
    println!("ch01_hello: done");

    loop {
        delay.delay_millis(1000);
    }
}
```

Take it from the top.

`#![no_std]` tells the compiler that this crate links `core` but not `std`. Everything
in `core` is still there: `Option`, `Result`, iterators, slices, formatting, traits.
What is missing is everything that needs an operating system. `#![no_main]` tells it
that there is no `main` function in the usual sense: the standard start-up sequence,
which on a desktop calls `main` with the program's arguments, does not exist, and the
entry point is defined in another way. Chapter 2 takes both attributes apart.

The two `compile_error!` lines guard the chip features. If you build without a chip,
or with both, the build stops with a message that says what to do, instead of with two
hundred errors from inside esp-hal. Every firmware crate in the book starts this way.

`use esp_backtrace as _;` links a crate without naming anything from it. A `no_std`
program must define what happens when it panics, and esp-backtrace does that: it
prints the panic message and a backtrace on the console, then halts. Chapter 7 shows
it at work.

`esp_bootloader_esp_idf::esp_app_desc!()` places a small structure, the *application
descriptor*, at a fixed place in the image: among other things, the application's
version, its name and the date it was built. ESP-IDF's second-stage bootloader, which
the book uses as every ESP-IDF project does, expects one in every application image,
and tools read it to tell which firmware a board runs.

`#[esp_hal::main]` marks the entry point. The macro exports the function under the
name esp-hal's start-up code calls once memory is set up, and the build fails unless
the function never returns (the `-> !`). By then, the stack is ready, statics have
their initial values and the CPU runs at the clock the bootloader set.

`esp_hal::init` configures the chip and hands you its peripherals. Its argument is a
configuration, here the default with the CPU clock at its maximum: 240 MHz on the S3,
320 MHz on the S31. Its result is a struct with one field per peripheral, each a value
of its own type: `peripherals.GPIO2`, `peripherals.TIMG0`, `peripherals.I2C0`. This
program uses none of them, so it binds the result to `_peripherals`; Chapter 3 is about
what owning one of those values means.

`esp_hal::chip!()` expands to the chip's name as a string, `"esp32s3"` or
`"esp32s31"`. `println!` comes from esp-println, not from `std`: it formats its
arguments and writes the bytes to the chip's console, a UART or the USB port's serial
interface (more on which one later).

`Delay` busy-waits: `delay_millis(500)` spins until the chip's clock has advanced
half a second. `Instant::now()` reads a free-running hardware timer, and `elapsed()`
gives the time since then. Both are fine for a first program and wrong for most
others, because a CPU that spins cannot do anything else. Chapter 5 replaces them with
timers that let the CPU sleep or run other tasks.

The final `loop` keeps the program alive. Returning is not an option, and the type
`!` enforces that: the compiler rejects any path out of `main`.

> [!NOTE]
> **Changed in esp-hal 1.x:** Older examples start with
> `let peripherals = Peripherals::take();`, build a clock tree with
> `ClockControl::boot_defaults`, and pass `&clocks` to every driver. In esp-hal 1.x,
> `esp_hal::init` does all of that, and drivers find the clocks themselves.

### Starting your own projects

The book's programs are written by hand and share the workspace's settings, so every
crate is as small as possible and each chapter adds only what it explains. For a
project of your own outside the book, esp-rs offers a generator, `esp-generate`, that
asks which chip and which features you want and writes a complete project: manifest,
toolchain file, linker settings and a `main`. Its output contains the same pieces you
have just read, plus a `rust-toolchain.toml` for its single chip.

## From source to a running chip

`tools/fw.py s3 run` does three things, and you can see each one, because it prints
every command before running it. fw.py prints them with absolute paths; here they are
with paths that start at `code/firmware`, so you can run them by hand from there, one
after the other.

**It builds** the program with the chip's toolchain, target and feature, in release
mode, into the S3's own target directory:

```sh
CARGO_TARGET_DIR=target/esp-1.100 cargo +esp-1.100 build -p ch01-hello --bin ch01_hello \
    --target xtensa-esp32s3-none-elf --features s3 -Zbuild-std=core,alloc --release
```

The result is an ELF file, the same format a desktop Linux program has: code, data and
symbols, with an address for every section. A chip cannot boot an ELF file.

**It writes a flash image** with espflash, into a folder of the target directory:

```sh
mkdir -p target/esp-1.100/images
espflash save-image --chip esp32s3 --merge \
    target/esp-1.100/xtensa-esp32s3-none-elf/release/ch01_hello \
    target/esp-1.100/images/ch01_hello-s3.bin
```

`save-image` converts the ELF into the ESP image format, a header followed by the
segments the bootloader has to load or map. `--merge` puts three images into one file,
each at the offset where the chip expects it, and pads the rest:

| Offset | Content | Size |
| --- | --- | --- |
| `0x0` (S3), `0x2000` (S31) | the second-stage bootloader, which espflash bundles | about 20 KiB |
| `0x8000` | the partition table: what is where in flash | 3 KiB |
| `0x10000` | your application, in the partition called `factory` | 93,264 bytes (S3), 53,024 bytes (S31) |

The merged file is 4 MiB, the size of the flash espflash assumes, and it is exactly what
you would write to a board's flash. espflash prints the application's size as it saves
the image.

**It boots the image** in esp32sim:

```sh
../../.tools/bin/esp32sim --chip s3 --boot rom --rom ../../.tools/roms/esp32s3_rev0_rom.elf \
    --flash-image target/esp-1.100/images/ch01_hello-s3.bin \
    --elf target/esp-1.100/xtensa-esp32s3-none-elf/release/ch01_hello \
    --console usb --board none --flash-mb 4 \
    --exit-on "ch01_hello: done" --max-seconds 5
```

Each flag has a job:

- `--chip s3` and `--boot rom`: emulate the S3 and start from the mask ROM.
- `--rom` names the ROM's ELF file.
- `--flash-image` and `--flash-mb 4`: a 4 MiB flash chip holding the merged image.
- `--elf` loads the program's symbols, so that esp32sim's reports name functions
  instead of addresses. It does not load any code.
- `--console usb` prints what the chip sends over the USB port's serial interface.
  The next section explains the choice.
- `--board none` is a bare module, with nothing on the pins.
- `--exit-on` and `--max-seconds` end the run: when the console has printed the text,
  or after five emulated seconds. Without a limit, a firmware that loops forever keeps
  the emulator running until you press Ctrl-C.

`fw.py` adds the first eight flags itself; everything after `--` on its command line
goes to esp32sim, which is where `--exit-on` and `--max-seconds` came from.

### Reading the boot log

Here is the console of the S3 run, everything the chip printed, from the ROM's first
line to the program's last (emulated, esp32sim 0.5.0, the S3 image built with
`esp-1.100`):

```text
ESP-ROM:esp32s3-20210327
Build:Mar 27 2021
rst:0x1 (POWERON),boot:0xf (SPI_FAST_FLASH_BOOT)
SPIWP:0xee
mode:DIO, clock div:2
load:0x3fce2820,len:0x13b0
load:0x403c8700,len:0xd74
load:0x403cb700,len:0x2ef8
entry 0x403c88f4
I (6) boot: ESP-IDF v6.1-829-g9a97f6c54ec 2nd stage bootloader
I (7) boot: chip revision: v0.2
I (7) boot.esp32s3: Boot SPI Speed : 40MHz
I (7) boot.esp32s3: SPI Mode       : DIO
I (7) boot.esp32s3: SPI Flash Size : 4MB
I (7) boot: Partition Table:
I (7) boot: ## Label            Usage          Type ST Offset   Length
I (7) boot:  0 nvs              WiFi data        01 02 00009000 00006000
I (7) boot:  1 phy_init         RF data          01 01 0000f000 00001000
I (7) boot:  2 factory          factory app      00 00 00010000 003f0000
I (7) esp_image: segment 0: paddr=00010020 vaddr=3c000020 size=0192ch (  6444) map
I (8) esp_image: segment 1: paddr=00011954 vaddr=3fc89a90 size=005c4h (  1476) load
I (8) esp_image: segment 2: paddr=00011f20 vaddr=40378000 size=01a90h (  6800) load
I (9) esp_image: segment 3: paddr=000139b8 vaddr=00000000 size=0c660h ( 50784) 
I (13) esp_image: segment 4: paddr=00020020 vaddr=42010020 size=06c0ch ( 27660) map
I (15) boot: Loaded app from partition at offset 0x10000
Hello from the esp32s3!
step 1 at 500 ms
step 2 at 1000 ms
step 3 at 1500 ms
ch01_hello: done
```

Three programs wrote this, one after the other, and you can tell where each one takes
over.

**The mask ROM** writes the first nine lines. It reports its own build date (March 2021
for the S3's ROM), the reset cause (`POWERON`, the chip was just switched on) and the
boot mode, which the chip reads from its strapping pins: `SPI_FAST_FLASH_BOOT`, start
from flash, as opposed to waiting for a firmware download over the serial port. Then
it reads the bootloader's image header from flash and copies the bootloader's three
segments into RAM, one `load:` line each, with the address and length of each.
`entry` is the address it jumps to.

**The second-stage bootloader** writes the lines that start with `I (…)`: ESP-IDF's
log format, a level (`I` for info) and the milliseconds since boot. The bootloader
espflash bundles comes from ESP-IDF 6.1. It reports the flash settings it found, then
prints the partition table it read at `0x8000`. Three partitions: `nvs` and
`phy_init`, which ESP-IDF projects use for settings and radio calibration and this
program ignores, and `factory`, the application, at `0x10000`.

Then it loads the application's segments, and here is something an operating system
would never show you. Some segments say `load`: their bytes are copied from flash into
RAM, at the address `vaddr`, because they hold data the program will change or code
that must run from RAM. Others say `map`: they stay in flash, and the chip's memory
management unit makes them appear at an address in the CPU's address space, read
through a cache. On the S3, `0x42010020` is where the program's code appears, and
`0x3c000020` its read-only data, such as the string `"Hello from the {}!"`. The S3
executes most of your program straight from flash, through that cache.

Segment 3 has the address 0 and no type. It is padding, 50,784 bytes of it. The memory
management unit maps flash in pages of 64 KiB, and a mapped segment must start at the
same offset within a page in flash as in the address space, so espflash fills the gap
before segment 4 with an unused segment. That padding is why the S3's application
(93,264 bytes) is so much larger than the S31's (53,024 bytes): without it, the S3's
would be the smaller of the two. Chapter 2 returns to the memory map.

**Your program** writes the last five lines: its greeting, then three steps, each
exactly 500 ms after the one before, since the emulator's time is the chip's clock and
nothing else runs on the chip. How long did the boot take? The bootloader's timestamps
reach 15 ms, but they are the bootloader's own reckoning, and the emulator's clock,
which you will see in a moment, says less: the run ended 1.506 seconds after power-on,
so about 6 ms passed before the program started counting. Chapter 5 comes back to that
difference, because it shifts every timestamp the S3 prints.

The S31's log has the same shape. Its ROM is from December 2025, its bootloader sits
at `0x2000` instead of `0x0`, and its addresses differ: RAM starts at `0x2f000000`,
and flash is mapped at `0x40000000`. Its application has four segments, and no padding
segment.

### Two consoles

An ESP32-S3 has two ways to talk to a computer. One is **UART0**, a classic serial
port on two pins, which most development boards connect to a USB-to-serial chip. The
other is built into the chip's USB port: **USB-Serial-JTAG**, which appears on your
computer as a serial port without any extra chip, and also carries the debugging
interface. The ROM and the bootloader print on both. esp-println has to pick one, and
in its default mode, `auto`, it looks at the USB port: if a computer has sent the
packets a USB host sends every millisecond, it prints there, and otherwise it prints
on UART0.

esp32sim shows you whichever consoles you ask for with `--console`. On both emulated
chips, esp-println sees a USB host, as on a board plugged into a computer by its USB
port, and your program's lines appear only on the USB console. That is why `fw.py`
passes `--console usb`: it shows everything once, the ROM's and the bootloader's lines
and then the program's. With `--console all` you would see the ROM's and the
bootloader's lines twice, interleaved.

### What the emulator reports

The console is only part of what esp32sim prints. Its own messages start with `[emu]`
and go to standard error, so they mix with the console in your terminal but not in a
file or a pipe. Two of them matter now. The first appears when the `--exit-on` text
arrives, and the second ends the run:

```text
[emu] --exit-on "ch01_hello: done" matched on usb at t=1.506s
[emu] stop: Halted — core0 361496530 + core1 0 insns in 1.7s wall = 208.0 Minsn/s; emulated 1.506s (361496576 cycles); 85 exceptions, 0 interrupts
```

The run stopped because the text appeared, 1.506 seconds after power-on: about 6 ms
of ROM, bootloader and start-up code, then 1.5 seconds of counting (the S31 needed
about 4 ms before it started). Core 0 executed 361 million instructions. Core 1
executed none, because nothing started it: a program runs on one core until it asks
for the second, which Chapter 22 does. The count of exceptions is not a count of
faults; Chapter 2 explains what the S3's core uses exceptions for. And the program
needed no interrupts, because `Delay` spins instead of waiting for one.

The S31's report ends with lines about the chip's model:

```text
esp32s31: 30 unmodelled peripheral registers used as storage: 0x20109c0c=0x64646400 0x2010f804=0x103010b 0x20583e00=0x0 0x20587084=0x0 0x20587098=0x0 0x205870ac=0x0 0x205870b0=0x0 0x205870b4=0x0 0x205870b8=0x0 0x205870bc=0x0 0x205870c0=0x0 0x205870c8=0x0 0x205870dc=0x0 0x205870e0=0x0 0x205870e4=0x0 0x205870f8=0x0 0x2058710c=0x0 0x20587110=0x0 0x20587138=0x0 0x2058714c=0x0 0x2058715c=0x8 0x20587180=0x102 0x20587184=0x103 0x20587188=0x105 0x20587190=0x17 0x205871b4=0x0 0x2070105c=0x0 0x20710030=0x0 0x2071004c=0x0 0x20814004=0x801
esp32s31: 4 peripheral registers whose model refused an access (dropped; last value written): 0x2010f024x1(last write 0x8) 0x20581048x4(last write 0x400000) 0x20581064x4(last write 0x0) 0x20587118x1(last write 0x62f)
```

The first line lists registers that no model covers: esp32sim keeps what the program
writes to them and reads it back, like memory, so code that only configures them runs
on. The second lists four registers whose model refused the write: two belong to a
watchdog that `esp_hal::init` turns off, the other two to clocks and timers the program
never uses (Chapter 7 decodes all four). The program depends on none of them, so the run
is correct, but the lines are there so that you know. When a program misbehaves in the
emulator, this report is the first place to look, and Chapter 7 shows how to follow such
a lead with `--log-periph` and `--debug`.

## The same firmware in a browser

esp32sim also runs in a browser tab, compiled to WebAssembly, at
<https://mikroverk.github.io/esp32sim/>. Nothing is uploaded: the page reads the files
you choose from your disk and runs the chip in your browser. That makes it a good way
to show your firmware to someone who has nothing installed.

The page takes the three images separately, as an ESP-IDF build writes them, not
one merged image. espflash writes either the merged image or the application alone, so
`fw.py` has one more action, `parts`, which cuts the merged image into the three files.
It reads the length of the bootloader and the application from their image headers
rather than guessing where the padding starts:

```sh
tools/fw.py s3 parts -p ch01-hello --bin ch01_hello
```

It writes `bootloader.bin`, `partition-table.bin` and `app.bin` into a folder next to
the merged image, `code/firmware/target/esp-1.100/images/ch01_hello-s3/` for the S3
(`target/stable/` for the S31). Then:

1. Open the page and press *Configure a machine*.
2. Choose the board: `none` for a bare S3, `esp32s31` for a bare S31. Set the flash to
   4 MB.
3. Leave *ROM ELF* empty, so the page uses its own copy of the chip's ROM, and choose
   the three files.
4. Boot. The page opens with its UART0 tab, which shows the ROM and the bootloader;
   switch to the USB tab for the program's lines, on both chips, for the reason the
   previous section gave.

The page runs in real time rather than as fast as it can, so the three steps come
half a second apart on your screen too.

> [!NOTE]
> **Emulator:** The book's checks ran the three files through the page's own
> WebAssembly module under Node.js (esp32sim's `tools/wasm-test.mjs`, at the release
> the book pins), on both chips, to the line `ch01_hello: done`. The public page is
> rebuilt from esp32sim's `main` on every change, so it may be newer than the release
> the book pins; if something differs, the command line is the reference.

## Putting it together: `ch01_hello` on two chips

You now have the whole path: source, ELF, flash image, ROM, bootloader, application.
Run it on both chips:

```sh
tools/fw.py s3  run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
tools/fw.py s31 run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
```

The program's own lines are the same on both, except for the chip's name. The book
keeps them as *golden files*, one per chip, which record what a correct run prints.
This is the S31's:

```text
Hello from the esp32s31!
step 1 at 500 ms
step 2 at 1000 ms
step 3 at 1500 ms
ch01_hello: done
```

`tools/run_examples.py` builds every program of the book for each chip it names,
boots it in esp32sim and checks that those lines appear in order. The first line of
`ch01_hello.rs`, which the book's listings leave out, is its instruction for this
program:

```rust
// harness: emulate exit-on="ch01_hello: done" max-seconds=5
```

Run it whenever you change something; it reports `PASS` or `FAIL` per program and
chip. Chapter 10 builds the same check into Rust tests, with esp32sim as a library.

## On a board

Nothing in this book needs a board, but every program in it runs on one, and you can
start with this one. If you have an ESP32-S3 board, one command builds the program,
flashes it with the layout the emulator booted, and opens espflash's monitor:

```sh
tools/fw.py s3 flash -p ch01-hello --bin ch01_hello
```

Appendix I lists the same command for every program of the book, with what each one
needs on a board. Here is what fw.py does, by hand:

```sh
. ~/export-esp-1.100.sh             # or ~/export-esp.sh, espup's default name
cd code/firmware
cargo +esp-1.100 build --release -p ch01-hello --bin ch01_hello \
    --target xtensa-esp32s3-none-elf -Zbuild-std=core,alloc --features s3
espflash flash --monitor --chip esp32s3 \
    target/xtensa-esp32s3-none-elf/release/ch01_hello
```

`espflash flash` writes the same three images the merged file contains, at the same
offsets, and `--monitor` shows the serial port afterwards. Which port the program's
lines arrive on depends on the board. On a board with one USB connector wired to the
chip's own USB port, they arrive there; on a board whose connector goes to a
USB-to-serial chip, they arrive over UART0. Boards with two connectors have one of
each, and esp-println's `auto` mode prints on the USB port only if a computer is
connected to it.

Two things are worth checking against the emulator. First, the boot log: your board's
flash is probably larger than 4 MiB and its chip revision may not be `v0.2`, but the
sequence should be the same. Second, the program's own lines, which should match the
emulator's.

If you have an ESP32-S31 board, such as Espressif's ESP-Mosaico, the same steps work
with the stable toolchain, `--target riscv32imafc-unknown-none-elf`, `--features s31`
and `--chip esp32s31`, or with `tools/fw.py s31 flash`.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), `ch01_hello`
> printed the same five lines as in esp32sim, timestamps included. The boot log showed
> what the paragraph above predicts: the same sequence, the same segments at the same
> addresses and sizes as in this chapter's emulated boot, chip revision v0.2 as in the
> emulator, and a reset cause of `USB_UART_CHIP_RESET` from espflash's reset through the
> chip's USB port. espflash found 8 MB of flash; the bootloader still reported 4MB, the
> size in the header of the merged image the board was given (Appendix I). In earlier
> runs, on 15 and 16 December 2026, the images that `esp-1.99` and `esp-1.100` built
> from esp-hal 1.2.3 printed nothing at all: the RTC watchdog reset the chip every nine
> seconds, the board's side of the fault esp32sim showed (Chapter 26).

## Common pitfalls

- **Building without a chip.** `cargo build` in the workspace builds for your
  computer, without a chip feature, and stops at the `compile_error!`. Build through
  `tools/fw.py`, or pass `--target` and `--features` yourself.
- **The Xtensa linker is missing.** A build for the S3 that fails at the linking step
  with "linker `xtensa-esp32s3-elf-gcc` not found" means the shell has not loaded
  `espup`'s environment. Run `. ~/export-esp-1.100.sh` (or `. ~/export-esp.sh`, if
  espup wrote its default file).
- **The wrong toolchain for the S3.** `cargo +esp` uses whatever `espup` installed
  last. With a fork older than `esp-1.100`, Cargo refuses to build, because esp-hal
  1.3.0 requires Rust 1.100. Name the version, as `tools/fw.py` does.
- **A run that never ends.** Without `--exit-on` or `--max-seconds`, esp32sim runs your
  firmware's final `loop` forever. Always give a limit.
- **An empty console.** The program printed on the other console. Try `--console all`
  before suspecting the firmware.
- **The wrong image for the flag.** `--flash-image` takes the merged file;
  `--bootloader`, `--ptable` and `--app` take the three parts. Mixing them up stops
  the boot with `not an ESP image (magic 0xE9 missing)`.

## Summary

- Firmware owns the chip from reset: no operating system, no `std`, an entry point that
  never returns, and peripherals that are registers at fixed addresses.
- The book uses the bare-metal half of esp-rs: esp-hal for drivers, esp-rtos and
  Embassy for concurrency, esp-radio for the radio, all `no_std`. The other half puts
  `std` on top of ESP-IDF.
- The ESP32-S3 has Xtensa cores and needs Espressif's toolchain (`esp-1.100` in this
  book) with `-Zbuild-std`; the ESP32-S31 has RISC-V cores and builds with stable
  Rust. One workspace serves both, with the chip as a Cargo feature, and `tools/fw.py`
  picks the toolchain.
- esp32sim boots the chip's mask ROM, the real bootloader and your unmodified image,
  models boards around the chip, keeps the chip's time, repeats every run exactly, and
  reports what it does not model.
- A build becomes a flash image with `espflash save-image --merge`: bootloader,
  partition table and application at their offsets. The boot log shows each stage
  taking over, and which of your segments are copied to RAM or mapped from flash.
- The same three images run in esp32sim's browser page, which `fw.py parts` prepares.

## Exercises

1. **Count differently.** Change `ch01_hello` to count five steps of 200 ms. Before you
   run it, predict the emulated time at which `--exit-on` will match on each chip, then
   check your prediction against the `[emu]` line. Finally, update the golden files
   with `tools/run_examples.py --only ch01 --bless` and look at the difference with
   `git diff`.
   *Hint:* the program starts counting about 6 ms after power-on on the S3 and about
   4 ms on the S31; the `[emu]` line of this chapter's runs tells you.

2. **The other console.** Run the S31 program with `--console uart0` instead of
   `--console usb`. Which lines appear, and which do not? Explain the difference using
   what esp-println's `auto` mode checks.
   *Hint:* the ROM and the bootloader do not use esp-println.

3. **Debug and release.** Build the program without `--release`
   (`tools/fw.py s31 image -p ch01-hello --bin ch01_hello --debug`) and compare the
   application size espflash reports with the release build's. Then look at the
   workspace's `[profile.dev]` and explain why the difference is smaller than you might
   expect.
   *Hint:* both profiles optimize for size; what does a debug build still keep?

4. **Read the segments.** Cut the S31's image with `tools/fw.py s31 parts` and boot the
   three files with `--bootloader`, `--ptable` and `--app` instead of
   `--flash-image`. Then find, in the S31's boot log, which segments are mapped and
   which are loaded, and at which addresses. Where does the S31 run its code from?
   *Hint:* compare each segment's `vaddr` with the addresses of RAM and of mapped
   flash given in this chapter.

5. **Someone else's firmware, your inputs.** Copy the Pocket Synth's script, change the
   times and the buttons, and run the demo again with `--tft-png`. Does the display
   show a different note? Add `--vcd gpio.vcd` and open the file in a waveform viewer
   such as GTKWave or PulseView to see the button presses as pin levels.
   *Hint:* esp32sim's script commands are listed in Appendix E.
