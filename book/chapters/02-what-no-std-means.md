# Chapter 2 · What `no_std` Really Means

> [!NOTE]
> **Sketch, 7 December 2026.** Part I, Chapter 2; builds on Chapter 1. Chips: S3 yes,
> S31 yes (T1). Board: none. Crates: `esp-hal` 1.2.3 (its linker scripts and runtime,
> with `xtensa-lx-rt` 0.23.0 and `esp-riscv-rt` 0.15.0 under it), `esp-bootloader-esp-idf`
> 0.6.0, `esp-backtrace` 0.20.0, `esp-println` 0.18.0. Trials: T1 (done); the two
> programs are not written yet. Plan: Sections 7 (item 1), 11 and 12, Appendix B.

`ch01_hello` began with two lines most Rust programs never need: `#![no_std]` and
`#![no_main]`. They are a promise and a request. The promise is that the program uses
nothing from Rust's standard library that needs an operating system: no files, no
threads, no sockets, no heap unless one is provided. The request is that the compiler
not generate the usual `main` and its start-up code, because something else will decide
where execution begins.

That something else is the subject of this chapter. Between the moment the chip leaves
reset and the moment your `main` runs, three programs take turns: the mask ROM burned
into the chip, ESP-IDF's second-stage bootloader in flash, and the start-up code that
esp-hal links into your image. Each needs the one before it to have left memory in a
known state, and each reads a format the previous one wrote: an image header, a
partition table, an application descriptor, a list of segments with load addresses.

You will follow that chain on both chips in the emulator, read their memory maps side by
side, and see where the linker put your code, your statics and your stack.

**In this chapter you will learn:**
- what `core`, `alloc` and `std` each provide, and what `#![no_std]` gives up
- what `#![no_main]` and `#[esp_hal::main]` do instead of `fn main`
- why a `no_std` program must have a panic handler, and what `esp-backtrace` prints
- the boot chain: mask ROM, second-stage bootloader, app descriptor, image and partitions
- the memory maps of the S3 and the S31, and what the linker script places where
- how `.data`, `.bss` and the main stack are set up before `main`
- how to watch the boot in esp32sim with `--elf` and `--trace-fn`

## `core`, `alloc` and `std`

`std` is three layers. `core` needs nothing at all: integers, slices, `Option`,
`Result`, iterators, traits, formatting, atomics. `alloc` adds the types that need a
heap (`Box`, `Vec`, `String`, `Rc`) and works once someone provides a global allocator.
`std` adds what an operating system provides: files, threads, the OS clock, networking,
and the process's `main`. A `no_std` crate links `core` always, `alloc` when it asks
for it (Chapter 8), and never `std`.

Plan:
- What the reader loses and what replaces it in this book: `println!` (esp-println),
  `std::time` (`esp_hal::time`, later `embassy-time`), threads (interrupts, then tasks),
  `Mutex` (`critical_section`, later `embassy-sync`), `HashMap` (`heapless`).
- Why the S3 needs `-Zbuild-std=core,alloc` and the S31 does not: a precompiled
  `core` exists for the RISC-V target but not for the Xtensa one (check the wording).

## `#![no_main]` and the entry macro

Plan:
- `#[esp_hal::main]` marks `fn main() -> !` as the entry esp-hal's runtime calls after
  start-up; `!` because there is nothing to return to. The chip as a feature, again.
- `esp_hal::init` as the first statement: clocks (`CpuClock::max()`), the RTC and
  timer-group watchdogs disabled, and the `Peripherals` it returns (Chapter 3).

## The panic handler

Plan:
- `core` needs exactly one `#[panic_handler]` in the final binary; `use esp_backtrace
  as _;` provides it (features `panic-handler` and `println` in the workspace).
- What it prints: the panic message and location, then a backtrace of addresses.
  On RISC-V it walks frame pointers, which is why the workspace passes
  `-C force-frame-pointers` for the S31 (`.cargo/config.toml`).
- Symbolizing addresses with the ELF on the host (check what espflash's monitor and
  esp32sim's `--elf` do with it). No unwinding: a panic halts (check the profile).

## The boot chain

On both chips the first code that runs is the mask ROM, burned into the
silicon at the factory. It reads strapping pins to decide how to boot, initializes just
enough of the flash interface, and copies the second-stage bootloader from flash offset
0 into internal RAM. The bootloader, ESP-IDF's own, reads the partition table at
0x8000, finds the app partition, checks the image, and copies or maps its segments.
Only then does your code run. The emulator prints each stage, as a board's serial port
would (emulated, esp32sim `50efed94`, `ch01_hello` on the S3, built with `esp-1.98`):

```text
ESP-ROM:esp32s3-20210327
rst:0x1 (POWERON),boot:0xf (SPI_FAST_FLASH_BOOT)
I (7) boot: ESP-IDF v6.1-829-g9a97f6c54ec 2nd stage bootloader
I (7) boot:  2 factory          factory app      00 00 00010000 003f0000
I (8) esp_image: segment 0: paddr=00010020 vaddr=3c000020 size=01b18h (  6936) map
I (8) esp_image: segment 1: paddr=00011b40 vaddr=3fc89a5c size=0085ch (  2140) load
I (9) esp_image: segment 2: paddr=000123a4 vaddr=40378000 size=01a5ch (  6748) load
I (9) esp_image: segment 3: paddr=00013e08 vaddr=00000000 size=0c210h ( 49680)
I (13) esp_image: segment 4: paddr=00020020 vaddr=42010020 size=05580h ( 21888) map
I (15) boot: Loaded app from partition at offset 0x10000
```

(Excerpt; the full log also lists the `nvs` and `phy_init` partitions of espflash's
default table.) A `load` segment is copied into RAM; a `map` segment stays in flash and
is mapped into the address space through the cache, so code runs from flash in place
(XIP). Segment 3 has no address at all: it is padding, so that segment 4 starts at a
flash offset equal to its address modulo the MMU page, which the mapping requires. In
this tiny program the padding is 49,680 bytes, more than half of the 87 KiB S3 image,
and most of the difference from the S31's 45 KiB image, whose segments happen to line
up without it.

Plan:
- The app descriptor: `esp_app_desc!()` places a structure the bootloader checks (magic
  word, version, chip revisions; check fields and placement in the 0.6.0 source).
- The image format as `save-image` writes it: header, segments with address and length,
  checksum and hash (check). The partition table: espflash's default (`nvs`,
  `phy_init`, `factory` at 0x10000); the book's own comes in Chapter 21.
- The S31's log (`ESP-ROM:esp32s31-20251218`): two `map` segments at `0x4000_0020` and
  `0x4000_29c8`, two `load` at `0x2f00_0000` and `0x2f00_0018`.

## Two memory maps

| Region | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Internal SRAM for code | IRAM from `0x4037_8000` (after a 32 KiB cache reserve) | one HP SRAM, `0x2f00_0000`–`0x2f08_0000`, code and data |
| Internal SRAM for data | DRAM `0x3fc8_8000`–`0x3fcd_b700`, the same memory as IRAM | (same HP SRAM) |
| Free after the bootloader | `0x3fcd_b700`–`0x3fce_d710` (`dram2_seg`) | `0x2f06_cfb0`–`0x2f07_cfb0` (`dram2_seg`) |
| Flash, mapped (XIP) | code at `0x4200_0020`, read-only data at `0x3c00_0020` | `0x4000_0020`, code and read-only data |
| PSRAM | octal PSRAM through the MMU (check the address; Chapter 8) | `0x5000_0000`–`0x5400_0000` |

Sources: esp-hal 1.2.3's `ld/esp32s3/memory.x` and `ld/esp32s31/memory.x`, and
esp32sim's `docs/esp32s31.md` for the S31's windows. Both chips also have low-power RAM
that survives deep sleep (Chapter 23).

Plan:
- The S3's Harvard split: one physical SRAM seen at two addresses, through the
  instruction bus (`0x403x_xxxx`) and the data bus (`0x3fcx_xxxx`). The boot log shows
  it: IRAM code at `0x4037_8000` is `0x1a5c` bytes long, and `.data` starts at
  `0x3fc8_9a5c`, exactly `0x1a5c` past `0x3fc8_8000`, because esp-hal's linker script
  reserves in DRAM the bytes IRAM uses.
- The S31's flat map: code and data in one SRAM window, flash in one window.
- How the MMU maps flash pages, and why `paddr % page == vaddr % page`. esp-hal's
  linker scripts speak of 64 KiB pages on both chips; the plan's Section 5.2 says
  32 KiB for the S31 (check).

## What the linker places where

Plan:
- `memory.x` defines regions; `linkall.x` aliases them (`ROTEXT`, `RWDATA`...); the
  shared section scripts place `.text` in flash, `.rodata` in flash, `.rwtext` (code
  that must run from RAM, `#[ram]` in Chapter 8) in IRAM, `.data` and `.bss` in DRAM,
  and the stack last.
- `.data` arrives in RAM as a `load` segment: the bootloader copies it, so the app's
  start-up code does not (check, and compare with Cortex-M's reset handler).
- `.bss` is zeroed by the runtime (`xtensa-lx-rt` and `esp-riscv-rt`, through esp-hal).
- The main stack is whatever is left of the data region after the statics, growing
  down from `_stack_start` to `_stack_end`. In `ch01_hello`'s ELFs that is
  `0x3fcd_b700` down to `0x3fc8_a318` on the S3, about 325 KiB, and `0x2f06_cfb0` down
  to `0x2f00_1b38` on the S31, about 429 KiB (from the T1 ELFs' symbols). Every static
  you add takes from the stack.
- esp-hal's guards: a build fails if the main stack is under 8 KiB
  (`ESP_HAL_CONFIG_ENSURE_MAIN_STACK_MINIMUM`), and a stack guard word near its end is
  watched by a data watchpoint (`stack-guard-monitoring`; check what fires in esp32sim).

## Watching the boot in the emulator

Plan:
- `--elf` gives esp32sim the app's symbols, so its reports name functions (Chapter 1's
  final PC was `Delay::delay_millis+0x127`). Both the bootloader's and the app's ELF can
  be given (the flag repeats).
- `--trace-fn PREFIX` logs every call to matching functions with arguments and caller:
  follow esp-hal's start-up into `main` (check which names are worth tracing).
- `--peek ADDR,N` dumps memory at exit: read a static where the map says it is. Not
  shown: cache timing and flash wait states.

> [!NOTE]
> **S31:** the bootloader runs from the same SRAM the app later uses; the boot log shows
> it loading itself between `0x2f06_a2b0` and `0x2f07_55d0`. Its loader code starts at
> `0x2f06_cfb0`, so esp-hal ends the app's main RAM region there and leaves the 64 KiB
> above it (`dram2_seg`) for use after start-up.

## The example

- `ch02_memory_map` (S3, S31): prints the addresses of a `static`, a `static mut`
  behind a safe accessor (check the idiom), a `const` in flash, a local on the stack, a
  function, and the linker symbols `_stack_start` and `_stack_end`, then names the
  region each falls in. The same program shows two different maps.
- `ch02_panic` (S3, S31): panics a few calls deep, so the backtrace has several frames.

## The Lab Monitor

None. The memory budget of Chapter 8 starts from this chapter's map.

## On a board

Plan: the boot log is the same on a serial monitor (`espflash monitor`). Strapping pins
decide the boot mode (`boot:0xf` on the emulated S3); holding the Boot key at reset
selects download mode instead. Check a board's strapping pins before you wire to them.

> [!IMPORTANT]
> **Open questions.** (1) Write both programs and check their output on both chips; the
> addresses above come from `ch01_hello` and will differ. (2) Check how `.data` gets to
> RAM on each chip (bootloader `load` segment or runtime copy) and who zeroes `.bss`.
> (3) The MMU page size on the S31 (64 KiB in esp-hal's comments, 32 KiB in the plan).
> (4) The S3's PSRAM address window in esp-hal 1.2.3. (5) What esp-backtrace prints on
> each chip, and whether esp32sim or espflash symbolizes it; if neither does in the
> emulator, show `addr2line` on the host. (6) What the stack guard does in esp32sim when
> the stack overflows: try it, it may become an exercise. (7) The app descriptor's
> fields. Risk: low; everything here already runs.
