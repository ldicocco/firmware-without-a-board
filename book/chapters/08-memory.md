# Chapter 8 · Memory Without an Operating System

> [!NOTE]
> **Sketch, 7 December 2026.** Part II, first chapter. Builds on Chapter 2 (memory maps,
> the linker script, `.bss` and `.data`, the main stack), Chapter 5 (task pools, `'static`
> arguments) and Chapter 6 (channels with fixed capacities). Chips: S3 yes; S31 yes on the
> Mosaico's in-package PSRAM, to confirm in T2. Boards: any S3 board (PSRAM from
> `--psram-mb`, 2 MiB by default), `mosaico` (16 MiB of PSRAM in package). Crates:
> `esp-alloc` 0.11.0, `static_cell` 2.1.1, `heapless` 0.9.3, `esp-hal` 1.2.3 (`psram`,
> `#[ram]`), `allocator-api2` 0.3 (through esp-alloc). Trials: T1 (a heap on both chips), T2
> (PSRAM on the S31). Plan: Sections 7, 11 (Chapter 8) and decision 6.

On a desktop, memory is something you rarely decide about. The operating system gives
each process a large virtual address space, the allocator asks it for more when it runs
out, and a `Vec` grows until the machine swaps. On a microcontroller you have a few
hundred kilobytes of internal RAM, perhaps some megabytes of slower external PSRAM, no
virtual memory, and no one to ask for more. Every byte has a place decided when the
program is linked or when it starts, and running out is not slow: it is a panic.

That changes the default. In this book, data lives in statics and fixed-capacity
collections unless there is a reason to put it on a heap, and every heap the book creates
comes with a sentence saying why. You have used the static side already: Embassy's task
pools, channels with a capacity in their type, a `StaticCell` here and there. This
chapter explains them properly, and then adds the heap: an allocator in internal RAM, a
second region in PSRAM, and the `alloc` collections and trait objects you know from
desktop Rust.

The chapter's example builds one thing, a history of sensor readings for the Lab
Monitor's charts, three ways, and measures what each costs. A second example moves large
buffers to PSRAM, which is where Chapter 14's framebuffers will live.

**In this chapter you will learn:**
- where stacks, statics, task pools and the heap live on the S3 and the S31, and what
  each costs
- how `static_cell` gives you `'static` values without `unsafe`, and how `heapless`
  collections work with a capacity in their type
- how to place code and data in RAM or keep it in flash with `#[ram]` and its options
- how to add a heap with `esp_alloc::heap_allocator!` and a PSRAM region with
  `psram_allocator!`, and read `HEAP.stats()`
- how fragmentation and failed allocations behave, and how to handle them
- what DMA-capable memory is, and why PSRAM is slower and sits behind a cache

## Where memory goes

Plan:
- A recap of Chapter 2's maps, with sizes: internal SRAM, the main stack, `.data`,
  `.bss`, and flash through the cache. The S31's HP SRAM at `0x2f00_0000` and PSRAM at
  `0x5000_0000`; the S3's octal PSRAM mapped from `0x3c00_0000` (esp-hal's metadata,
  `psram_extmem_origin`).
- Task pools: since embassy-executor 0.8 each task's future lives in a static pool, so a
  large future (a big local buffer held across an `await`) shows up in `.bss`. How to
  find the largest ones in the ELF (check the tool for both toolchains).
- Stack overflow: what happens when the main stack runs into `.bss` (check esp-hal 1.2.3's
  stack guard options), and how to size it.

## Static allocation

Plan:
- `static_cell::StaticCell::init` (and `init_with`, `uninit`) returns `&'static mut T`
  once, and panics on a second call; `ConstStaticCell::take` for values known at compile
  time. Why this replaces `static mut` and `unsafe`. The `make_static!` macro needs the
  crate's `nightly` feature, so the book does not use it.
- `heapless` 0.9.3: `Vec<T, N>`, `String<N>`, `Deque<T, N>`, `HistoryBuf<T, N>` (the
  ring buffer the Lab Monitor's history needs), and `spsc::Queue` for a single producer
  and consumer. `push` returns the value back in an `Err` when full: the capacity is a
  decision your code makes visible.
- `const` buffers and tables in flash: a `const` or immutable `static` stays in `.rodata`,
  read through the flash cache.

## Placing code and data with `#[ram]`

Plan:
- `#[esp_hal::ram]` on a function puts it in internal RAM, for code that must run while
  flash is busy or must be fast (interrupt handlers).
- On statics: `#[ram(unstable(rtc_fast))]` (RTC fast memory), `persistent` (kept across
  resets, used by Chapter 23's crash record), `zeroed`, and `reclaimed` (the RAM the
  ESP-IDF bootloader used, free once the application runs). The `unstable` options need
  esp-hal's `unstable` feature, which the book enables.
- **Emulator:** whether `persistent` contents survive a reset in esp32sim is Chapter 23's
  question (T8); here it only appears.

## A heap with esp-alloc

Draft: A heap is a region of memory and an allocator that hands out pieces of it. On a
desktop the region grows; here you give it a fixed size when the program starts.
`esp_alloc::heap_allocator!(size: 32 * 1024)` reserves 32 KiB in internal RAM as a
`static` and adds it to esp-alloc's global allocator, `esp_alloc::HEAP`. From then on,
`extern crate alloc` gives you `Box`, `Vec`, `String`, `Rc` and `Box<dyn Trait>` as on a
desktop. Trial T1 did exactly this on both chips: a 32 KiB heap, a `Vec` of 1000 `u32`
values, and `HEAP.stats()` printed through its `Display` implementation.

Plan:
- The macro's form `heap_allocator!(#[ram(reclaimed)] size: N)` puts the heap in the
  bootloader's reclaimed RAM, which is otherwise unused.
- Statistics: `HEAP.stats()` (`HeapStats`: size, current usage, per-region stats; with
  the `internal-heap-stats` feature also the peak and the totals), `HEAP.used()`,
  `HEAP.free()`.
- The algorithm: esp-alloc 0.11 offers LLFF (the default, a linked-list first fit) and
  TLSF (bounded time, more overhead), chosen through esp-config
  (`ESP_ALLOC_CONFIG_HEAP_ALGORITHM`, check the name).
- Why the book allocates where it does (plan, Section 7's table): esp-radio needs a
  heap, LVGL's widget tree is dynamic, framebuffers are too large for internal RAM,
  `serde_json` is compared with `serde-json-core`. Drivers, channels and tasks never
  allocate.

## Fragmentation and failed allocation

Plan:
- A demonstration: allocate and free buffers of mixed sizes until a request fails while
  `free()` still reports enough bytes in total. Show the stats before and after.
- What a failed allocation does: Rust's default `handle_alloc_error` aborts, which on the
  chip means a panic and a reset. `Vec::try_reserve` and friends report failure instead,
  for the places where running out is an expected condition.
- Strategies: allocate at start-up and keep, pools of fixed-size blocks, separate
  regions for separate lifetimes.

## PSRAM

Plan:
- The S3's PSRAM on a module (octal on the WROOM-2 parts), `--psram-mb` in the emulator
  (default 2 MiB; 8 on `stopwatch`). The Mosaico's 16 MiB in package (**S31**).
- `esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram)` initializes PSRAM
  through esp-hal and adds it as a region with `MemoryCapability::External`.
- Choosing per allocation: `ExternalMemory` and `InternalMemory` implement
  `allocator_api2`'s `Allocator`, so `Vec::new_in(esp_alloc::ExternalMemory)` puts one
  buffer in PSRAM while the global allocator prefers internal RAM (check the order in
  which `EspHeap` tries regions).
- A hazard esp-alloc documents: on the S3, atomic instructions do not work correctly on
  PSRAM, so nothing containing an atomic may be allocated there (`Arc`, channels).
- PSRAM sits behind the cache: sequential access is fast, random access misses.
- **Emulator:** esp32sim models PSRAM and the cache functionally, without cache-line
  timing. Emulated time therefore shows PSRAM as fast as internal RAM. The S3 build has
  provisional `--approximate-cache` and `--approximate-memory` flags (in the CLI's source,
  not in `docs/cli.md`, and not calibrated against silicon); the chapter measures on a
  board or says plainly that the emulator cannot.

## DMA-capable memory

Plan:
- DMA engines reach only some memory: internal SRAM, and on the S3 also PSRAM (esp-hal's
  `dma_can_access_psram`), with alignment rules. esp-alloc offers
  `DmaCompatibleInternalMemory` and `DmaCompatibleExternalMemory` allocators.
- A preview of Chapter 11's DMA buffers and Chapter 14's framebuffers.

## The examples

Plan:
- `ch08_static_vs_heap` (S3, S31): one history of readings built three ways: a
  `heapless::HistoryBuf` in a static, a `Vec` on the internal heap, and a
  `Box<[T]>` sized at start-up from configuration. For each: where it lives, its `.bss`
  or heap cost (from the ELF and from `HEAP.stats()`), and what happens when it is full.
- `ch08_psram` (S3 with `--psram-mb`, S31 on `mosaico`): large buffers in PSRAM, among
  them one the size of a 480 × 480 RGB565 frame (450 KiB), filled and checked; heap
  statistics per region; timing only with the caveat above.

## The Lab Monitor

Plan: the history buffer that Chapter 17's charts draw, and the Lab Monitor's memory
budget as a table: internal RAM for stacks, tasks and drivers; the heap for the radio and
LVGL; PSRAM for framebuffers.

## On a board

Plan: check the module's PSRAM size and type and match `--psram-mb` to it. Measure
sequential and random PSRAM access against internal RAM; this is the measurement the
emulator cannot make.

> [!IMPORTANT]
> **Open questions.** T2: does esp-hal 1.2.3's `Psram::new` run on the emulated S31 with
> the Mosaico's PSRAM, and at which address does `raw_parts` put it? Check the
> esp-config name of esp-alloc's heap algorithm, the order in which `EspHeap` picks
> regions, and esp-hal 1.2.3's stack-guard options. Find a
> way to list task pool sizes from the ELF on both toolchains. Decide whether to show the
> provisional `--approximate-*` flags at all; if so, label every number from them as
> uncalibrated. Never quote T1's `HEAP.stats()` output without rerunning it.
