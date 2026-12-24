# Chapter 2 · What `no_std` Really Means

`ch01_hello` began with two lines most Rust programs never need: `#![no_std]` and
`#![no_main]`. They are a promise and a request. The promise is that the program uses
nothing from Rust's standard library that needs an operating system: no files, no
threads, no sockets, no heap unless one is provided. The request is that the compiler
not generate the usual `main` and its start-up code, because something else will decide
where execution begins.

That something else is the subject of this chapter. Between reset and your `main`,
three programs take turns: the mask ROM, ESP-IDF's second-stage bootloader in flash,
and the start-up code that esp-hal links into your image. Each relies on the one
before it to leave memory in a known state, and each reads formats written for it: a
partition table, an image header, an application descriptor. Chapter 1 watched that
chain through its log. This chapter opens it up.

You will follow the chain on both chips in the emulator, read their memory maps side by
side, see where the linker put your code, your statics and your stack, and find out
what the 85 exceptions in `ch01_hello`'s S3 run were. Along the way you will make a
program panic on purpose and turn its backtrace into function names.

**In this chapter you will learn:**

- what `core`, `alloc` and `std` each provide, and what `#![no_std]` gives up
- what `#![no_main]` and `#[esp_hal::main]` do instead of `fn main`
- why a `no_std` program must have a panic handler, what `esp-backtrace` prints, and
  how to symbolize a backtrace
- the flash layout, the image format and the application descriptor the boot chain
  reads
- the memory maps of the S3 and the S31, and what the linker script places where
- how `.data`, `.bss` and the main stack are set up before `main`
- how to watch the boot in esp32sim with `--elf`, `--trace-fn`, `--break` and `--peek`

## `core`, `alloc` and `std`

Rust's standard library is three libraries stacked on each other, and `#![no_std]`
removes only the top one.

**`core`** needs nothing from its environment: no allocator, no operating system, not
even a particular CPU. It holds the language's own types and traits: integers and
floats, slices and `str`, `Option` and `Result`, iterators, `Clone`, `Display` and the
other traits, formatting with `write!`, atomics, `Cell` and `RefCell`, and
`core::ptr`. Every crate links it, `no_std` or not.

**`alloc`** adds the types that need a heap: `Box`, `Vec`, `String`, `Rc`, `Arc`,
`BTreeMap`. It does not bring a heap; it needs someone to register a global allocator,
and on a microcontroller that someone is you. Chapter 8 does it with `esp-alloc`, and
says when it is worth it.

**`std`** adds what an operating system provides: files, threads, sockets, the
process's environment and exit code, the OS clock, `HashMap` with its randomly seeded
hasher, and `println!` to a terminal. A `no_std` crate never links it.

So `#![no_std]` costs less than it sounds. Most of the Rust you write daily comes from
`core`, and what goes away has a replacement in this book:

| `std` | In this book's firmware | Where |
| --- | --- | --- |
| `println!` to a terminal | `esp_println::println!` to the chip's console | Chapter 1 |
| `std::time::Instant` | `esp_hal::time::Instant`, then `embassy_time` | Chapters 1, 5 |
| threads | interrupts, then async tasks | Chapters 4, 5 |
| `std::sync::Mutex` | critical sections, `embassy-sync`'s mutexes and channels | Chapters 4, 6 |
| `Vec`, `String`, `HashMap` | `heapless` collections with a fixed capacity | Chapter 8 |
| a heap that is just there | `esp-alloc`, where it pays | Chapter 8 |

One habit from desktop Rust needs adjusting. A global variable that changes, a
`static mut`, was always `unsafe` to touch, and Rust 2024, the edition the book's
workspace uses, turns a reference to one into a compile error:

```rust
static mut COUNT: u32 = 0;

let r = unsafe { &COUNT };
// error: creating a shared reference to mutable static
//   = note: `#[deny(static_mut_refs)]` (part of `#[deny(rust_2024_compatibility)]`) on by default
```

On a chip with interrupts the danger is real: an interrupt can change the value
between two reads. Use a `static` of a type that is safe to share instead, an atomic
such as `AtomicU32` (as this chapter's program does) or a value behind a mutex
(Chapter 4).

Chapter 1 showed the other cost of leaving `std` behind on the S3: Rust's releases ship
no precompiled `core` for the Xtensa target, so Cargo builds `core` and `alloc` from
source (`-Zbuild-std=core,alloc`). The S31's RISC-V target comes with them precompiled.

## `#![no_main]` and the entry macro

A desktop program does not start at your `main` either. The operating system jumps to
`_start` in the C runtime, which calls a function the Rust compiler generates, which
sets up panics and the arguments and then calls your `main`. When `main` returns, the
chain hands its result back to the operating system as an exit code.

On the chip there is no C runtime, no arguments and nobody to return to.
`#![no_main]` tells the compiler not to generate its part of that chain: it does not
look for a `fn main` in the usual sense and does not emit its own entry point. Instead,
three pieces work together:

1. **The start-up code** of a runtime crate: `xtensa-lx-rt` on the S3, `riscv-rt`
   (through `esp-riscv-rt`) on the S31. esp-hal depends on the right one for the chip.
   It contains the instructions the bootloader jumps to, and at the end it calls a
   function named `main` with the C calling convention.
2. **The linker script**, which names that first instruction as the program's entry
   point: `ENTRY(_esp_bootloader_entry)`, a symbol that esp-bootloader-esp-idf's
   scripts make an alias of `Reset` on the S3 and of `_start` on the S31. The entry
   address ends up in the image's header, where the bootloader reads it.
3. **`#[esp_hal::main]`**, which turns your function into that `main`.

For a function like `ch01_hello`'s, the macro hands it to the runtime's own entry macro
(`xtensa_lx_rt::entry` or `riscv_rt::entry`). That macro checks the signature, renames
your function, and adds a small exported function that the start-up code can find by
name. On the S3 the result has roughly this shape:

```rust
// Illustrative: the shape of what the entry macro generates.
#[unsafe(export_name = "main")]
pub unsafe extern "C" fn __xtensa_lx_rt_main_trampoline() {
    __xtensa_lx_rt_main()
}

#[inline(always)]
fn __xtensa_lx_rt_main() -> ! {
    // ...your function's body...
}
```

You will meet the name `__xtensa_lx_rt_main` again in a backtrace later in this
chapter. The signature check is strict: the function must return `!` (and, on the S3,
take no arguments). Leave out the `-> !` and the build stops:

```text
error: `#[entry]` function must have signature `[unsafe] fn([arg0: usize, ...]) -> !`
```

(that is the S31's wording; the S3's is similar). The `!` is not decoration. Returning
from `main` would return into the start-up code, which has nothing to do next.

`#[esp_hal::main]` also accepts an `async fn main(spawner: Spawner)`, which it wraps in
an Embassy executor. That is Chapter 5's business.

> [!NOTE]
> **Changed in esp-hal 1.x:** Code for esp-hal 0.x marks its entry with `#[entry]`,
> imported from esp-hal or from the runtime crates. In esp-hal 1.x the attribute is
> `#[esp_hal::main]` on both architectures, and the runtime crates are esp-hal's
> dependencies, not yours.

### What `esp_hal::init` does

Every program in the book calls `esp_hal::init` first. It is ordinary code that runs
after the start-up code, and esp-hal 1.3.0's `src/lib.rs` shows what it does. These are
the steps that matter in this book, in order:

- checks the chip's revision against the oldest esp-hal supports;
- checks that the stack pointer lies inside the main stack;
- arms a hardware watchpoint on the *stack guard*, a word near the end of the stack
  (both come back later in this chapter);
- takes the `Peripherals` singleton and sets the clocks as the `Config` asks;
- turns off the RTC and timer-group watchdogs, so a long-running program is not reset;
- starts the time driver behind `Instant` and binds a default handler for GPIO
  interrupts;
- on a chip with two cores, installs the handler through which one core asks the other
  to run a function (Chapter 22).

## The panic handler

Rust code panics on an index out of bounds, a division by zero, an `unwrap` of `None`
or an `expect` of an `Err`. In `std`, the panic machinery prints a message to standard
error and unwinds the thread. `core` cannot do either on its own: it knows neither where
to print nor how to stop. So it requires every `no_std` program to provide exactly one
function marked `#[panic_handler]`, which receives the panic's information and never
returns. Without one, the build fails at the last step:

```text
error: `#[panic_handler]` function required, but not found
```

`use esp_backtrace as _;` provides it. The workspace turns on esp-backtrace's
`panic-handler` and `println` features, so its handler prints the panic's message and
location and a backtrace with esp-println, on the same console as your program, and
then stops the CPU in a loop with interrupts disabled. Nothing unwinds: both targets
compile panics as aborts (their target specifications say `"panic-strategy": "abort"`),
so destructors do not run, and the handler is the last code your program executes until
the chip is reset. Chapter 23 shows how to reset deliberately and keep a record of the
crash.

### A panic three calls deep

`ch02_panic` computes the mean of the newest readings of a temperature probe, for a
window of four readings, then two, then zero. The last window is empty, and the mean of
nothing divides by zero:

```rust
/// The mean of a window of readings. An empty window divides by zero.
///
/// `#[inline(never)]` keeps each function a call of its own, so that each has a frame
/// on the stack and a line in the backtrace.
#[inline(never)]
fn mean(window: &[i32]) -> i32 {
    let sum: i32 = window.iter().sum();
    sum / i32::try_from(window.len()).expect("a short window")
}

/// The mean of the newest `count` readings.
#[inline(never)]
fn newest_mean(readings: &[i32], count: usize) -> i32 {
    let start = readings.len().saturating_sub(count);
    mean(&readings[start..])
}

/// Prints the smoothed temperature for a window of `count` readings.
#[inline(never)]
fn report(readings: &[i32], count: usize) {
    let tenths = newest_mean(readings, count);
    println!(
        "mean of the newest {count}: {}.{} C",
        tenths / 10,
        tenths % 10
    );
}
```

```rust
#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    println!("ch02_panic on the {}", esp_hal::chip!());

    for count in [4, 2, 0] {
        report(&READINGS, count);
    }

    unreachable!("the window of 0 readings panics");
}
```

`#[inline(never)]` is there for the backtrace: without it, the optimizer folds the three
small functions into `main`, and the backtrace would have one line where you want three.
Run it on the S3:

```sh
tools/fw.py s3 run -p ch02-no-std --bin ch02_panic -- --max-seconds 1
```

After the two good means, the panic handler prints this (emulated, esp32sim 0.5.0, the
S3 image built with `esp-1.100`, as every run in this chapter):

```text
====================== PANIC ======================
panicked at ch02-no-std/src/bin/ch02_panic.rs:33:5:
attempt to divide by zero

Backtrace:

0x42012631
0x42012ca1
0x42010878
0x4201084f
0x42010886
0x42012142
0x40378692
```

(Around the message, the handler also prints terminal escape codes that turn the text
red and back; they are left out here.) The message and the location come from `core`:
the division on line 33. The rest is a list of addresses, and on its own it says
little. You need the program's ELF file to read it.

Note the run's limit. `--exit-on` stops esp32sim as soon as its text appears, and on the
S3, waiting for the panic message cut this backtrace off after six of its seven
addresses. So `ch02_panic` runs for one emulated second instead.

### How the backtrace is made

The handler has no debug information on the chip; it only walks the stack, collecting
the return address each caller left, from the innermost frame outward.

On the S3, every frame stores its caller's return address and stack pointer at a fixed
place just below its own stack pointer, so the handler can hop from frame to frame.
Before it starts, it forces the core to store every register window to the stack
(register windows are explained at the end of this chapter). The top two bits of an
Xtensa return address hold the size of the call, not part of the address; the handler
replaces them with `0x4`, which is right for code in RAM and in flash alike.

On the S31, the walk follows *frame pointers*: register `s0` points at the current
frame, where the function saved its return address and its caller's `s0`. Compilers
leave frame pointers out by default to free a register, so the workspace's
`.cargo/config.toml` passes `-C force-frame-pointers` for the S31's target. Without it,
esp-backtrace prints a hint instead of a backtrace.

On both chips, the handler subtracts a little from each return address (3 bytes on the
S3, 4 on the S31) so that it points at the call instruction itself rather than at the
instruction after it. That makes the line numbers come out right.

### Turning addresses into names

The ELF file in `target/` holds a symbol table and DWARF debug information: for every
address, the function and the source line. The workspace's release profile keeps full
debug information (`debug = 2`), which costs nothing on the chip: espflash copies only
the loadable sections into the image.

The GNU binutils that espup installed for the S3, and that the export script put on
your `PATH`, include `addr2line`. Give it the ELF and the addresses:

```sh
xtensa-esp32s3-elf-addr2line -pfiaCs \
    -e code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch02_panic \
    0x42012631 0x42012ca1 0x42010878 0x4201084f 0x42010886 0x42012142 0x40378692
```

```text
0x42012631: core::panicking::panic_fmt at ch02_panic.2370ff3012fc934d-cgu.0:?
0x42012ca1: core::panicking::panic_const::panic_const_div_by_zero at panicking.rs:175
0x42010878: ch02_panic::mean at ch02_panic.rs:33
0x4201084f: ch02_panic::newest_mean at ch02_panic.rs:40
0x42010886: ch02_panic::report at ch02_panic.rs:46
0x42012142: ch02_panic::__xtensa_lx_rt_main at ch02_panic.rs:63
 (inlined by) main at ch02_panic.rs:56
0x40378692: Reset at ??:?
```

The flags ask for one readable line per address (`-p`), with the function (`-f`),
inlined callers (`-i`), the address (`-a`), demangled names (`-C`) and file names
without their folders (`-s`). Read it from the bottom up and it is the story of the
run: `Reset`, the start-up code, called `main`, the entry macro's trampoline with your
function inlined into it, which called `report`, `newest_mean` and `mean`, which called
`core`'s routine for a division by zero, which called the panic machinery.

The S31's backtrace, from the same program:

```text
0x40004ad8
0x40002dc6
0x40002ddc
0x40002f82
0x40002cdc
0x40002d06
0x40002894
0x40002894
0x40002894
0x40002894
```

For RISC-V, `riscv32-esp-elf-addr2line` does the same job; ESP-IDF's tools install it,
and so does `espup install` with `--esp-riscv-gcc`. The Xtensa `addr2line` read the
S31's ELF correctly too in the book's checks, since DWARF's line tables do not depend
on the instruction set:

```text
0x40004ad8: core::panicking::panic_const::panic_const_div_by_zero at ch02_panic.4fd4ade87d58ca02-cgu.0:?
0x40002dc6: ch02_panic::mean at ch02_panic.rs:33
0x40002ddc: ch02_panic::report at ch02_panic.rs:46
0x40002f82: main at ch02_panic.rs:63
0x40002cdc: esp_hal::soc::start_main at mod.rs:208
 (inlined by) hal_main at mod.rs:185
0x40002d06: _start_rust at lib.rs:705
0x40002894: .Lpcrel_hi69 at ch02_panic.4fd4ade87d58ca02-cgu.0:?
```

Two things differ from the S3, and both are worth knowing before you debug with
backtraces.

**`newest_mean` is missing.** Its last act is to call `mean` and return what `mean`
returns. On RISC-V the compiler turns such a call into a jump (a *tail call*):
`newest_mean`'s frame is gone before `mean` starts, so `mean` returns straight to
`report`. The program is correct; the backtrace has a hole. Xtensa's register windows
make tail calls awkward, so the S3 keeps every frame. When a backtrace skips a function
you are sure was called, a tail call is the usual reason.

**The last address repeats.** `0x40002cdc` is esp-hal's `hal_main`, with its
`start_main` inlined, `0x40002d06` is riscv-rt's `_start_rust`, and `0x40002894` lies
in riscv-rt's `_abs_start`, the first start-up code. That frame does not end the chain
in a way esp-backtrace recognizes, so it repeats the address until it has printed its
limit of ten frames (`ESP_BACKTRACE_CONFIG_BACKTRACE_FRAMES`). Everything below `main`
is start-up code, and you can ignore it.

An address only means something for the exact build it came from. Rebuild with one line
changed and the same address may belong to a different function, so symbolize against
the ELF of the image that panicked.

> [!NOTE]
> **Emulator:** esp32sim symbolizes its own reports with the ELFs `--elf` gives it
> (`fw.py` passes the program's). It does not rewrite the console, so a backtrace
> stays a list of addresses. To look one up without leaving the emulator,
> `--disasm ADDR,N` disassembles N instructions at the end of the run and names the
> function each belongs to, in its mangled form: on the S31, `--disasm 0x40002dc6,1`
> names `_RNvCs6QW7dt6iKuk_10ch02_panic4mean+0x34` in the book's build. Chapter 7 goes
> further with esp32sim's debugging flags.

> [!NOTE]
> **On a board:** `espflash flash --monitor` passes the ELF it just flashed to its
> monitor, and `espflash monitor --elf FILE` does the same for a running board. The
> monitor looks up the addresses it sees in the output and prints the function and the
> source location next to them, so on a board you rarely run `addr2line` yourself.

## The boot chain in detail

Chapter 1 read the boot log: the ROM loads the bootloader, the bootloader reads the
partition table and loads the application, the application prints. Here is what each
stage reads, and where in flash and in memory it finds it.

### The flash layout

The merged image that `fw.py` writes, like the flash of a board that espflash
programmed, has three things at fixed offsets:

| Offset | Content | Who reads it |
| --- | --- | --- |
| `0x0` (S3), `0x2000` (S31) | the second-stage bootloader, an ESP image | the mask ROM |
| `0x8000` | the partition table, up to 3 KiB | the bootloader |
| `0x10000` | the `factory` application, an ESP image | the bootloader |

The ROM has no notion of partitions. It reads the bootloader's image header at its
fixed offset, copies the segments into internal RAM and jumps to the entry address:
that is what its `load:` and `entry` lines report. The bootloader is where the
flexible part starts. It reads the partition table, a list of 32-byte entries, from
`0x8000`. Here is the start of the one espflash writes by default, dumped from the
S3's merged image with `xxd -s 0x8000 -l 112 ch02_memory_map-s3.bin`:

```text
00008000: aa50 0102 0090 0000 0060 0000 6e76 7300  .P.......`..nvs.
00008010: 0000 0000 0000 0000 0000 0000 0000 0000  ................
00008020: aa50 0101 00f0 0000 0010 0000 7068 795f  .P..........phy_
00008030: 696e 6974 0000 0000 0000 0000 0000 0000  init............
00008040: aa50 0000 0000 0100 0000 3f00 6661 6374  .P........?.fact
00008050: 6f72 7900 0000 0000 0000 0000 0000 0000  ory.............
00008060: ebeb ffff ffff ffff ffff ffff ffff ffff  ................
```

Each entry starts with the magic `0x50aa` (little-endian, so `aa50`), then a type and a
subtype, the partition's offset and size, and a 16-byte label. The third entry is the
application: type 0 (app), subtype 0 (factory), offset `0x10000`, size `0x3f0000`. The
entry that starts with `ebeb` is not a partition: it carries an MD5 checksum of the
table, which the bootloader checks. These are the lines the bootloader printed as its
partition table in Chapter 1. Chapter 21 replaces espflash's default table with the
book's own, with room for settings and logs.

### The image format

The application at `0x10000` is an *ESP image*, the format the ROM also expects for the
bootloader. These are its first 48 bytes for the S3:

```text
00010000: e905 0220 3c86 3740 ee00 0000 0900 0000  ... <.7@........
00010010: 0063 0000 0000 0001 2000 003c 801b 0000  .c...... ..<....
00010020: 3254 cdab 0000 0000 0000 0000 0000 0000  2T..............
```

The first 24 bytes are the image header. ESP-IDF defines it as `esp_image_header_t`
(`components/bootloader_support/include/esp_app_format.h`):

| Bytes | Field | Here |
| --- | --- | --- |
| 0 | magic, always `0xe9` | `e9` |
| 1 | number of segments | 5 |
| 2–3 | flash mode, then flash speed and size (4 bits each) | DIO; 40 MHz, 4 MB |
| 4–7 | entry address | `0x4037863c` |
| 12–13 | chip ID | 9, the ESP32-S3 (the S31's image says `0x20`) |
| 15–18 | lowest and highest chip revision the image supports | v0.0 to v0.99 |
| 23 | 1 if a SHA-256 digest follows the image | 1 |

The entry address `0x4037863c` is `Reset`, the first instruction of the S3's start-up
code: the linker script's entry point, copied from the ELF header by espflash. The
S31's header holds `0x40002ac0` in the same place, its `_start`.

After the header come the segments, each an 8-byte header (load address, length) and
its bytes. At `0x10018` is the first segment's header: load address `0x3c000020`,
length `0x1b80`. After the last segment come padding, a one-byte checksum of all the
segment data, and the SHA-256 digest that byte 23 announced. The bootloader verifies
both before it jumps; a flipped bit in flash stops the boot with an error instead of
running damaged code.

The first segment's data begins at `0x10020` with `32 54 cd ab`: `0xabcd5432`, the
magic word of the application descriptor.

### The application descriptor

`esp_bootloader_esp_idf::esp_app_desc!()` creates a 256-byte `static` named
`ESP_APP_DESC` with the layout of ESP-IDF's `esp_app_desc_t`. It holds a magic word, a
secure version for anti-rollback, the application's version and name (from Cargo's
`CARGO_PKG_VERSION` and `CARGO_PKG_NAME`), the build's date and time, an ESP-IDF
version string, the range of eFuse block revisions the image accepts, and the MMU page
size it was linked for. The macro puts it in the section `.flash.appdesc`, and the
linker script places that section first in the read-only data. So the
descriptor always sits at the start of the first segment, `0x20` bytes into the image,
where ESP-IDF's tools and bootloader look for it.

ESP-IDF's bootloader reads the secure version from it, and on chips with a
configurable MMU page size the page size too (`esp_image_format.c` in ESP-IDF 5.5).
Tools read the name and version to tell you what a board runs. espflash refuses to
write an image without one:

```text
Error:   × ESP-IDF App Descriptor (https://docs.espressif.com/projects/esp-idf/en/
  │ stable/esp32/api-reference/system/app_image_format.html#application-
  │ description) missing in your`esp-hal` application.
```

`ch02_memory_map`, later in this chapter, prints where `ESP_APP_DESC` ended up.

### Where each stage runs

The bootloader runs from internal RAM and copies the application into the same RAM, so
the application must not overwrite the bootloader before it has finished. The ROM's log
shows where the bootloader lives. On the S3:

```text
load:0x3fce2820,len:0x13b0
load:0x403c8700,len:0xd74
load:0x403cb700,len:0x2ef8
entry 0x403c88f4
```

and on the S31:

```text
load:0x2f0740c0,len:0x1510
load:0x2f06a2b0,len:0xc0c
load:0x2f06cfb0,len:0x2fe8
entry 0x2f06a2ba
```

The last segment in each is the bootloader's *loader*, the code that copies segments.
The linker scripts end the application's main RAM exactly where it starts:
`0x2f06_cfb0` on the S31, and on the S3 `0x3fcd_b700`, which is `0x403c_b700` seen
through the data bus (the next section explains the two addresses). The RAM above that
line, `dram2_seg` in the scripts, is free once the application runs; the scripts leave
it for uses such as a heap (Chapter 8).

## Two memory maps

A desktop process sees one flat address space that the operating system fills. A
microcontroller's is a fixed map drawn by the chip's designers: this range is internal
RAM, that one flash through a cache, that one a peripheral's registers. The two chips
draw it differently, and it shows in every address you print.

| Region | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Internal SRAM, code | IRAM, from `0x4037_8000` (the 32 KiB below it are the instruction cache) | HP SRAM, `0x2f00_0000`–`0x2f08_0000`, for code and data |
| Internal SRAM, data | DRAM, `0x3fc8_8000`–`0x3fcf_0000`: the same memory as IRAM | (the same HP SRAM) |
| Application's main RAM ends at | `0x3fcd_b700` | `0x2f06_cfb0` |
| Flash, mapped | code `0x4200_0000`, read-only data `0x3c00_0000`, 32 MiB windows | `0x4000_0000`, one window for code and data |
| PSRAM, mapped | in the read-only data window, after the flash pages in use | `0x5000_0000`–`0x5400_0000` |
| Low-power RAM | RTC fast `0x600f_e000`, RTC slow `0x5000_0000`, 8 KiB each | LP SRAM, `0x2e00_0000`, 32 KiB |

Sources: esp-bootloader-esp-idf 0.7.0's `ld/esp32s3/memory.x`, `ld/esp32s31/memory.x`
and `build.rs` (since esp-hal 1.3 the memory layout belongs to the bootloader support
crate), esp-hal's chip metadata (`esp-metadata-generated` 0.7.0) for the PSRAM origins,
and esp32sim's `docs/esp32s31.md` for the S31's windows.

### The S3: one SRAM, two addresses

The S3's Xtensa core fetches instructions over one bus and reads and writes data over
another, and the chip maps its internal SRAM into both, at different addresses. A byte
at `0x4037_8000` on the instruction bus is the byte at `0x3fc8_8000` on the data bus:
the two views are `0x6f_0000` apart. Code that must run from RAM is linked at the
instruction-bus address; statics are linked at the data-bus address; and the linker
script makes sure the two never claim the same bytes.

Chapter 1's boot log already showed it. The S3's application had a `load` segment of
`0x1a90` bytes at `0x4037_8000`, its RAM code, and its data started at `0x3fc8_9a90`,
exactly `0x1a90` bytes past `0x3fc8_8000`. The S3's script reserves in DRAM as many
bytes as the code takes in IRAM, with a section called `.rwdata_dummy`.

### The S31: one flat map

The S31's RISC-V core reaches its HP SRAM at one address for both instructions and
data, so there is one region for RAM code, statics and the stack, and the arithmetic
above is unnecessary. Its flash window is unified too: code and read-only data share
`0x4000_0000`, one after the other.

### Flash through the MMU

Neither chip executes from flash directly. A cache sits between the CPU and the flash
chip, and a memory management unit (MMU) translates each page of the flash windows to a
page of flash. The bootloader programs the MMU for every `map` segment. Because the
MMU works in whole pages, a mapped segment must sit at the same offset within a page in
flash as in the address space: `paddr % page == vaddr % page`.

On both chips the pages are 64 KiB. The linker scripts say so for both, and the
emulator agrees: in an emulated S31 boot, the flash MMU's page-size field, read with
`--break` at the application's entry and `--peek` on the MMU's configuration register,
holds the value for 64 KiB pages, set by the mask ROM before the bootloader runs.

That rule is where the S3's padding segment came from. On the S3, the linker script
comments that one physical page mapped for read-only data at `0x3c00_xxxx` is
also visible at the same offset in the code window at `0x4200_xxxx`. So code cannot
start in the first page: a section called `.rotext_dummy` skips as much of the code
window as `.rodata` takes, rounds up to the next 64 KiB and adds `0x20`. That is why
code starts at `0x4201_0020`. In flash, the code segment must then start at an offset
ending in `0x0_0020` too, the next one being `0x20020`; espflash puts the RAM segments
into the gap after `.rodata` and fills the rest with the padding segment.

On the S31, code follows `.rodata` in the same window with only a small gap (the
script's `.text_gap`), and espflash fills even that gap with data: its first `load`
segment, of only 24 bytes, holds just enough of the RAM contents to bring the next
mapped segment to the right flash offset. No padding segment is needed.

## What the linker places where

The linker script is the contract between your program and the memory map. Since
esp-hal 1.3 the memory layout belongs to the bootloader support crate, because it
depends on how the application gets started: esp-bootloader-esp-idf ships one script
per chip for the layout ESP-IDF's bootloader expects, and includes small fragments that
esp-hal generates from its configuration (`esp_hal_config.x`, `esp_hal_rwdata.x` and
others). The `build.rs` of every crate in the book passes it to the linker with
`-Tlinkall.x`. It comes in three layers:

- **`memory.x`** declares the regions, `MEMORY { ... }`, with their origins and
  lengths: the address ranges of the table above.
- **The aliases** give the regions their roles with `REGION_ALIAS` (on the S3 in
  `alias.x`, which esp-bootloader-esp-idf's build script writes; on the S31 in its
  `linkall.x`): `ROTEXT` and `RODATA` for flash, `RWTEXT` for code in RAM, `RWDATA`
  for data in RAM.
- **The shared section scripts** (`ld/sections/*.x`) say which input sections go to
  which role, in which order.

The result for the sections that matter in this chapter:

| Output section | What goes in it | Region | In the image |
| --- | --- | --- | --- |
| `.flash.appdesc` | `ESP_APP_DESC` | flash (data) | first `map` segment |
| `.rodata` | constants, string literals, immutable statics | flash (data) | first `map` segment |
| `.text` | your code and the libraries' | flash (code) | last `map` segment |
| `.rwtext` | code marked `#[ram]`; on the S3, the start-up code and esp-hal's exception and interrupt handlers | IRAM / SRAM | `load` |
| `.data` | statics with a nonzero initial value | DRAM / SRAM | `load` |
| `.bss` | statics that start at zero | DRAM / SRAM | nothing: only a size |
| `.stack` | the main stack, from the end of `.bss` to the end of the region | DRAM / SRAM | nothing |

Note the last two rows. `.bss` takes no room in the image, because zeros are not worth
storing: the start-up code fills it. And the stack is not a fixed size you choose. It is
whatever is left of the RAM region after everything else.

### `ch02_memory_map`

To see the map with a real program, `ch02_memory_map` prints where a selection of
things ended up and which region each address belongs to. It declares three statics:

```rust
/// A calibration table that never changes: an immutable `static` without interior
/// mutability, so it can stay in flash (`.rodata`).
static CALIBRATION: [u16; 4] = [1000, 1012, 1025, 1037];

/// A setting that starts at a value other than zero: `.data`. The image carries the
/// initial value, and it must be in RAM before `main` runs.
static SAMPLE_PERIOD_MS: AtomicU32 = AtomicU32::new(250);

/// A counter that starts at zero: `.bss`. The image carries nothing for it; the
/// start-up code fills the whole section with zeros.
static SAMPLES_TAKEN: AtomicU32 = AtomicU32::new(0);
```

`CALIBRATION` is immutable and has no interior mutability, so the compiler is free to
put it in read-only memory. The two atomics can change at run time, so they must be in
RAM; the first starts at 250 and the second at zero. Then three functions:

```rust
/// Ordinary code: the linker puts it in `.text`, which stays in flash.
#[inline(never)]
fn average(values: &[u16]) -> u32 {
    let sum: u32 = values.iter().copied().map(u32::from).sum();
    sum / u32::try_from(values.len()).expect("a short table")
}

/// Code that must run from RAM (Chapter 8 says when): `#[ram]` puts it in `.rwtext`,
/// which the bootloader copies into internal SRAM.
#[esp_hal::ram]
fn scale(raw: u32, factor: u16) -> u32 {
    raw * u32::from(factor) / 1000
}

/// The address of a local variable one call deeper than `main`.
#[inline(never)]
fn local_address_one_call_deeper() -> usize {
    let local = black_box(0_u32);
    ptr::from_ref(black_box(&local)).addr()
}
```

`#[esp_hal::ram]` puts `scale` in `.rwtext`, so that it runs from internal RAM instead
of from flash through the cache. Chapter 8 discusses when that is worth its RAM.

To find the edges of the sections, the program asks the linker. The linker script
defines symbols such as `_bss_start` and `_stack_start` that have an address and no
contents. Rust can name them as `extern` statics:

```rust
// Symbols that the linker script defines at the edges of sections. They are
// addresses with nothing behind them: the program takes their addresses and never
// reads them.
unsafe extern "C" {
    static _data_start: u8;
    static _bss_start: u8;
    static _bss_end: u8;
    static _stack_end: u8;
    static _stack_start: u8;
}
```

Reading such a `static` would be undefined behavior, since nothing is there, but taking
its address with `&raw const` is safe and is all the program does. The main part
collects the addresses and prints them:

```rust
let local = black_box(0_u32);
let map = [
    Placement {
        what: "ESP_APP_DESC",
        address: ptr::from_ref(&ESP_APP_DESC).addr(),
    },
    Placement {
        what: "CALIBRATION",
        address: CALIBRATION.as_ptr().addr(),
    },
    Placement {
        what: "a string literal",
        address: "Lab Monitor".as_ptr().addr(),
    },
    Placement {
        what: "SAMPLE_PERIOD_MS",
        address: ptr::from_ref(&SAMPLE_PERIOD_MS).addr(),
    },
    Placement {
        what: "SAMPLES_TAKEN",
        address: ptr::from_ref(&SAMPLES_TAKEN).addr(),
    },
    Placement {
        what: "fn average",
        address: (average as *const ()).addr(),
    },
    Placement {
        what: "fn scale (#[ram])",
        address: (scale as *const ()).addr(),
    },
    Placement {
        what: "a local in main",
        address: ptr::from_ref(black_box(&local)).addr(),
    },
    Placement {
        what: "a local one call deeper",
        address: local_address_one_call_deeper(),
    },
];
for placement in &map {
    println!("{placement}");
}
```

`ptr::from_ref(&x).addr()` gives the address of `x` as a `usize`, and a function item
cast to `*const ()` gives the address of its code. `black_box` keeps the compiler from
optimizing the locals into registers, which have no address. The region names come from
a small table per chip, the only place where the program differs between the two:

```rust
/// The ESP32-S3's address map, as esp-bootloader-esp-idf's linker script and
/// esp-hal's metadata give it. The same internal SRAM appears twice: at `0x4037_xxxx`
/// for instruction fetches and at `0x3fcx_xxxx` for loads and stores.
#[cfg(feature = "s3")]
mod chip {
    use core::fmt;
    use core::ops::Range;

    #[derive(Clone, Copy)]
    pub enum Region {
        FlashData,
        FlashCode,
        Iram,
        Dram,
        Unknown,
    }

    pub const REGIONS: [(Range<usize>, Region); 4] = [
        (0x3c00_0000..0x3e00_0000, Region::FlashData),
        (0x4200_0000..0x4400_0000, Region::FlashCode),
        (0x4037_0000..0x403e_0000, Region::Iram),
        (0x3fc8_8000..0x3fd0_0000, Region::Dram),
    ];

    impl fmt::Display for Region {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(match self {
                Self::FlashData => "flash, mapped for data (DROM)",
                Self::FlashCode => "flash, mapped for code (IROM)",
                Self::Iram => "SRAM, instruction bus (IRAM)",
                Self::Dram => "SRAM, data bus (DRAM)",
                Self::Unknown => "elsewhere",
            })
        }
    }
}
```

The S31's module has the same shape with its three windows. Run it on the S3:

```sh
tools/fw.py s3 run -p ch02-no-std --bin ch02_memory_map -- --exit-on "ch02_memory_map: done" --max-seconds 5
```

```text
ch02_memory_map on the esp32s3
ESP_APP_DESC               0x3c000020  flash, mapped for data (DROM)
CALIBRATION                0x3c000e4e  flash, mapped for data (DROM)
a string literal           0x3c000e8b  flash, mapped for data (DROM)
SAMPLE_PERIOD_MS           0x3fc89e78  SRAM, data bus (DRAM)
SAMPLES_TAKEN              0x3fc8a0a0  SRAM, data bus (DRAM)
fn average                 0x420108c0  flash, mapped for code (IROM)
fn scale (#[ram])          0x40378eac  SRAM, instruction bus (IRAM)
a local in main            0x3fcdb62c  SRAM, data bus (DRAM)
a local one call deeper    0x3fcdb5b0  SRAM, data bus (DRAM)
.data starts at 0x3fc89aac
.bss  0x3fc8a0a0..0x3fc8a415 (885 bytes)
stack 0x3fcdb700 down to 0x3fc8a418 (324 KiB)
main's local is 212 bytes below the top of the stack
SAMPLE_PERIOD_MS = 250, SAMPLES_TAKEN = 0
average 1018 -> scaled 1030
ch02_memory_map: done
```

And on the S31:

```text
ch02_memory_map on the esp32s31
ESP_APP_DESC               0x40000020  flash, mapped (code and data)
CALIBRATION                0x400011f8  flash, mapped (code and data)
a string literal           0x40001302  flash, mapped (code and data)
SAMPLE_PERIOD_MS           0x2f00227c  HP SRAM (code and data)
SAMPLES_TAKEN              0x2f002590  HP SRAM (code and data)
fn average                 0x40002fba  flash, mapped (code and data)
fn scale (#[ram])          0x2f001ac0  HP SRAM (code and data)
a local in main            0x2f06cea4  HP SRAM (code and data)
a local one call deeper    0x2f06ce8c  HP SRAM (code and data)
.data starts at 0x2f002198
.bss  0x2f002550..0x2f0029fc (1196 bytes)
stack 0x2f06cfb0 down to 0x2f0029fc (425 KiB)
main's local is 268 bytes below the top of the stack
SAMPLE_PERIOD_MS = 250, SAMPLES_TAKEN = 0
average 1018 -> scaled 1030
ch02_memory_map: done
```

Line by line:

- **`ESP_APP_DESC`** is `0x20` bytes into each chip's flash data window, as the image
  format requires. **`CALIBRATION` and the string literal** sit next to it in flash: a
  constant table costs no RAM.
- **`SAMPLE_PERIOD_MS`** is in `.data` and **`SAMPLES_TAKEN`** in `.bss` (on the S3,
  as its very first word); on the S3 both have data-bus addresses.
- **`fn average`** runs from flash, and **`fn scale`** from internal RAM: an
  instruction-bus address on the S3, the same SRAM as the statics on the S31.
- **The two locals** are near the top of RAM, the deeper one lower: the stack grows
  down, toward the statics.
- **The stack** runs from the end of the application's RAM, below the bootloader's
  loader, down to the end of `.bss`: 324 KiB on the S3, 425 KiB on the S31. `main`'s
  frame begins a couple of hundred bytes below the top, so the start-up code uses
  almost no stack.
- **The values**, 250 and 0 as declared, prove that something ran before `main`.

The S3's `.data` is larger than you might expect for one `AtomicU32`. esp-hal's
configuration option `place-switch-tables-in-ram`, on by default, moves the compiler's
jump tables and some small constants (the input sections `.rodata.cst*`) into RAM for
speed, and the libraries have statics of their own. Exercise 2 looks at a surprising
consequence.

> [!NOTE]
> **S31:** Every address of the S31's map is in one of two windows, SRAM or flash, for
> code and data alike. Its image needs no padding, and with compressed RISC-V
> instructions its code is smaller: espflash reports 54,320 bytes for this program's
> application on the S31 and 93,888 on the S3.

## Before `main`: the start-up code

When the bootloader jumps to the entry address, almost nothing is set up for your
program: interrupts may be configured for the bootloader, the stack pointer points into
the bootloader's stack, and `.bss` holds whatever was there. The start-up code fixes
that in a few hundred lines of assembly and Rust, short enough to read once.

### On the S3: `xtensa-lx-rt`'s `Reset`

`Reset`, in `xtensa-lx-rt` 0.24.0's `src/lib.rs`, does this:

1. Disables interrupts and sets the stack pointer to `_stack_start_cpu0`, the top of the
   main stack.
2. Calls `__pre_init`, which esp-hal provides: it writes the stack guard value (more
   below), configures the CPU's caches and sets up interrupt handling.
3. Calls `__zero_bss` to ask whether to zero `.bss` (by default, yes) and fills
   `_bss_start..._bss_end` with zeros.
4. Calls `__init_data` to ask whether to copy `.data` from flash. esp-bootloader-esp-idf
   answers no: on these chips the bootloader has already loaded `.data` into RAM as a
   `load` segment, so there is nothing to copy.
5. Clears the CPU's timer comparators, and points the vector base register (`VECBASE`)
   at the application's exception vectors, `_init_start`, `0x4037_8000`.
6. Calls `__post_init`, in which esp-hal clears the low-power RAM's `.bss` sections.
7. Calls `main`.

On a Cortex-M microcontroller, the reset handler copies `.data` from flash itself,
because nothing ran before it. Here the second-stage bootloader is a full loader, and
the start-up code trusts it.

### On the S31: `riscv-rt`'s `_start`

The S31's start-up code is `riscv-rt` 0.16.0's `_start` (in `src/asm.rs`), with hooks
from `esp-riscv-rt`, esp-hal and esp-bootloader-esp-idf:

1. Disables interrupts and installs a trap handler for faults during start-up.
   esp-riscv-rt builds riscv-rt for a single hart (RISC-V's word for a core): the
   second core is not running, and stays idle until a program starts it (Chapter 22).
2. Sets the global pointer `gp` and the stack pointer to `_stack_start`.
3. Calls `__pre_init`, in which esp-riscv-rt clears the low-power RAM's `.bss`.
4. Copies `.data` from `__sidata` to `__sdata..__edata`. esp-bootloader-esp-idf's
   script sets all three to 0 (its comment: "don't init data - expect the bootloader to
   do it"), so the loop copies nothing.
5. Zeroes `.bss`, enables the floating-point unit, sets the frame pointer and jumps to
   `_start_rust`.
6. `_start_rust` sets up the trap vectors and calls `hal_main`, in which esp-hal writes
   the stack guard value and calls `main`.

The two sequences differ in their details and agree on the result. When `main` starts,
the stack pointer is at the top of the main stack, `.data` holds its initial values,
`.bss` holds zeros, and interrupts go to esp-hal's handlers.

### Who loads `.data`

You can check the claim that the bootloader loads `.data` rather than the start-up code.
Stop the S3 at `Reset`, its entry address, and dump `SAMPLE_PERIOD_MS` from the map
above:

```sh
tools/fw.py s3 run -p ch02-no-std --bin ch02_memory_map -- --max-seconds 5 \
    --break 0x4037863c --peek 0x3fc89e78,1
```

`--break` stops the run when the CPU reaches the address, before the instruction there
runs, and `--peek ADDR,N` dumps N words of memory twice, before the run starts and at
its end, which is now the breakpoint:

```text
[peek before run]
3fc89e78: 00000000
[emu] stop: Breakpoint(1077380668) — core0 876448 + core1 0 insns in 0.0s wall = 37.4 Minsn/s; emulated 0.004s (876480 cycles); 80 exceptions, 0 interrupts
[peek after run]
3fc89e78: 000000fa
```

`0xfa` is 250, in place before the application's first instruction. (`.bss` is zero at
that point too, but only because the emulator starts with its RAM cleared. A chip's SRAM
holds no defined value after power-on, and whatever the last program left after a
software reset, which is why the start-up code zeroes `.bss` anyway.)

### The main stack

The main stack is the stack of `main` and of everything it calls, and of the interrupt
handlers that interrupt it. It runs from `_stack_start`, the end of the RAM region,
down to `_stack_end`, the end of `.bss`. Its size follows from everything else:

- **Every static you add takes from it.** Add a 16 KiB buffer as a static and the stack
  shrinks by 16 KiB (Exercise 1). There is no separate setting for its size.
- **A link-time floor.** esp-hal's `esp_hal_config.x` asserts that at least
  `ESP_HAL_CONFIG_ENSURE_MAIN_STACK_MINIMUM` bytes remain, 8 KiB by default, and the
  link fails with `Main stack is smaller than 8192 bytes.` otherwise.
- **A guard at the bottom.** The start-up code writes a known value, `0xdeedbaad`, to
  `__stack_chk_guard`, 60 bytes above `_stack_end`, and `esp_hal::init` arms a hardware
  data watchpoint on it. A stack that grows down that far writes over the guard, the
  watchpoint fires, and esp-hal's exception handler panics with a message about the
  stack guard, instead of letting the stack silently overwrite your statics.

> [!NOTE]
> **Emulator:** esp32sim 0.5.0 does not model the data watchpoint that the stack guard
> relies on: on the S3 it keeps the debug registers' values without comparing them to
> addresses, and the S31's trigger registers are not modeled either.
> In the emulator, a stack overflow therefore runs on through `.bss` and `.data` until
> something faults, and you see no panic message, only an exception count in the
> millions and a `last bus fault` line in the end-of-run report. On a board, expect the
> guard's panic instead.

## Watching the boot in the emulator

esp32sim can show you all of this happening, without changing the program. Its
debugging flags need names for addresses, which come from the ELF files you give it
with `--elf` (repeatable; `fw.py` passes the program's) and from the mask ROM's ELF
that `--rom` loads. `--elf` loads only symbols, never code: what runs is the image in
flash.

### Tracing the start-up functions

`--trace-fn PREFIX` logs every call to a function whose name starts with `PREFIX`, or
is exactly `PREFIX` when you end it with `$`. The start-up code's functions have plain
names, because the linker script and the assembly refer to them by name, which makes
them easy to trace:

```sh
tools/fw.py s3 run -p ch02-no-std --bin ch02_memory_map -- \
    --exit-on "ch02_memory_map: done" --max-seconds 5 \
    --trace-fn 'Reset$' --trace-fn '__pre_init$' --trace-fn '_xtensa_lx_rt_zero_fill$' \
    --trace-fn '__init_data$' --trace-fn '__post_init$' --trace-fn 'main$'
```

```text
[fn] i=9883 t=0.0000s c0 main(a2=0x400577a8 a3=0x400577a8 a4=0x40057e98) ret=0x40034c48
[fn] i=876448 t=0.0037s c0 Reset(a2=0x0 a3=0x2 a4=0x42020000) ret=0x403ccd3a
[fn] i=876455 t=0.0037s c0 __pre_init(a2=0x42020000 a3=0x3fceb330 a4=0x803cd237) ret=0x40378651
[fn] i=881260 t=0.0037s c0 _xtensa_lx_rt_zero_fill(a2=0x3fc8a0a0 a3=0x3fc8a415 a4=0x40378611) ret=0x40378663
[fn] i=881932 t=0.0037s c0 __init_data(a2=0x3fc8a418 a3=0x3fc8a415 a4=0x40378611) ret=0x40378669
[fn] i=881945 t=0.0037s c0 __post_init(a2=0x0 a3=0x3fc8a415 a4=0x40378611) ret=0x40378693
[fn] i=881950 t=0.0037s c0 _xtensa_lx_rt_zero_fill(a2=0x3fcdb700 a3=0x3fcdb700 a4=0xffffffe0) ret=0x4201088b
[fn] i=881956 t=0.0037s c0 _xtensa_lx_rt_zero_fill(a2=0x600fe000 a3=0x600fe000 a4=0xffffffe0) ret=0x42010894
[fn] i=881962 t=0.0037s c0 _xtensa_lx_rt_zero_fill(a2=0x50000000 a3=0x50000000 a4=0xffffffe0) ret=0x4201089d
[fn] i=882000 t=0.0037s c0 _xtensa_lx_rt_zero_fill(a2=0x600fe000 a3=0x600fe000 a4=0xffffffe0) ret=0x420108af
[fn] i=882006 t=0.0037s c0 _xtensa_lx_rt_zero_fill(a2=0x50000000 a3=0x50000000 a4=0xffffffe0) ret=0x420108b8
[fn] i=882016 t=0.0037s c0 main(a2=0x42016e10 a3=0x42013d44 a4=0x420108be) ret=0x40378699
```

Each line gives the instruction count (`i`), the emulated time, the core, the function
with its first three argument registers, and the return address. Read it against the
list of `Reset`'s steps:

- The first `main` is the mask ROM's own, at instruction 9,883: the ROM is a C program
  too, and its symbols came from the ROM's ELF.
- `Reset` is called 3.7 ms after power-on from `0x403c_cd3a`, the bootloader's loader.
- `__pre_init` takes about 4,800 instructions, mostly configuring the caches.
- The first zero-fill clears `0x3fc8_a0a0..0x3fc8_a415`, the `.bss` that
  `ch02_memory_map` printed. `__init_data` copies nothing.
- `__post_init` zero-fills the sections in the low-power RAM and in the RAM above the
  main stack, all empty in this program.
- Your `main` starts about 5,600 instructions after `Reset`.

The arguments come from registers, so they mean something only for functions that take
arguments; on Xtensa a function's first argument is in `a2`, the second in `a3`.

On the S31 the same idea, with RISC-V's names:

```sh
tools/fw.py s31 run -p ch02-no-std --bin ch02_memory_map -- \
    --exit-on "ch02_memory_map: done" --max-seconds 5 --trace-fn '_start_rust$' --trace-fn 'main$'
```

```text
[fn] i=6304 t=0.0000s c0 main(a0=0x0 a1=0x2f83f700 a2=0x2f83f700) ret=0x0
[fn] i=989257 t=0.0031s c0 _start_rust(a0=0x0 a1=0x2 a2=0x1) ret=0x40002b08
[fn] i=993342 t=0.0031s c0 main(a0=0x0 a1=0x2 a2=0x1) ret=0x40002f50
```

Again the ROM's `main` comes first. Your `main` arrives at 3.1 ms, about 4,100
instructions after `_start_rust`, which called it through `hal_main`.

Rust's own functions are harder to trace by name. The compiler *mangles* their names
to make them unique, `ch02_panic::mean` becoming `_RNvCs6QW7dt6iKuk_10ch02_panic4mean`
in the book's S31 build, with a hash in the middle that depends on the build (yours
will differ), so a prefix like `ch02_panic` matches nothing. Chapter 7 shows how to
trace them.

### The 85 exceptions

Chapter 1's S3 run of `ch01_hello` ended with a curious count:

```text
[emu] stop: Halted — core0 361496530 + core1 0 insns in 1.7s wall = 208.0 Minsn/s; emulated 1.506s (361496576 cycles); 85 exceptions, 0 interrupts
```

A program that printed five lines and never failed took 85 exceptions. To find out
which, you need a log of each one. esp32sim's `--trace` prints every instruction, which
for 361 million instructions is far too much, and `--trace-from N` starts that log at
instruction N. Exceptions, though, are logged from the start, whatever N is. So a
`--trace-from` beyond the end of the run prints the exceptions and nothing else:

```sh
tools/fw.py s3 run -p ch01-hello --bin ch01_hello -- \
    --exit-on "ch01_hello: done" --max-seconds 5 --trace --trace-from 99999999999
```

The trace makes esp32sim run one instruction at a time, so the run takes several
seconds, and the console fills with lines like these:

```text
          ** core0 exception cause 514 at 40049068 -> 40000080 (excvaddr 00000000)
          ** core0 exception cause 770 at 40044290 -> 400000c0 (excvaddr 00000000)
          ** core0 exception cause 514 at 42015c87 -> 40378080 (excvaddr 00000000)
```

Each line says which exception, at which instruction, and where the core went to
handle it. The causes here are esp32sim's own numbering (in its source,
`xtensa-lx7/src/exec.rs`), and in the whole run there are only three of them:

| esp32sim cause | Exception | Count |
| --- | --- | --- |
| 513 (`0x201`) | WindowOverflow4 | 2 |
| 514 (`0x202`) | WindowOverflow8 | 44 |
| 770 (`0x302`) | WindowUnderflow8 | 39 |

None is a fault. They are how the Xtensa core manages its registers. An LX7 core has 64
general registers, but an instruction can name only 16 of them, `a0` to `a15`: a
*window* onto the 64. A `call8` slides the window by eight registers, so the callee
gets fresh registers and the caller's stay put, unsaved. Calls are cheap until they
nest so deeply that the window would wrap onto registers an outer caller still holds.
Then the core raises a *window overflow*, whose handler, a few instructions in
`xtensa-lx-rt` at a fixed offset from the vector base, stores that caller's registers
in its stack frame. Returning to such a caller raises a *window underflow*, which loads
them back. The 4 and 8 are the size of the spilled frame's call (`call4` or `call8`).

The arrow shows whose handlers ran. 80 of the 85 went to `0x4000_00xx`, the mask ROM's
vectors, used by the ROM and the bootloader before your program started (the `--break`
at `Reset` above counted 80 too). The other 5 went to `0x4037_80xx`, the vectors at
`_init_start` that `Reset` installed, all while `esp_hal::init` set up the clocks:
`addr2line` names `configure_cpu_clk` and a clock-tree function at those addresses, and
the ROM's ELF names `rom_get_i2c_read_mask` for the three that the clock code's calls
into the ROM raised. Those call chains were deep enough to fill the window; the
program's `println!` calls, this time, were not.

So the count is a measure of call depth, not of trouble. `ch02_memory_map`, which
prints more and through deeper formatting code, takes 145 on the S3. A real fault would
show up differently: a cause such as a load from an invalid address, and esp-hal's
handler panicking with `Exception occurred`. Chapter 7 shows one.

> [!NOTE]
> **S31:** The S31's runs report 0 exceptions. RISC-V has no register windows: a
> function that needs registers saves them on the stack itself, with ordinary stores
> in its prologue, and no exception is involved. Its traps are faults, breakpoints and
> system calls, so on the S31 a nonzero count in a run that should be quiet is worth a
> look.

## Putting it together: one program, two maps

`ch02_memory_map` is the same source on both chips, and its two outputs summarize the
chapter:

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Entry point | `Reset`, `0x4037_863c`, in IRAM | `_start`, `0x4000_2ac0`, in flash |
| Start-up code reached at | 3.7 ms, instruction 876,448 | 3.1 ms (`_start_rust`), instruction 989,257 |
| `.rodata` and the app descriptor | `0x3c00_0020` | `0x4000_0020` |
| `.text` | `0x4201_0020` | right after `.rodata`, in the same window |
| RAM code | `0x4037_8000`, instruction bus | `0x2f00_0000` |
| `.data`, `.bss` | data bus, from `0x3fc8_9aac` | from `0x2f00_2198` |
| Main stack | 324 KiB, down from `0x3fcd_b700` | 425 KiB, down from `0x2f06_cfb0` |
| `.data` loaded by | the bootloader | the bootloader |
| `.bss` zeroed by | `xtensa-lx-rt`'s `Reset` | `riscv-rt`'s `_start` |
| Exceptions to reach `done` | 145 (register windows) | 0 |

When a later chapter adds a buffer, a task or a heap, it takes its memory from the
picture in this table, and Chapter 8 starts its memory budget from it.

## On a board

The boot log of a board looks like the emulator's, on the serial port that `espflash
monitor` opens. The ROM's `boot:` value reports the strapping pins it read at reset
(`0xf`, `SPI_FAST_FLASH_BOOT`, on the emulated S3); holding an S3 board's Boot button
during reset selects the ROM's download mode instead. The `chip revision:` line names
your chip's real revision, which may differ from the emulator's `v0.2`.

Then try the panic. Flash `ch02_panic` with `espflash flash --monitor` and the monitor
prints the function names beside the backtrace's addresses for you; compare them with
the `addr2line` output above. The addresses should match the emulator's exactly, since
the image is the same.

Finally, Exercise 5 overflows the stack on purpose. On a board, esp-hal's watchpoint
should stop it with a panic about the stack guard, which the emulator cannot show. The
book has not run this on silicon yet; if you do, compare the two outcomes.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I),
> `ch02_memory_map` and `ch02_panic` printed exactly what esp32sim printed for the same
> images: every address of the memory map, the panic message, and the backtrace, address
> for address. The ROM read the strapping pins as `boot:0x8` where the emulator reports
> `0xf`, both `SPI_FAST_FLASH_BOOT`, and the bootloader named revision v0.2, the
> emulator's. The stack overflow of Exercise 5 has not been run on the board yet.

## Common pitfalls

- **No panic handler.** Removing `use esp_backtrace as _;` stops the build with
  "`#[panic_handler]` function required, but not found". A `no_std` binary needs
  exactly one.
- **A `main` that returns.** Without `-> !`, the entry macro rejects the function:
  "must have signature `[unsafe] fn([arg0: usize, ...]) -> !`" on the S31,
  `[unsafe] fn() -> !` on the S3. End `main` with a loop.
- **No application descriptor.** Without `esp_app_desc!()`, the build succeeds but
  `espflash save-image` (and `espflash flash`) refuses the ELF: "ESP-IDF App Descriptor
  ... missing".
- **A `static mut` borrowed.** In Rust 2024, `&COUNT` on a `static mut` is a compile
  error. Use an atomic, or a mutex from Chapter 4.
- **`--exit-on` on a panic message.** esp32sim stops as soon as the text appears, and
  the backtrace that follows may be cut. Give a panicking run `--max-seconds` instead.
- **Symbolizing against a stale ELF.** It gives confident, wrong function names.
- **A missing frame.** On RISC-V, a tail call hides the caller. Look one level up.
- **Statics that eat the stack.** A large mutable static, such as a buffer, comes out of
  the main stack. The link fails below 8 KiB, but a stack that is merely small fails at
  run time, and in the emulator silently.

## Summary

- `#![no_std]` drops `std` and keeps `core`; `alloc` comes back with a heap. A mutable
  global becomes an atomic or a mutex.
- `#![no_main]` hands the entry to the runtime: `Reset` on the S3, `_start` on the S31,
  named (through an alias) in the linker script and copied into the image header.
  `#[esp_hal::main]` exports your `fn main() -> !` under the name the start-up code
  calls.
- A `no_std` program needs one `#[panic_handler]`. esp-backtrace's prints the message,
  the location and return addresses, then stops the CPU. `addr2line` with the build's
  ELF names them; on RISC-V, tail calls can hide frames.
- The boot chain reads fixed formats: the partition table at `0x8000`, ESP images
  (header, segments, checksum, digest) and the application descriptor at the start of
  the first segment.
- The S3 sees one SRAM at two addresses, for instructions and data, and maps flash
  through separate code and data windows; the S31 has one SRAM window and one flash
  window. Both use 64 KiB MMU pages, which explains the S3's padding segment.
- The bootloader loads `.data` and the RAM code; the start-up code sets the stack
  pointer, zeroes `.bss` and calls `main`. The main stack is what remains of RAM, down
  to the end of `.bss`, with a guard that esp32sim does not model.
- `--trace-fn`, `--break`, `--peek` and `--trace --trace-from` let you watch all of it
  in the emulator. The S3's exception count is register-window traffic, not faults.

## Exercises

1. **Statics take from the stack.** Add a 16 KiB buffer of atomics to
   `ch02_memory_map`, after the other statics:
   `static HISTORY: [AtomicU32; 4096] = [const { AtomicU32::new(0) }; 4096];`, and a
   line in the map for `HISTORY.as_ptr()`. Before you run it, predict its section, its
   address and the new stack size on both chips. Then make it `80 * 1024` atomics and
   build for the S3. What happens, and why does the S31 build still link?
   *Hint:* zero-initialized means `.bss`; the S3's stack was 324 KiB, and the linker
   script keeps at least 8 KiB.

2. **A four-byte string.** Change the string literal in `ch02_memory_map` from
   `"Lab Monitor"` to `"ch02"` and run the program again. Which region does the literal
   land in now, and why?
   *Hint:* LLVM puts a constant of exactly 4, 8 or 16 bytes in a section called
   `.rodata.cst4`, `.rodata.cst8` or `.rodata.cst16`, and esp-hal's linker fragment has
   a rule for those under `ESP_HAL_CONFIG_PLACE_SWITCH_TABLES_IN_RAM`
   (`ld/fragments/esp_hal_rwdata.x`).

3. **Count the windows.** Use the `--trace --trace-from 99999999999` trick on
   `ch02_memory_map` on the S3. Count the exceptions by cause and by vector base, as the
   chapter did for `ch01_hello`, and check that the total matches the end-of-run line.
   Then run the same command on the S31. What do you expect to see?
   *Hint:* esp32sim writes the trace to standard error and the console to standard
   output, so `2> traps.txt` keeps the trace apart; `grep 'exception cause'` and `awk`
   do the counting, and the handler's address after the arrow tells you the vector
   base.

4. **Read a different panic.** In `ch02_panic`'s `newest_mean`, replace the
   `saturating_sub` with a plain subtraction, `&readings[readings.len() - count..]`,
   and change the loop in `main` to ask for windows of 4, 2 and 7. Run it on both
   chips, symbolize the backtraces, and compare them with the chapter's. Which frames
   are there now, and which message does `core` print?
   *Hint:* in release builds, overflow checks are off, so `6 - 7` does not panic where
   you might expect; the slice does.

5. **Overflow the stack.** Add an `#[inline(never)] fn deeper(n: u32) -> u32` that
   starts with `let buf = black_box([0_u8; 1024]);`, returns `u32::from(buf[0])` when
   `n` is 0 and `deeper(n - 1) + u32::from(buf[1])` otherwise. Call it with
   `black_box(1000)` after `esp_hal::init`, and run it with `--max-seconds 1` on both
   chips. What does the console show, and what do the exception count and the
   `last bus fault` line of the end-of-run report tell you?
   *Hint:* 1000 frames of more than 1 KiB do not fit in 425 KiB; the chapter's
   **Emulator** note on the stack guard explains why no message appears.
