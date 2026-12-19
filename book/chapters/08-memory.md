# Chapter 8 · Memory Without an Operating System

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
second region in PSRAM, and the `alloc` collections you know from desktop Rust.

The chapter's main example builds one thing, a history of sensor readings for the Lab
Monitor's charts, three ways, and measures what each costs. A second program fragments
a small heap on purpose and then runs it out, and a third moves large buffers to PSRAM,
where Chapter 14's framebuffers will live.

**In this chapter you will learn:**

- where statics, the stack, task futures and the heap live on the S3 and the S31, and
  how to find out what each costs
- how `static_cell` gives you `'static` values without `unsafe`, and how `heapless`
  collections work with a capacity in their type
- how to place code and data in internal RAM, low-power RAM or the bootloader's
  reclaimed RAM with `#[ram]`
- how to add a heap with `esp_alloc::heap_allocator!`, read its statistics and choose
  its algorithm
- how fragmentation and failed allocations behave, and how to handle them
- how to add PSRAM as a second heap region, choose a region per allocation, and why
  PSRAM is slower
- what makes a buffer fit for DMA

## Where memory goes

Chapter 2 drew the two memory maps and found where the linker puts code, statics and
the main stack. A running firmware has a few more places, and this chapter uses all of
them:

| Place | What lives there | Decided |
| --- | --- | --- |
| Flash, through the cache | code, `const` data, immutable statics | when the program is linked |
| `.data` and `.bss` | statics that can change, task pools | when the program is linked |
| The main stack | locals of the functions running now, interrupt handlers' frames | as the program runs, within a size fixed at link time |
| A heap | whatever `Box`, `Vec` and friends allocate | as the program runs, within regions given at start-up |
| PSRAM | large buffers, through a heap region or by hand | at start-up |

A desktop program has the same places, but the operating system hides their limits:
the stack grows on demand up to megabytes, and the heap grows until the machine runs
out. Here the limits are hard and small, and the program knows them before it runs.

### `ch08_static_vs_heap`

To see where things land, this chapter's crate, `ch08-memory`, has a small library
shared by its three programs. Its `MemoryMap` names the region an address belongs to,
from the linker scripts and from symbols the scripts define at the edges of
`.data`, `.bss` and the stack, as `ch02_memory_map` did:

```rust
pub fn region_of(&self, address: usize) -> Region {
    let statics = (&raw const _data_start).addr()..(&raw const _bss_end).addr();
    let stack = (&raw const _stack_end).addr()..(&raw const _stack_start).addr();
    if self.psram.contains(&address) {
        Region::Psram
    } else if statics.contains(&address) {
        Region::Statics
    } else if stack.contains(&address) {
        Region::Stack
    } else {
        REGIONS
            .iter()
            .find(|(range, _)| range.contains(&address))
            .map_or(Region::Elsewhere, |&(_, region)| region)
    }
}
```

The first program, `ch08_static_vs_heap`, starts by printing three places: a local in
its `async fn main`, a local in an ordinary function that `main` calls, and a table of
calibration offsets declared as an immutable `static`:

```rust
/// Where a local of an ordinary function lives: on the stack of whoever calls it.
#[inline(never)]
fn place_of_a_local(map: &MemoryMap) -> Place {
    let local = core::hint::black_box(0_u32);
    map.place(&local)
}
```

```rust
let local = 0_u32;
println!("a local in async main: {}", map.place(&local));
println!("a local in a plain function: {}", place_of_a_local(map));
println!("calibration offsets: {}", map.place(&OFFSETS));
```

Run it on the S3:

```sh
tools/fw.py s3 run -p ch08-memory --bin ch08_static_vs_heap -- --max-seconds 5
```

The first lines (emulated, esp32sim at revision `ab8af48c`, the S3 image built with
`esp-1.100`, as every run in this chapter):

```text
ch08_static_vs_heap: on the esp32s3
a local in async main: 0x3fc8be40 (internal RAM, statics)
a local in a plain function: 0x3fcdb550 (internal RAM, main stack)
calibration offsets: 0x3c001926 (flash)
```

The offsets are in flash, as Chapter 2 led you to expect: an immutable static without
interior mutability is read-only data, and costs no RAM. The local in the plain
function is on the main stack, near its top. But the local in `main` is not on the
stack at all. It is among the statics.

### A future is a value, and a task's future is a static

Chapter 5 explained that an `async fn` compiles to a state machine: a value that holds
everything the function needs between one `.await` and the next. Locals that live
across an `.await` become fields of that value, the future. Embassy keeps every task's
future in a static pool with room for `pool_size` instances, so the room exists before
the task is spawned, and the future never moves once it is there. `#[esp_rtos::main]`
makes `main` a task too.

So the local in `main` is a field of `main`'s future, inside `main`'s pool, inside
`.bss`. The compiler kept it in the future because its scope runs to the end of `main`,
across every `.await` that follows. A local of a plain function is different: the
function runs to completion within one poll, so its frame lives on the stack of
whoever polls the task, which for esp-rtos's executor is the main stack.

The same holds for any buffer a task keeps across an `.await`. The program's last part
spawns a task that samples a burst of 256 readings, 1 ms apart, into a local array:

```rust
/// How many readings one burst takes, 1 ms apart.
const BURST: usize = 256;

/// Samples a burst of readings into a local array, then summarizes it. The array
/// is alive across every `.await`, so it is part of the task's future, and the
/// future lives in the task's static pool, not on a stack.
#[embassy_executor::task]
async fn burst(map: &'static MemoryMap, mut sensor: SimulatedSensor) {
    let empty = Reading {
        at_ms: 0,
        value: Temperature::default(),
    };
    let mut burst = [empty; BURST];
    println!(
        "burst: {} bytes of readings at {}",
        size_of_val(&burst),
        map.place(&burst)
    );
    for (at_ms, slot) in (1..).zip(&mut burst) {
        Timer::after(Duration::from_millis(1)).await;
        *slot = Reading {
            at_ms,
            value: sensor.read(at_ms),
        };
    }
    if let Some(summary) = Summary::of(&burst) {
        println!("burst: {summary}");
    }
}
```

```text
burst: 2048 bytes of readings at 0x3fc8b550 (internal RAM, statics)
burst: 256 readings, 21.71 °C to 22.28 °C, mean 22.00 °C
```

The 2 KiB array is in the statics. That is good news and bad news. Good, because a
task cannot overflow the stack with the buffers it holds, and their memory is counted
at link time. Bad, because a big buffer in a task you spawn once still costs its bytes
for the whole life of the program, whether the task runs or not, and the cost is hidden
inside a type the compiler generated.

### Finding the cost in the ELF

The linker knows the size of every static, task pools included, and `nm` prints them.
The `xtensa-esp32s3-elf-nm` of Chapters 5 to 7 reads the S31's ELF too, since symbol
tables do not depend on the instruction set. `-S` adds sizes, `--size-sort` sorts by
them, and `-C` demangles Rust's names:

```sh
xtensa-esp32s3-elf-nm -C -S --size-sort \
    code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch08_static_vs_heap \
    | grep -i ' [bd] ' | tail -7
```

```text
3fc8bd88 000000f8 b ch08_static_vs_heap::__main::__embassy_main::POOL
3c000020 00000100 D esp_app_desc
3fc8ab40 0000017c d esp_hal::soc::implementation::clocks::CLOCK_TREE
3fc8b2f0 0000020c b ch08_static_vs_heap::HISTORY
3fc8ad68 00000580 d esp_rtos::scheduler::SCHEDULER
3fc8b508 00000880 b ch08_static_vs_heap::burst::POOL
3fc8c260 00000c00 b esp_rtos::task::SWITCH_STACKS
3fcdb700 00010000 b ch08_static_vs_heap::__main::____embassy_main_task::____embassy_main_task_inner_function::{closure#0}::HEAP
```

The letter is the symbol's section: `b` for `.bss`, `d` for `.data`. The task pool
`burst::POOL` takes `0x880`, 2,176 bytes: the 2,048 of the array and 128 more for the
task's header, its arguments and the rest of its state. `main`'s pool takes 248 bytes.
`HISTORY`, which the next section explains, takes 524. `esp_app_desc` is the image's
descriptor, in flash (Chapter 26), and esp-rtos's `SWITCH_STACKS`, 3 KiB, are the stacks
its scheduler runs on, one per core. The largest symbol of all is the
heap this chapter adds, 64 KiB, and its address, `0x3fcd_b700`, is past the end of the
main RAM. More on that soon. Run the same command on the S31's ELF (in
`target/stable/riscv32imafc-unknown-none-elf/release/`) and the sizes of the pools
match to the byte: the futures hold the same data on both chips.

Make `nm` a habit after adding a task or a static. Exercise 1 makes the burst four times
larger and watches both the pool and the stack respond.

### The stack takes what is left

Chapter 2 showed that the main stack is whatever remains of the main RAM after `.data`
and `.bss`. Every byte a pool or a static takes comes off the stack. In
`ch08_static_vs_heap` the stack still has 321,644 bytes on the S3, but nothing warns
you as it shrinks, until the link fails below esp-hal's floor of 8 KiB
(`ESP_HAL_CONFIG_ENSURE_MAIN_STACK_MINIMUM`).

The stack is shared. It holds `main`'s frames, the frames of whatever a task calls while
it is polled, and the frames of every interrupt handler that interrupts them. A task's
future is static, but a deep chain of plain function calls inside a task, or a large
local in one of them, still uses the main stack.

> [!NOTE]
> **Emulator:** As Chapter 2 explained, esp32sim at `ab8af48c` models neither chip's
> stack guard. A stack that overflows into `.bss` in the emulator corrupts statics
> silently, and task pools are statics. If a task's state changes for no reason, think
> of the stack before you think of the task.

## Static allocation

Static allocation means the memory for a value is reserved when the program is linked.
It cannot fail at run time, it is counted by the linker, and it never fragments. Its
costs are that the size is fixed, and that the memory is taken whether it is used or
not. For most of what a firmware holds, its drivers, channels, tasks and the buffers
they work with, that is exactly right.

### `StaticCell`: `'static` without `unsafe`

Many things in Embassy want a `&'static` or `&'static mut` reference: a task's
arguments, a network stack's resources, a channel shared by tasks. A `static` gives you
`&'static`, but only to an immutable value or one with interior mutability. For
`&'static mut`, the old answer was `static mut` and `unsafe`, which Rust 2024 makes an
error to reference (Chapter 2).

`static_cell` solves it with a cell that hands out its contents once:

- **`StaticCell<T>`** starts empty. `init(value)` moves a value in and returns
  `&'static mut T`; a second call panics. `try_init` returns `None` instead,
  `init_with(f)` calls a closure to build the value, and `uninit()` hands you the
  empty cell to fill yourself.
- **`ConstStaticCell<T>`** starts full, with a value built at compile time. `take()`
  returns `&'static mut T` once, and panics on a second call.

The second fits values whose constructor is a `const fn`, and it has a property that
matters for large values. `StaticCell::init(value)` builds `value` first, wherever the
caller's locals live, and then moves it into the static: for a 2 KiB buffer that is a
2 KiB temporary on the stack, or in a future. `ConstStaticCell`'s value is in `.bss` or
`.data` from the start, and `take` only hands out a reference.

The check that a cell is handed out once happens at run time, with a flag in the
cell. That is the small price of being safe without `unsafe`. The crate also has a
`make_static!` macro that does both steps in one line, but it needs its `nightly`
feature, so the book does not use it.

### `heapless`: collections with a capacity in their type

`heapless` 0.9 offers the collections you know, with their capacity as a const generic
and their storage inline:

| Type | Like | When full |
| --- | --- | --- |
| `Vec<T, N>` | `Vec<T>` | `push` returns `Err(value)` |
| `String<N>` | `String` | `push_str` returns `Err(CapacityError)`, `write!` an error |
| `Deque<T, N>` | `VecDeque<T>` | `push_back` returns `Err(value)` |
| `HistoryBuf<T, N>` | a ring of the newest N values | `write` overwrites the oldest |
| `spsc::Queue<T, N>` | a queue between one producer and one consumer | `enqueue` returns `Err(value)` |

A `heapless::Vec<T, N>` takes room for `N` values plus a length, wherever you put it: in
a static, a local, a task's future, or a field. Nothing is allocated, so nothing can
fail to be allocated. What can fail is the push, and the type makes you say what then.
`ch08_static_vs_heap` keeps the first four temperature spikes it finds:

```rust
// At most four spikes are kept: `push` hands a reading back when the vector
// is full, and the program counts the ones it could not keep.
let mut spikes: heapless::Vec<Reading, 4> = heapless::Vec::new();
let mut refused = 0;
for &reading in growing.iter().filter(|reading| reading.value > SPIKE) {
    if let Err(_reading) = spikes.push(reading) {
        refused += 1;
    }
}
println!(
    "spikes: kept {}, first at {} ms, {refused} more refused",
    spikes.len(),
    spikes.first().map_or(0, |reading| reading.at_ms)
);
```

```text
spikes: kept 4, first at 3700 ms, 14 more refused
after dropping the Vec: heap 512 bytes
burst: 2048 bytes of readings at 0x3fc8b550 (internal RAM, statics)
burst: 256 readings, 21.71 °C to 22.28 °C, mean 22.00 °C
ch08_static_vs_heap: done
```

`push` gives the value back in its `Err`, so you could log it, replace the oldest
spike, or count it as here. Compare the desktop `Vec::push`, which cannot fail and
returns nothing: its failure mode is that the whole program aborts when the allocator
runs out, at a time you do not choose. A capacity in the type turns "how many can
there be?" into a question you answer while writing the code.

`HistoryBuf` is the collection the Lab Monitor's history needs. It is a ring buffer:
`write` puts a value at the next slot and, once all `N` slots are full, overwrites the
oldest. `oldest_ordered()` iterates from the oldest to the newest, and `recent()` gives
the newest. Here it is in a static:

```rust
/// The newest 64 readings, in a static. The capacity is part of the type, and
/// the whole buffer is in `.bss` before `main` runs.
const STATIC_CAPACITY: usize = 64;
static HISTORY: ConstStaticCell<HistoryBuf<Reading, STATIC_CAPACITY>> =
    ConstStaticCell::new(HistoryBuf::new());
```

`HistoryBuf::new` is a `const fn`, so the buffer can be a `ConstStaticCell`'s value, and
`HISTORY.take()` in `main` gives a `&'static mut` to it without a temporary copy. That
is the 524-byte symbol `nm` listed: 64 readings of 8 bytes, the ring's position and fill
state, and the cell's flag.

### `const` and immutable statics

The calibration offsets are an immutable `static` of plain integers, and they stayed
in flash. A `const` would too, with one difference: a `const` has no address of its
own; it is copied into every place that uses it, while a `static` has exactly one
address. For a large table used in several places, prefer a `static`, so that it exists
once.

A `static` with interior mutability (an atomic, a `Mutex`, a `Cell`, a channel) must be
in RAM, since it changes. So must a `static` whose value the compiler cannot place in
read-only memory for another reason. Chapter 2's Exercise 2 showed a stranger case,
where esp-hal moves some small constants to RAM for speed. When in doubt, print the
address, or ask `nm`.

## Placing code and data with `#[ram]`

The linker decides where things go by section, and esp-hal's `#[ram]` attribute (from
its procedural macros) changes the section of a function or a static. Chapter 2 put a
function in RAM with it. The attribute has more options than that.

### Functions in RAM

`#[esp_hal::ram]` on a function puts it in `.rwtext`, in internal RAM, and marks it
`#[inline(never)]` so that it stays there. Code in flash runs through the instruction
cache, which is fast when it hits and slow when it misses. Code in RAM always runs at
full speed, and it keeps running while the flash cannot be read, which happens while
the firmware writes to flash (Chapter 21). Interrupt handlers that must react quickly,
and code that runs during flash writes, belong in RAM. Everything else belongs in
flash, because internal RAM is the scarcer of the two: every function you move there
comes off the stack.

### Statics in other RAM

On a static, `#[ram]` takes options. Those esp-hal still considers unstable must be
wrapped in `unstable(...)` (the book enables esp-hal's `unstable` feature):

| Attribute | Section | What it is for |
| --- | --- | --- |
| `#[ram(unstable(rtc_fast))]` | `.rtc_fast.data` | RTC fast RAM (S3) or LP SRAM (S31), which stays powered in deep sleep |
| `#[ram(unstable(rtc_slow))]` | `.rtc_slow.data` | RTC slow RAM; the S3 has it, the S31 does not |
| `#[ram(unstable(rtc_fast, persistent))]` | `.rtc_fast.persistent` | zeroed at the first boot only, then kept across resets |
| `#[ram(unstable(rtc_fast, zeroed))]` | `.rtc_fast.bss` | zeroed at start-up, whatever the initializer says |
| `#[ram(reclaimed)]` | `.dram2_uninit` | internal RAM the bootloader used, for uninitialized data |

`persistent` needs a type that any bit pattern is valid for (esp-hal's `Persistable`
trait), and `zeroed` one for which zero is (`bytemuck`'s `Zeroable`); esp-hal checks
both at compile time. Chapter 23 uses `persistent` for a crash record that survives the
reset, and shows which chip's emulator keeps such memory across a reset.

### The bootloader's RAM

Chapter 2 found that the linker scripts end the application's main RAM where the
bootloader's loader starts, and leave the rest, `dram2_seg`, for later. The scripts are
esp-bootloader-esp-idf's, which owns the memory layout: its `ld/esp32s3/memory.x` and
`ld/esp32s31/memory.x`, whose `build.rs` sets the ranges per chip:

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Main RAM (statics, stack) | `0x3fc8_8000`–`0x3fcd_b700`, 333.75 KiB | `0x2f00_0000`–`0x2f06_cfb0`, 435.9 KiB |
| Reclaimed RAM (`dram2_seg`) | `0x3fcd_b700`–`0x3fce_b710`, 64 KiB | `0x2f06_cfb0`–`0x2f07_cfb0`, 64 KiB |

(The S3's main RAM also holds the data-bus mirror of the RAM code, as Chapter 2
explained.)

While the bootloader runs, its loader sits in that RAM and copies your image, so the
image cannot carry anything to put there: it would overwrite the code doing the
copying. Once your program starts, the bootloader is gone and the RAM is free. That is
why `#[ram(reclaimed)]` accepts only data that needs no initial value, such as a
`MaybeUninit` buffer, and why it is the ideal place for a heap: 64 KiB on either chip
that cost the main stack nothing. (On the S3 the bootloader's RAM runs 8 KiB higher,
but esp-bootloader-esp-idf leaves that top 8 KiB to the second core's start-up, which
writes there.)

## A heap with esp-alloc

A heap is a region of memory and an allocator that hands out pieces of it and takes
them back. Rust's `alloc` crate provides `Box`, `Vec`, `String`, `Rc`, `Arc`,
`BTreeMap` and the rest, and leaves the allocator to you: a `no_std` program that uses
them must register exactly one `#[global_allocator]`. `esp-alloc` is that allocator for
the ESP32 family. Its static `esp_alloc::HEAP` is registered as the global allocator by
its default feature `global-allocator`, and starts with no memory at all.

You give it memory in regions. The macro `heap_allocator!` declares a static buffer and
adds it as a region. Its expansion is short enough to read:

```rust
// Illustrative: what `esp_alloc::heap_allocator!(size: 32 * 1024)` expands to.
static mut HEAP: core::mem::MaybeUninit<[u8; 32 * 1024]> =
    core::mem::MaybeUninit::uninit();
unsafe {
    esp_alloc::HEAP.add_region(esp_alloc::HeapRegion::new(
        HEAP.as_mut_ptr() as *mut u8,
        32 * 1024,
        esp_alloc::MemoryCapability::Internal.into(),
    ));
}
```

The buffer is an ordinary static in `.bss`, so a heap made this way takes its bytes
from the main stack, as any static does. Attributes written before `size:` go on that
static, which is how this chapter's programs put their heap in reclaimed RAM:

```rust
// A 64 KiB heap in the RAM the bootloader used, which is free once the
// application runs: it costs the main stack nothing.
esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 64 * 1024);
```

`ram` must be in scope for the attribute (`use esp_hal::ram;`). This is the 64 KiB
symbol `nm` showed at `0x3fcd_b700`, outside the main RAM. And a crate that allocates
says so with `extern crate alloc;` at its top, which makes `alloc`'s types available in
a `no_std` crate.

### Regions and capabilities

`EspHeap` holds up to three regions by default (`ESP_ALLOC_CONFIG_MAX_REGIONS`). Each region has *capabilities*, a set of
`MemoryCapability` values: `Internal` for internal RAM, `External` for PSRAM. When an
allocation asks for capabilities, `EspHeap` walks its regions in the order they were
added and uses the first one that has them and has room. A plain `Box::new` asks for
none, so it takes the first region with room. The PSRAM section of this chapter makes
use of that order.

### Statistics

`HEAP.used()` and `HEAP.free()` return byte counts, and `HEAP.stats()` returns a
`HeapStats` with the total size, the current usage and one `RegionStats` per region.
`HeapStats` implements `Display`, which prints all of that with a bar per region. With
esp-alloc's feature `internal-heap-stats`, it also tracks the peak usage and the totals
allocated and freed, at the cost of a little work on every allocation. This chapter's
crate turns it on:

```toml
# `internal-heap-stats` adds the peak and the totals to `HEAP.stats()`.
esp-alloc = { workspace = true, features = ["internal-heap-stats"] }
# Box and Vec with a chosen allocator, on stable Rust.
allocator-api2 = { workspace = true }
```

(`allocator-api2` comes into play with PSRAM, later in this chapter.)

### Two algorithms

esp-alloc 0.12 has two allocators inside, chosen when esp-alloc is built through its
configuration option `heap_algorithm`, which you set with the environment variable
`ESP_ALLOC_CONFIG_HEAP_ALGORITHM`:

- **`LLFF`**, the default: `linked_list_allocator`'s *linked list, first fit*. Free
  blocks form a list, and an allocation takes the first block large enough. It is
  small and simple, and how long an allocation takes depends on how many free blocks
  it has to walk past.
- **`TLSF`**, from the `rlsf` crate: *two-level segregated fit*. Free blocks are kept
  in size classes, so finding one takes bounded time whatever the heap's state, which
  matters for real-time code. It costs a header per block and some bookkeeping.

The value is checked when esp-alloc builds. A misspelled one stops the build:

```text
Validation error for crate esp-alloc, option heap_algorithm: Expected one of ["LLFF", "TLSF"], found 'BOGUS'
```

To set it for good, put it in the `[env]` table of `.cargo/config.toml`, where the
book's workspace already sets `ESP_LOG`. Exercise 3 compares the two.

## One history, three ways

Now the main experiment. The Lab Monitor's chart shows the last few seconds of
readings, and the history behind it could be built in several ways. `ch08_static_vs_heap`
feeds the same minute of readings, one every 100 ms from Chapter 6's simulated sensor,
into three histories:

1. **A `HistoryBuf` in a static**, `HISTORY` above: 64 readings, decided when the code
   was written.
2. **A `Vec` that keeps everything**, the way a desktop program might.
3. **A `VecDeque` sized at start-up** from a configuration, as if from the Lab
   Monitor's settings, and kept at that size.

The configuration is a value of the chapter's logic crate, `ch08-memory-logic`:

```rust
/// How much history to keep: a window of time sampled every `period_ms`, and the
/// most memory the history may take. A configuration like this comes from
/// settings at run time (Chapter 21), so it is checked before anything is
/// allocated for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryConfig {
    pub window_ms: u32,
    pub period_ms: u32,
    pub budget_bytes: usize,
}

/// Why a history configuration cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryError {
    /// A sampling period of zero would need an endless history.
    ZeroPeriod,
    /// The readings would take `needed` bytes, more than the budget allows.
    OverBudget { needed: usize, budget: usize },
}

impl HistoryConfig {
    /// The number of readings of type `T` the window holds (a partial period
    /// counts as one), if they fit the budget.
    pub fn capacity<T>(&self) -> Result<usize, HistoryError> {
        let readings = self
            .window_ms
            .checked_next_multiple_of(self.period_ms)
            .and_then(|window| window.checked_div(self.period_ms))
            .ok_or(HistoryError::ZeroPeriod)?;
        let readings = usize::try_from(readings).unwrap_or(usize::MAX);
        let needed = readings.saturating_mul(size_of::<T>());
        if needed > self.budget_bytes {
            return Err(HistoryError::OverBudget {
                needed,
                budget: self.budget_bytes,
            });
        }
        Ok(readings)
    }
}
```

The window and the period give the number of readings, and the budget is checked
before anything is allocated. A setting read from flash can be anything, and a
configuration that asks for a megabyte of history should fail here, with an error that
says so, not later in the allocator. The chart's configuration asks for 6.4 s at 100 ms
in at most 1 KiB:

```rust
/// The window the Lab Monitor's chart shows, as it would come from its settings:
/// 6.4 s of readings, in at most 1 KiB.
const CHART: HistoryConfig = HistoryConfig {
    window_ms: 6_400,
    period_ms: PERIOD_MS,
    budget_bytes: 1024,
};
```

The three histories, created:

```rust
let fixed = HISTORY.take();
let mut growing: Vec<Reading> = Vec::new();
let capacity = match CHART.capacity::<Reading>() {
    Ok(capacity) => capacity,
    Err(error) => panic!("the chart's history: {error}"),
};
let mut window: VecDeque<Reading> = VecDeque::with_capacity(capacity);
```

`VecDeque::with_capacity` allocates room for exactly `capacity` readings now, once.
Then each reading goes into all three:

```rust
let mut sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
for at_ms in (1..=READINGS).map(|n| n * PERIOD_MS) {
    let reading = Reading {
        at_ms,
        value: sensor.read(at_ms),
    };
    // A full HistoryBuf overwrites its oldest reading.
    fixed.write(reading);
    // A full Vec allocates a larger buffer, moves its readings there and
    // frees the old one.
    let before = growing.capacity();
    growing.push(reading);
    if growing.capacity() != before {
        println!(
            "growing: room for {} readings after {at_ms} ms, heap {} bytes",
            growing.capacity(),
            esp_alloc::HEAP.used()
        );
    }
    // The window drops its oldest reading itself, so it never needs more room.
    if window.len() == capacity {
        window.pop_front();
    }
    window.push_back(reading);
}
```

The window pops its oldest reading before it pushes when it is full, so its length
never exceeds its capacity and it never reallocates. The `Vec` is left to do what a
`Vec` does, and the program prints a line whenever its capacity changes:

```text
growing: room for 4 readings after 100 ms, heap 544 bytes
growing: room for 8 readings after 500 ms, heap 576 bytes
growing: room for 16 readings after 900 ms, heap 640 bytes
growing: room for 32 readings after 1700 ms, heap 768 bytes
growing: room for 64 readings after 3300 ms, heap 1024 bytes
growing: room for 128 readings after 6500 ms, heap 1536 bytes
growing: room for 256 readings after 12900 ms, heap 2560 bytes
growing: room for 512 readings after 25700 ms, heap 4608 bytes
growing: room for 1024 readings after 51300 ms, heap 8704 bytes
```

The heap figures include the window's 512 bytes. The `Vec` started with room for 4
readings, then doubled each time it filled: 8, 16, and up to 1,024 readings, nine
allocations in all, ending with 8 KiB for 600 readings. Each growth allocates a new
buffer, moves the readings, and frees the old one. For a moment both buffers exist,
which the report below shows as the peak.

### The report

Each history is summarized with a type from the logic crate, which takes any collection
that lends out readings:

```rust
/// The count, extremes and mean of a run of readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub count: usize,
    pub min: Temperature,
    pub max: Temperature,
    /// The mean, rounded toward zero to a hundredth of a degree.
    pub mean: Temperature,
}

impl Summary {
    /// Summarizes the readings in any collection that lends them out: a slice,
    /// a `heapless::HistoryBuf`, a `Vec` or a `VecDeque`. `None` if it is empty.
    pub fn of<'a>(readings: impl IntoIterator<Item = &'a Reading>) -> Option<Self> {
        let mut values = readings.into_iter().map(|reading| reading.value);
        let first = values.next()?;
        let start = (1_usize, first, first, i64::from(first.centi()));
        let (count, min, max, sum) =
            values.fold(start, |(count, min, max, sum), value| {
                (
                    count + 1,
                    min.min(value),
                    max.max(value),
                    sum + i64::from(value.centi()),
                )
            });
        let mean = sum / i64::try_from(count).unwrap_or(i64::MAX);
        Some(Self {
            count,
            min,
            max,
            mean: Temperature::from_centi(
                i32::try_from(mean).expect("a mean lies between its extremes"),
            ),
        })
    }
}
```

and the program prints where each history's readings are, how many bytes they take,
and what they hold:

```rust
report(
    "static HistoryBuf",
    map.place(fixed),
    size_of_val(fixed),
    Summary::of(fixed.oldest_ordered()),
);
report(
    "growing Vec",
    map.place(growing.as_slice()),
    growing.capacity() * size_of_val(&growing[0]),
    Summary::of(&growing),
);
report(
    "window VecDeque",
    map.place(window.as_slices().0),
    window.capacity() * size_of_val(&window[0]),
    Summary::of(&window),
);
let stats = esp_alloc::HEAP.stats();
println!(
    "heap: {} of {} bytes in use, {} at most",
    stats.current_usage, stats.size, stats.max_usage
);
```

```text
static HistoryBuf: 520 bytes at 0x3fc8b2f0 (internal RAM, statics)
  64 readings, 21.71 °C to 22.29 °C, mean 22.01 °C
growing Vec: 8192 bytes at 0x3fcdd8e0 (internal RAM, reclaimed from the bootloader)
  600 readings, 21.70 °C to 30.27 °C, mean 22.53 °C
window VecDeque: 512 bytes at 0x3fcdb7c0 (internal RAM, reclaimed from the bootloader)
  64 readings, 21.71 °C to 22.29 °C, mean 22.01 °C
heap: 8704 of 65536 bytes in use, 12800 at most
```

The static and the window hold the same 64 readings and agree to the hundredth of a
degree. The `Vec` holds the whole minute, including the heater's peak of 30.27 °C, which
Chapter 6's profile reaches in its first ten seconds. Side by side:

| | `HistoryBuf` in a static | growing `Vec` | `VecDeque` window |
| --- | --- | --- | --- |
| Lives in | `.bss` | the heap | the heap |
| Size decided | when the code is written | never: it grows | at start-up, from settings |
| Costs | 520 bytes, always | 8,192 bytes now, and rising | 512 bytes |
| Allocations | none | 9 so far, each a copy | 1 |
| When full | overwrites the oldest | allocates twice the room | the code drops the oldest |
| How it fails | it cannot | the allocator runs out, hours later | at start-up, if the heap is too small |

Read the last row twice. The `Vec` is the only one of the three whose failure depends
on how long the device has been running. A Lab Monitor that keeps every reading at
10 Hz needs another 8 KiB every 100 seconds, and the 64 KiB heap here runs out after
4,096 readings, under seven minutes: growing past them needs a 64 KiB buffer, the size
of the whole heap, while the old 32 KiB one still exists. On a desktop that would be a
slow leak; on the chip it is a panic at an unpredictable moment. The peak line adds a
second lesson: the heap needed 12,800 bytes at one point to hold 8,704, because the old
4 KiB buffer and the new 8 KiB one existed together during the last growth. A heap must
be sized for its peaks, not its averages.

The last lines show the heap shrinking when the `Vec` is dropped, and the static
staying, as statics do:

```text
after dropping the Vec: heap 512 bytes
burst: 2048 bytes of readings at 0x3fc8b550 (internal RAM, statics)
burst: 256 readings, 21.71 °C to 22.28 °C, mean 22.00 °C
ch08_static_vs_heap: done
```

The S31 prints the same lines with its own addresses: the same capacities, the same
heap figures, the same summaries. Allocation is chip-independent logic too.

### Testing the logic on the host

`HistoryConfig` and `Summary` know nothing about chips or allocators, so their tests
run on your computer:

```sh
cd code/firmware && cargo +stable test -p ch08-memory-logic
```

```text
running 6 tests
test tests::a_window_holds_one_reading_per_period ... ok
test tests::a_zero_period_is_refused ... ok
test tests::a_history_over_its_budget_is_refused ... ok
test tests::the_mean_rounds_toward_zero ... ok
test tests::a_summary_does_not_care_where_the_readings_live ... ok
test tests::an_empty_history_has_no_summary ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

One of them summarizes a slice, a `Vec` and a `VecDeque` holding the same readings and
expects one answer: the same property the firmware relies on when it summarizes a
static ring and two heap collections. Chapter 10 builds on these tests.

### When the book allocates

The book's rule, from its plan, is that drivers, channels and tasks never allocate:
their sizes are known, and static memory cannot fail. A heap appears where something
really varies in size, or where a crate needs one:

| Where | Why a heap |
| --- | --- |
| Wi-Fi and BLE (Chapters 18–20) | esp-radio's drivers require one |
| LVGL (Chapters 16–17) | oxivgl's callbacks and flush pipeline, a few hundred bytes; LVGL's widgets live in a static pool of its own |
| Large panels (Chapter 14) | a framebuffer is too large for internal RAM, so it goes to PSRAM |
| JSON and MQTT (Chapter 19) | `serde_json` with `alloc`, compared with `serde-json-core` without it; rust-mqtt's buffer for each packet it receives |

Each of those chapters says why its heap is there and how large it is.

## Fragmentation and failed allocation

A heap can fail in two ways. It can be full. Or it can have enough free bytes in total,
but no single free block large enough for the request: it is *fragmented*. The second
is the one that surprises desktop programmers, because a desktop's virtual memory and
large heaps make it rare. A small heap that lives for months makes it likely.

### `ch08_fragmentation`

The second program makes a deliberately small heap, 8 KiB, and fragments it. It
allocates with a helper that reports failure as a value instead of aborting:

```rust
/// A buffer of `len` bytes on the heap, or the reason there is none.
fn try_buffer(len: usize) -> Result<Box<[u8]>, alloc::collections::TryReserveError> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len)?;
    buffer.resize(len, 0xa5);
    Ok(buffer.into_boxed_slice())
}
```

`try_reserve_exact` asks the allocator for room and returns a `TryReserveError` if it
gets none, where `Vec::with_capacity` would abort. The program fills the heap with
512-byte blocks, keeping them in a `heapless::Vec` so that the list itself is not on
the heap:

```rust
let mut blocks: heapless::Vec<Option<Box<[u8]>>, MAX_BLOCKS> = heapless::Vec::new();
while let Ok(block) = try_buffer(BLOCK) {
    if blocks.push(Some(block)).is_err() {
        break;
    }
}
println!("filled: {} blocks of {BLOCK} bytes", blocks.len());
print_heap("filled");
```

then frees every other block and asks for 1 KiB:

```rust
// Free every other block: half the heap is free again, in holes of BLOCK bytes.
blocks.iter_mut().step_by(2).for_each(|block| *block = None);
print_heap("every other block freed");
match try_buffer(WANTED) {
    Ok(_) => println!("{WANTED} bytes: allocated"),
    Err(error) => println!("{WANTED} bytes: {error}"),
}
```

then frees the rest and asks again:

```rust
// Free the rest: neighboring holes merge, and the same request succeeds.
blocks.clear();
print_heap("all blocks freed");
if let Ok(buffer) = try_buffer(WANTED) {
    println!(
        "{WANTED} bytes: allocated, {} bytes used",
        esp_alloc::HEAP.used()
    );
    drop(buffer);
}
```

On the S3:

```sh
tools/fw.py s3 run -p ch08-memory --bin ch08_fragmentation -- --max-seconds 1
```

```text
ch08_fragmentation: on the esp32s3
filled: 16 blocks of 512 bytes
filled: 8192 bytes used, 0 free
every other block freed: 4096 bytes used, 4096 free
1024 bytes: memory allocation failed because the memory allocator returned an error
all blocks freed: 0 bytes used, 8192 free
1024 bytes: allocated, 1024 bytes used
```

Sixteen blocks fill the 8 KiB exactly: the LLFF allocator keeps its bookkeeping inside
the free blocks themselves, so an allocated block costs only its own bytes. After every
other block is freed, half the heap is free, 4,096 bytes, yet a request for 1,024 fails,
because the free space is eight holes of 512 bytes with a live block between each two.
Once the live blocks are gone, the allocator merges neighboring holes back into one
free block, and the request succeeds. The allocator cannot move live blocks to make
room: Rust's references point at them, and nothing could update those.

On a device, the pattern that fragments a heap is mixing lifetimes: short-lived
allocations between long-lived ones. A buffer that lives for a second, allocated
between two that live forever, leaves a hole the size of the buffer when it goes, and
only a request that fits the hole can use it. The strategies follow from that:

- **Allocate what lives forever at start-up, first**, and keep it. Exercise 5 does this
  for the 1 KiB buffer.
- **Use fixed-size blocks** for things that come and go. Blocks of one size never leave
  a hole another block cannot use. `heapless` has a `pool` module for this, and a
  `heapless::Vec` of buffers, as in `ch08_fragmentation`, is a pool you write yourself.
- **Separate lifetimes into separate regions**, or give a crate that allocates a lot
  a heap of its own, so that its churn cannot fragment the memory of the rest.
- **Check budgets before allocating**, as `HistoryConfig` does, so that a request that
  can never fit fails at once with a message.

### What a failed allocation does

The program's last step asks for 16 KiB, twice the heap, the ordinary way:

```rust
// An infallible allocation that cannot succeed: Rust's allocation error
// handler panics, and on a chip a panic ends the program. `black_box` keeps
// the optimizer from removing an allocation that nothing reads.
let too_big = 16 * 1024;
println!("asking for {too_big} bytes without try_reserve");
let buffer: Vec<u8> = black_box(Vec::with_capacity(too_big));
println!("not reached: {} bytes", buffer.capacity());
```

```text
asking for 16384 bytes without try_reserve
====================== PANIC ======================
memory allocation of 16384 bytes failed
```

When an infallible allocation fails, `alloc` calls its *allocation error handler*. In a
`no_std` program the default handler panics with the message above, and the panic
location points into `alloc`'s source (`alloc/src/alloc.rs`). On a desktop, the same
failure aborts the process with a similar message. On the chip, the panic handler
prints the backtrace and stops, as in Chapter 2, and the device does nothing more until
it is reset. Chapter 23 shows how to reset and record why.

Fallible allocation is spread over the collections' methods: `try_reserve` and
`try_reserve_exact` on `Vec`, `VecDeque` and `String`, and the like. `Box::try_new`
and its relatives are still unstable in Rust 1.100, so to box a value fallibly, reserve
a `Vec` and convert it, as `try_buffer` does. Use the fallible forms where running out
is an expected condition, such as a request from the network whose size you do not
control. Where running out means a bug in your sizing, the panic
is the right answer, and a test that finds it before the device does is better still.

`black_box` in the snippet is there because of something the S31's build did in the
book's first version of this program, without it. The `Vec` was created and its
capacity printed, but nothing was ever written to it, and LLVM is allowed to remove an
allocation whose memory is never used, and to assume it succeeded. The S31's build did
exactly that: it printed "not reached: 16384 bytes" from an 8 KiB heap. The S3's build
kept the allocation and panicked. Benchmarks and experiments with allocations need
`black_box` or real use of the memory, or the optimizer measures nothing.

## PSRAM

Internal RAM is fast and small. PSRAM, pseudo-static RAM, is the opposite: several
megabytes of DRAM with its refresh handled inside the chip, connected over a serial
memory bus, and mapped into the address space through the same MMU and cache as the
flash. The S3's modules carry it as a separate chip, often octal (eight data lines);
the ESP-Mosaico's S31 has 16 MiB in the package. To the CPU it looks like ordinary
memory at a fixed address. Every access goes through the data cache: a hit costs the
same as internal RAM, a miss fetches a whole cache line over the bus.

That makes PSRAM the place for large buffers that are read and written in order:
framebuffers, audio buffers, images, a log that is appended to. It is the wrong place
for small, hot data scattered over memory, where most accesses would miss.

> [!NOTE]
> **S31:** Everything in this chapter runs on both chips, PSRAM included: esp-hal
> 1.3.0's S31 PSRAM driver works in esp32sim on `--board mosaico`, the only S31 board
> with PSRAM. This was the PSRAM part of the book's Trial T2.

### `ch08_psram`

The third program adds PSRAM to the heap as a second region. The size comes from a
constant per chip, the only board-specific line of the program:

```rust
/// The board's PSRAM. esp-hal can read the size from the PSRAM chip's mode
/// register MR2, which is right for the S3's modules (and for esp32sim's
/// `--psram-mb 4`, `8` or `16`). The ESP-Mosaico's 16 MiB are named here,
/// because esp32sim's S31 answers MR2 with a smaller size than the board has.
#[cfg(feature = "s3")]
const PSRAM_SIZE: PsramSize = PsramSize::AutoDetect;
#[cfg(feature = "s31")]
const PSRAM_SIZE: PsramSize = PsramSize::Size(16 * 1024 * 1024);
```

Then the regions, internal first:

```rust
// The internal heap first: the global allocator tries regions in the order
// they were added, so small allocations stay in fast internal RAM.
esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 64 * 1024);

// Then the PSRAM: the driver sets up the PSRAM chip and maps it into the
// address space, and its whole range becomes the second region.
let config = PsramConfig {
    size: PSRAM_SIZE,
    ..PsramConfig::default()
};
let psram = Psram::new(peripherals.PSRAM, config);
let (start, size) = psram.raw_parts();
esp_alloc::psram_allocator!(&psram);
let map = MemoryMap::new(start.addr()..start.addr() + size);
println!("PSRAM: {size} bytes mapped at {start:p}");
println!("{}", esp_alloc::HEAP.stats());
```

`Psram::new` takes the `PSRAM` peripheral, which makes it a singleton like every other
driver (Chapter 3). It configures the memory controller and the PSRAM chip, maps the
PSRAM into the address space, and records the range, which `raw_parts` returns. With
`AutoDetect` it first reads the chip's size from its mode register MR2. The macro form
`psram_allocator!(&psram)` adds that range to `HEAP` as a region with the `External`
capability. (The other form, `psram_allocator!(peripherals.PSRAM, esp_hal::psram)`,
creates the driver with the default configuration and does the same.)

Run it with 8 MiB of PSRAM on the S3, like an S3 module with "R8" in its name:

```sh
tools/fw.py s3 run -p ch08-memory --bin ch08_psram -- --psram-mb 8 --max-seconds 5
```

```text
ch08_psram: on the esp32s3
PSRAM: 8388608 bytes mapped at 0x3c020000
HEAP INFO
Size: 8454144
Current usage: 0
Max usage: 0
Total freed: 0
Total allocated: 0
Memory Layout:
Internal | ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░ | Used: 0% (Used 0 of 65536, free: 65536)
External | ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░ | Used: 0% (Used 0 of 8388608, free: 8388608)
```

and on the ESP-Mosaico:

```sh
tools/fw.py s31 run -p ch08-memory --bin ch08_psram -- --board mosaico --max-seconds 5
```

```text
ch08_psram: on the esp32s31
PSRAM: 16777216 bytes mapped at 0x50000000
```

On the S31 the PSRAM starts at `0x5000_0000`, its own window, as Chapter 2's map
showed. On the S3 it starts at `0x3c02_0000`, inside the data window where `.rodata`
lives: esp-hal maps PSRAM's pages after the pages the flash already uses, two of 64 KiB
here. You cannot tell flash from PSRAM by the window on the S3, which is why
`MemoryMap` takes PSRAM's range from the driver and checks it first.

> [!NOTE]
> **Emulator:** esp-hal sizes PSRAM from MR2, and esp32sim answers MR2 with the size
> it emulates on the S3 when `--psram-mb` is 4, 8, 16, 32 or 64. Its default, 2 MiB,
> has no MR2 code, so esp-hal sees the register's reset value, 8 MiB, and maps 8 MiB
> of which 2 exist: in the book's check, a 3 MiB allocation ended in a
> `StoreProhibited` exception. Pass `--psram-mb 8`. With 32, esp-hal 1.3.0 panics in
> its mapping code (`cache_dbus_mmu_set failed`): the S3's 32 MiB data window cannot
> hold 32 MiB of PSRAM next to the flash's pages. On the S31, esp32sim refuses the
> accesses through which esp-hal talks to the PSRAM chip's mode registers (`MEMSPI3`,
> at `0x2050_3000`): seven with `AutoDetect`, six with a size given, and the
> end-of-run report lists them. The PSRAM
> works regardless, but the size read from MR2 is 8 MiB, so the program names the
> Mosaico's 16 MiB. Without `--board mosaico` the emulated S31 has no PSRAM, and the
> first store to `0x5000_0000` faults.

### Choosing a region per allocation

A framebuffer belongs in PSRAM whatever else is in the heap, so `ch08_psram` asks for
PSRAM by name:

```rust
// A frame in PSRAM, asked for by name: `ExternalMemory` allocates only in
// regions with the `External` capability.
let mut frame: allocator_api2::vec::Vec<u16, ExternalMemory> =
    allocator_api2::vec::Vec::with_capacity_in(SIDE * SIDE, ExternalMemory);
frame.extend((0..SIDE * SIDE).map(|index| pattern(index % SIDE, index / SIDE)));
let checksum = frame
    .iter()
    .fold(0_u32, |sum, &pixel| sum.wrapping_add(u32::from(pixel)));
println!(
    "frame: {} bytes at {}, checksum {checksum:#010x}",
    size_of_val(frame.as_slice()),
    map.place(frame.as_slice())
);
```

`ExternalMemory` is a zero-sized allocator from esp-alloc that allocates in `HEAP`'s
regions with the `External` capability only. `InternalMemory` and `AnyMemory` do the
same for internal RAM and for any region. To hand an allocator to a collection, Rust
has the `Allocator` trait and `Vec::new_in`, but they are unstable. The crate
`allocator-api2` provides the same trait and its own `Vec` and `Box` that take an
allocator, on stable Rust, and esp-alloc implements its trait. The catch is that
`allocator_api2::vec::Vec` is a different type from `alloc::vec::Vec`: a function that
takes `&Vec<u16>` will not accept it. Pass slices (`frame.as_slice()`) and the
difference rarely shows.

For everything else, the global allocator decides:

```rust
// The global allocator, as `Box` and `Vec` use it: a small allocation fits
// the internal region; one larger than that whole region goes to PSRAM.
let small = Box::new([0_u8; 64]);
let large: Vec<u8> = black_box(Vec::with_capacity(96 * 1024));
println!("small Box: {}", map.place(small.as_slice()));
println!("large Vec: {}", map.place(large.as_slice()));
```

```text
frame: 460800 bytes at 0x3c020000 (PSRAM), checksum 0xb3bf8b00
small Box: 0x3fcdb700 (internal RAM, reclaimed from the bootloader)
large Vec: 0x3c090800 (PSRAM)
```

The frame filled 450 KiB of PSRAM. The small `Box` went to the internal region, the
first added, and the 96 KiB `Vec`, too large for the 64 KiB internal region, went on to
PSRAM by itself, right after the frame. That fallback is convenient and dangerous at
the same time. Convenient, because a large allocation works without changes to the
code. Dangerous, because a hot data structure can end up in slow memory without anyone
deciding it, once the internal region happens to be full. Exercise 4 adds the regions
in the other order and watches every allocation go to PSRAM.

> [!IMPORTANT]
> On the ESP32, ESP32-S2 and ESP32-S3, atomic instructions do not work correctly on
> memory in PSRAM, as esp-alloc's documentation warns. Nothing that contains an atomic
> may be allocated there: no `Arc`, no `AtomicU32`, no type with an atomic field. With
> PSRAM in the global allocator, an `Arc` can land in PSRAM through the fallback
> above. Keep such values static, or allocate them with `InternalMemory`.

### Why PSRAM is slower

The program times the same work, writing 32 KiB and reading it back, on a buffer in
internal RAM and one in PSRAM:

```rust
// The same work on 32 KiB of internal RAM and 32 KiB of PSRAM.
let mut fast: allocator_api2::vec::Vec<u32, _> =
    allocator_api2::vec::Vec::with_capacity_in(TIMED_WORDS, InternalMemory);
fast.resize(TIMED_WORDS, 0);
let mut slow: allocator_api2::vec::Vec<u32, _> =
    allocator_api2::vec::Vec::with_capacity_in(TIMED_WORDS, ExternalMemory);
slow.resize(TIMED_WORDS, 0);
for (name, buffer) in [("internal RAM", &mut fast[..]), ("PSRAM", &mut slow[..])] {
    let (micros, sum) = time_fill(buffer);
    println!("32 KiB written and read in {name}: {micros} us (sum {sum:#x})");
}
```

```text
32 KiB written and read in internal RAM: 512 us (sum 0x1fff000)
32 KiB written and read in PSRAM: 512 us (sum 0x1fff000)
```

The two numbers are equal, because esp32sim does not time the cache. On a board, a
cache miss on PSRAM reads a whole line over a serial bus, at a fraction of the CPU's
speed. Sequential access, as here, misses once per line and then hits for the rest of
it; random access misses far more often; and writes must be written back to PSRAM when
their lines leave the cache. How much slower PSRAM is depends on the access pattern,
the bus width and clock, and the cache's size. For this sequential fill, the first
board the book's programs ran on gave nearly equal times again, both slower than the
emulated ones (the note at the end of "On a board" has them); a scattered order is
where PSRAM should fall behind. Measure on your board, with this program.

> [!NOTE]
> **Emulator:** esp32sim models the caches functionally: the MMU maps pages and PSRAM
> holds its data. It does not model cache lines or their timing (its
> `docs/esp32s31.md` says so for the S31: "functional caches, no cache-line timing"),
> so emulated time charges an instruction the same whether its data is in internal RAM
> or in PSRAM. Use the emulator to check where buffers are and
> that they hold the right data; use a board for anything about speed.

The S31 ran the same code in 282 µs on both buffers, against 512 µs on the S3. Do not
read a chip comparison into that either: emulated time counts instructions at each
chip's clock, 320 MHz and 240 MHz, and the two compilers produced different loops.

## DMA-capable memory

DMA, direct memory access, lets a peripheral move data to or from memory while the CPU
does something else: an SPI controller streaming a framebuffer to a display, an I²S
controller filling an audio buffer. Chapter 11 sets up the first DMA transfer. The
memory side is worth knowing now, because it constrains where buffers can live.

A DMA engine does not go through the CPU's cache, and it cannot reach every address.
Internal RAM is always reachable. PSRAM is reachable on both of the book's chips
(esp-hal's chip metadata says so with `dma_can_access_psram`), with extra rules: a DMA
transfer reads and writes PSRAM directly, while the CPU may hold some of the same bytes
in its cache. Before a DMA engine reads a buffer, the CPU's cached writes must reach
PSRAM, and after a DMA engine writes one, the CPU's cached copy must be discarded. The
cache does both in whole lines. If a line held part of your buffer and part of
something else, discarding it would also throw away the CPU's latest writes to the
something else. So a DMA buffer in PSRAM must start and end on cache-line boundaries.

esp-alloc has two allocators that take care of this:

```rust
// Buffers a DMA engine may use: the allocator rounds their alignment and
// size up to what the DMA needs in internal RAM, and to whole cache lines
// in PSRAM. Each takes what it was asked for, plus that rounding.
let used = esp_alloc::HEAP.used();
let dma_internal: allocator_api2::vec::Vec<u8, _> =
    allocator_api2::vec::Vec::with_capacity_in(
        DMA_BYTES,
        DmaCompatibleInternalMemory,
    );
let internal_taken = esp_alloc::HEAP.used() - used;
let dma_external: allocator_api2::vec::Vec<u8, _> =
    allocator_api2::vec::Vec::with_capacity_in(
        DMA_BYTES,
        DmaCompatibleExternalMemory,
    );
let external_taken = esp_alloc::HEAP.used() - used - internal_taken;
let buffers = [
    ("internal", dma_internal.as_slice(), internal_taken),
    ("external", &dma_external, external_taken),
];
for (name, buffer, taken) in buffers {
    let place = map.place(buffer);
    println!(
        "DMA buffer, {name}: {place}, {taken} bytes, address mod 64 = {}",
        place.address % 64
    );
}
```

```text
DMA buffer, internal: 0x2f06cff0 (internal RAM, reclaimed from the bootloader), 1000 bytes, address mod 64 = 48
DMA buffer, external: 0x50088800 (PSRAM), 1024 bytes, address mod 64 = 0
```

Both asked for 1,000 bytes. `DmaCompatibleExternalMemory` rounds the alignment and the
size up to 64 bytes on the S3 and the S31, the largest cache line it assumes for them,
so the buffer took 1,024 bytes and starts on a 64-byte boundary. Internal RAM is not
behind a cache on either chip, so `DmaCompatibleInternalMemory` only needs 4-byte
alignment: on the S31 its buffer starts 48 bytes past a 64-byte boundary, and takes the
1,000 bytes asked for. (On the S3 it happened to start on one.) Static buffers for DMA
are covered in Chapter 11, where esp-hal's own buffer types and macros take care of
the same rules.

## Putting it together: the Lab Monitor's memory budget

The Lab Monitor will hold sensors, a display, a network stack and a user interface.
This chapter gives it a budget to fill, with the numbers measured above:

| Memory | ESP32-S3 | ESP32-S31 (Mosaico) | Holds |
| --- | --- | --- | --- |
| Main RAM | 333.75 KiB | 435.9 KiB | statics, task pools, driver state, and the stack: whatever is left |
| Reclaimed RAM | 64 KiB | 64 KiB | the internal heap: the radio's buffers, oxivgl's callbacks, small buffers |
| PSRAM | 8 MiB (module dependent) | 16 MiB | framebuffers (450 KiB each at 480 × 480), large histories, images |
| Flash | 4 MiB in the book's images | 4 MiB in the book's images | code, constant tables, fonts, settings (Chapter 21) |

and a policy for each piece:

- **The history** behind a chart is a `HistoryBuf` in a static when its length is fixed
  by the design, or a `VecDeque` allocated once at start-up when it comes from
  settings, checked against a budget first. Never a `Vec` that keeps everything.
- **Tasks** keep their buffers in their futures, so the buffers are counted in `.bss`;
  `nm` shows what each pool costs.
- **The internal heap** goes in the reclaimed RAM, sized for its peak, and allocations
  that must stay internal (anything with an atomic, on the S3) ask for
  `InternalMemory`.
- **Framebuffers** go to PSRAM by name, with `DmaCompatibleExternalMemory` when a
  display's DMA reads them.
- **Fallible allocation** where sizes come from outside; panics where they come from
  the code.

The chapters that follow fill in this table, and each one that adds a heap says why it
allocates and how much.

## On a board

Check what your board has before you size anything. Espressif's S3 modules carry it in
their names: an ESP32-S3-WROOM-1-N16R8 has 16 MB of flash and 8 MB of PSRAM. Run
`ch08_psram` with `AutoDetect` and compare the size it prints with the module's
datasheet. The S3's octal PSRAM bus takes GPIO 33 to 37 (Espressif's module datasheets
list 35, 36 and 37 as unavailable on such modules), so those pins are not free; the
board's schematic shows which pins the PSRAM takes.

Then measure what the emulator cannot: run `ch08_psram` and compare the two timing
lines. Change `time_fill` to visit the words in a scattered order (a step of 1,031
words modulo the length, say), and compare again. The gap between sequential and
scattered access in PSRAM is the cache at work, and it tells you which of your buffers
can live in PSRAM without hurting.

Finally, a board has the stack guard that esp32sim lacks. If you shrink the stack in
Exercise 1 far enough to overflow it, a board panics with a message about the stack
guard where the emulator corrupts memory silently.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), an
> ESP32-S3-WROOM-1 with 8 MB of PSRAM, `ch08_static_vs_heap` and `ch08_fragmentation`
> printed exactly what esp32sim prints. `ch08_psram` found all 8 MiB of PSRAM, mapped it
> at the same address, and placed every buffer where the emulator did. Its two timing
> lines read 730 µs in internal RAM and 717 µs in PSRAM, against 512 and 512: slower
> than the emulated figure, and still about equal, because a sequential fill misses the
> cache once per line. The scattered order and the stack guard have not been tried on
> the board yet.

## Common pitfalls

- **A large local in a task.** It lives in the task's static pool for the whole run,
  even when the task is idle. Check the pool's size with `nm`.
- **A heap in `.bss` by accident.** `heap_allocator!(size: N)` without
  `#[ram(reclaimed)]` takes N bytes from the main stack.
- **`StaticCell::init` with a large value.** The value is built before it is moved into
  the static, on the stack or in a future. Use `ConstStaticCell` for values a `const fn`
  can build.
- **A `Vec` that only grows.** It works in a test and fails after hours. Bound every
  collection, by its type or by your code.
- **Sizing a heap for the average.** Growth copies need the old and the new buffer at
  once; the peak is what must fit.
- **Freed bytes that cannot be used.** Mixed lifetimes fragment a heap. Allocate the
  long-lived things first.
- **An allocation the optimizer removed.** An experiment that never touches the memory
  it allocates may measure nothing. Use `black_box`.
- **Atomics in PSRAM on the S3.** An `Arc` or a channel allocated there misbehaves. Keep
  them internal.
- **Trusting emulated time for memory speed.** esp32sim has no cache timing; PSRAM looks
  as fast as internal RAM.
- **`--psram-mb` left at its default on the S3.** esp-hal maps 8 MiB of the emulated
  2 MiB. Pass a size MR2 can express: 4, 8 or 16.

## Summary

- A firmware's memory has a few places: flash for code and immutable data, `.data` and
  `.bss` for statics and task pools, the main stack, heap regions, and PSRAM. All their
  sizes are known before the program runs.
- A task's future, with every local it keeps across an `.await`, lives in a static
  pool. Plain function calls use the main stack, which is whatever `.bss` leaves.
  `nm -C -S --size-sort` shows what each costs.
- `StaticCell` and `ConstStaticCell` hand out `&'static mut` once, without `unsafe`.
  `heapless` collections carry their capacity in their type, and their failure to push
  is a value you handle.
- `#[ram]` places functions in RAM and statics in low-power RAM, persistent or zeroed
  memory, or the bootloader's reclaimed RAM, 64 KiB on either chip.
- `esp_alloc::heap_allocator!` adds a region to the global allocator `HEAP`;
  `HEAP.stats()` reports usage, and its peak with `internal-heap-stats`. The algorithm
  is LLFF or TLSF, chosen with `ESP_ALLOC_CONFIG_HEAP_ALGORITHM`.
- Heaps fragment when lifetimes mix. Fallible methods such as `try_reserve_exact`
  report failure; infallible allocation panics through the allocation error handler.
- `Psram::new` maps PSRAM, `psram_allocator!` adds it as an `External` region, and
  `ExternalMemory`, `InternalMemory` and the DMA-compatible allocators choose a region
  per allocation through `allocator-api2`. The global allocator tries regions in the
  order they were added.
- PSRAM is slower behind its cache, and atomics fail in it on the S3. esp32sim models
  where data is, not how long it takes to get there.

## Exercises

1. **A bigger burst.** Change `BURST` in `ch08_static_vs_heap` from 256 to 1,024. Before
   you build, predict the new size of `burst::POOL` and how much smaller the main stack
   gets. Then check both with `nm` (the stack is the distance between the symbols
   `_stack_end` and `_stack_start`).
   *Hint:* the pool held the array plus 128 bytes; the stack loses what `.bss` gains.

2. **A chart over budget.** Set `CHART`'s `window_ms` to 60,000 and run the program.
   What does it print? Then change `main` so that a configuration over budget falls
   back to the largest window that fits, with a line saying so, instead of panicking.
   Run `nm` on the panicking build first: where did the `burst` task go?
   *Hint:* the budget divided by `size_of::<Reading>()` is the largest capacity. And
   `CHART` is a `const`, so the compiler can evaluate `capacity` while building, see
   that it always fails, and drop everything after the panic.

3. **The other algorithm.** Run `ch08_fragmentation` with
   `ESP_ALLOC_CONFIG_HEAP_ALGORITHM=TLSF` set in your shell (esp-alloc rebuilds). How
   many blocks fit now, how many bytes does each take, and how large is the heap as
   `HEAP.stats()` reports it? Does fragmentation still stop the 1 KiB request?
   *Hint:* divide the bytes used after filling by the number of blocks; TLSF keeps a
   header with every block, where LLFF keeps its records inside the free blocks.

4. **Regions in the other order.** In `ch08_psram`, move the `heap_allocator!` line
   after `psram_allocator!` and run the program. Where do the small `Box`, the large
   `Vec` and the two DMA buffers go now? Which of them still land in internal RAM, and
   why?
   *Hint:* `EspHeap` walks its regions in the order they were added; only allocators
   that ask for a capability skip a region.

5. **Long-lived first.** Change `ch08_fragmentation` so that it allocates the 1 KiB
   buffer before it fills the heap with blocks, and keeps it. Predict how many blocks
   fit, and what the heap's figures will be after every other block is freed. Run it.
   *Hint:* 8 KiB minus 1 KiB is fourteen blocks of 512 bytes; the 1 KiB request no
   longer has to come from the holes.
