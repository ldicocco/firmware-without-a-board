# Chapter 16 · LVGL from Rust

Chapters 11, 14 and 15 drew with `embedded-graphics`, which is the right tool for a
status screen: you decide what to draw and when, and the code that draws is the code
that knows what changed. A panel with a slider that follows a finger, a switch, a value
that changes ten times a second and, in the next chapter, tabs, charts and lists is a
different problem. Somebody has to keep track of which widgets exist, which ones
changed, which part of the screen they cover, which widget a finger landed on, and what
a drag means to a slider. That somebody is a GUI toolkit, and on microcontrollers the
toolkit most products use is LVGL.

LVGL is a C library. It keeps a tree of widgets, as a browser keeps its DOM, marks the
areas that changed, renders them in software into small draw buffers, and hands each
buffer to a flush function that you write for your panel. It reads input through an
input device, also yours, and it advances animations and timeouts by a tick that you
give it. Everything else happens in one function, the timer handler, which you call in
a loop. That is the whole contract, and each piece of it has a natural place in an
Embassy firmware: the flush is a task that owns the panel, the input device is fed by
Chapter 15's touch sampler, the tick is `embassy-time`, and the loop is the UI task.

The Rust side is a binding. This book uses oxivgl, which gives safe `no_std` wrappers
for LVGL 9, a flush pipeline for esp-hal and a desktop backend over SDL2. Its chip
features name only Xtensa chips, which suggests that its pipeline runs only on the S3
and that the S31 needs glue of its own. A trial run before this chapter was written
found otherwise: the same code runs on both chips, and the same panel runs in a window
on your computer. What the chapter adds is the part no binding can know: how strips
reach Chapter 14's two panels, and how LVGL's one task talks to the rest of the
firmware.

**In this chapter you will learn:**

- what LVGL does in a frame: a widget tree, draw buffers, a flush, an input device, a
  tick and a timer handler
- which Rust bindings exist for LVGL, and why the book uses oxivgl, pinned exactly
- how LVGL's C sources are built for each chip, and what the build needs on your machine
- where LVGL's memory comes from: its own pool, the draw buffers, the Rust heap and
  PSRAM
- how to run LVGL in one Embassy task, with the flush and touch on an interrupt executor
- how to connect LVGL to Chapter 14's panels and Chapter 15's touch, byte order included
- how to iterate on a panel on the desktop and confirm it in the emulator

## What runs where

Every run on a chip in this chapter is emulated, in esp32sim 0.5.0, on the board the
table names.

| Program | ESP32-S3 | ESP32-S31 | Computer |
| --- | --- | --- | --- |
| `ch16_lvgl_hello` | `waveshare-lcd4b`: RGB panel, GT911 | `mosaico`: CO5300, CST9220 | no |
| `ch16_widgets` | `waveshare-lcd4b` | `mosaico` | `ch16-desktop`, in an SDL2 window |

LVGL runs on both chips, through the same binding, with the same UI code: that trial,
T4 (`code/firmware/trials/t4-lvgl`), shaped this chapter. Three crates hold the code:

- `ch16-lab-ui` is the Lab Monitor's first LVGL panel, with no chip in it: the panel,
  the messages between the sensor task and the UI task, and the sensor that the panel's
  settings change. It builds for both chips and for your computer.
- `ch16-lvgl` is the glue between LVGL and Chapter 15's two boards, and the two
  programs.
- `code/desktop` is a workspace of its own, for your computer, with `ch16-desktop`: the
  same panel in a window, with the mouse as the finger.

## LVGL in one frame

Start with what LVGL does, before any Rust. Three ideas carry most of it.

**A retained widget tree.** You create widgets once: a label, a button, a slider. Each
is an object in LVGL's memory, with a parent, a position, styles and state (pressed,
checked, disabled). The screen is the root of the tree. You never draw a widget
yourself. You change it, for example by setting a label's text, and LVGL remembers that
the area the label covers must be drawn again. `embedded-graphics` is the opposite, an
immediate mode: nothing is remembered, and what you draw is what you get.

**Partial rendering into draw buffers.** LVGL does not need a framebuffer. It renders
into a draw buffer of a few rows, sends the buffer to the panel, and renders the next
rows into a second buffer while the first is on its way. A 480 × 480 panel at two bytes
a pixel needs 450 KiB for a full frame; this chapter's draw buffers are 40 rows each,
37.5 KiB.

**One timer handler.** Everything LVGL does over time is a timer inside it: the refresh
that redraws what changed, every 33 ms in this book's configuration; the input device's
read, at the same period; animations; a long press's timeout. `lv_timer_handler` runs
the timers that are due and returns how long until the next one. Your firmware calls it
in a loop, and in between it sleeps.

One refresh, then, goes like this. Say a touch moved a slider's knob, and the slider's
value label changed:

1. During the input read, LVGL asks the input device where the finger is. It finds the
   widget under it, sends it a `PRESSING` event, and the slider moves its knob and
   reports `VALUE_CHANGED`, to which your code answers by setting the label's text.
   Each change invalidates an area: the knob's old and new places, the label's.
2. In the refresh, LVGL joins the invalid areas, and for each one renders every widget
   that overlaps it, back to front, in strips as tall as the draw buffer.
3. After each strip, LVGL calls the **flush callback** with the strip's area and the
   buffer. The callback starts sending the pixels to the panel and returns.
4. LVGL renders the next strip into the other buffer. Before it touches the first one
   again, it calls the **flush wait callback**, which returns once the panel has the
   pixels.

Steps 3 and 4 are where the panel comes in, and step 1 is where touch comes in. The
rest is LVGL's.

Two more pieces finish the contract. A **tick** tells LVGL the time in milliseconds,
which it needs for its timers and for a long press. And the **pool**: LVGL allocates
widgets, styles and text from a memory pool of its own, unless you tell it to use
another allocator.

## Bindings, and why oxivgl

There are three ways to call LVGL from Rust:

- **The `lvgl` crate** (0.6.2) binds LVGL 8 and is not maintained at the pace LVGL
  moves. LVGL 9 changed the display and input APIs, so its examples do not carry over.
- **Raw bindings**, generated by bindgen from LVGL's headers. Everything is `unsafe`,
  and each widget's lifetime is yours to track, which is exactly the bookkeeping a
  binding should do.
- **oxivgl** (0.9.2) binds LVGL 9.5 with safe wrappers: widgets that delete their LVGL
  object when dropped, styles that live as long as the widgets using them, events as
  values, a `View` trait for a screen, a flush pipeline for esp-hal and an SDL2 backend
  for the desktop. Its `oxivgl-sys` crate builds LVGL itself. The author of this book
  ships LVGL 9.5 through oxivgl on a real S3 board.

The book uses oxivgl. It is pre-1.0 and says that it is not API-stable, so the workspace
pins both crates exactly:

```toml
# LVGL 9.5 (Chapters 16 and 17), pinned exactly: oxivgl is pre-1.0 and says it
# is not API-stable. `oxivgl-sys` compiles LVGL's C sources for the chip.
oxivgl = { version = "=0.9.2", default-features = false }
oxivgl-sys = { version = "=0.2.6", default-features = false }
```

The `=` matters. Without it, `cargo update` would take any later 0.9 release, and a
crate that is not API-stable may rename in one what this chapter calls. Appendix C
keeps a list of what changed between the versions the book has met.

oxivgl does not wrap everything. When it lacks a call, `oxivgl-sys` has it, unsafe and
raw. This chapter needs one: `lv_mem_monitor`, which reports how much of LVGL's pool is
in use. The wrapper is small, and its safety comment says what the caller promises:

```rust
/// LVGL's pool, as `lv_mem_monitor` reports it: its size, what is in use now,
/// and the most that ever was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pool {
    pub size: usize,
    pub used: usize,
    pub peak: usize,
}

/// Reads LVGL's pool. Call it from the UI task, like everything that touches LVGL.
pub fn pool() -> Pool {
    let mut monitor = oxivgl_sys::lv_mem_monitor_t::default();
    // SAFETY: `lv_mem_monitor` only fills in `monitor`. LVGL is single-threaded,
    // and the caller is the UI task, the only one that calls into it.
    unsafe { oxivgl_sys::lv_mem_monitor(&mut monitor) };
    Pool {
        size: monitor.total_size,
        used: monitor.total_size.saturating_sub(monitor.free_size),
        peak: monitor.max_used,
    }
}
```

One thing to check before you ship a product with oxivgl 0.9.2: its manifest says `MIT
OR Apache-2.0`, but twelve files in the published package carry the header
`SPDX-License-Identifier: GPL-3.0-only`, among them its build script, `src/draw_buf.rs`
and `src/widgets/canvas.rs`, which every firmware compiles. That is most likely an
oversight in a fast-moving crate, but a license is not something to guess about: ask
upstream, or keep your own fork's headers clear, before a product depends on it.

## Building LVGL's C for the chip

Adding oxivgl to a firmware crate brings a C library into a Rust build. Here is what
happens on the first `tools/fw.py s31 run -p ch16-lvgl ...`:

1. `oxivgl-sys`'s build script downloads LVGL 9.5.0's sources from GitHub as a tarball,
   checks its SHA-256 against the one it was published with, and keeps it in the build
   directory, so the next build in that target directory does not download it again.
2. It applies six patches of oxivgl's to LVGL's sources, then compiles LVGL with the
   `cc` crate for the target, using your `lv_conf.h`, and archives the objects into
   `liblvgl.a`.
3. It runs bindgen over LVGL's headers to generate the Rust declarations.
4. oxivgl's own build script converts three images that its examples use into C, with
   LVGL's Python converter, and compiles them too.

That is about a minute on the first build, and nothing on the next. It also means the
build needs four things that a pure Rust firmware does not:

- **An `lv_conf.h`.** LVGL's configuration is a C header, and `DEP_LV_CONFIG_PATH`
  names the directory that holds it. The firmware workspace sets it for every crate:

  ```toml
  # The directory with LVGL's `lv_conf.h`, for `oxivgl-sys`'s build script
  # (Chapter 16). It must be absolute: `relative` makes it so from this file.
  DEP_LV_CONFIG_PATH = { value = "lv-conf", relative = true }
  ```

  The path must be absolute, because the build script runs in a directory of its own;
  `relative = true` makes Cargo resolve it from the workspace.
- **Espressif's GCC for the chip**, as C compiler and archiver.
- **A libclang** for bindgen: for the S3, the one espup installed with the Rust fork;
  for the S31 and the desktop, your system's (Xcode's command-line tools on macOS,
  `libclang-dev` on Debian and Ubuntu).
- **Python 3 with the `pypng` and `lz4` packages**, for step 4. `pip install pypng lz4`
  is enough.

### One `lv_conf.h` for three targets

The book's `code/firmware/lv-conf/lv_conf.h` started as oxivgl's example configuration.
Its first change is the test that tells a chip from the desktop:

```c
/* On a chip (the S3 is Xtensa, the S31 RISC-V) or on the desktop. oxivgl's own
 * file tests __xtensa__ alone, which would build the S31 as a desktop. */
#if defined(__xtensa__) || defined(__riscv)
#define BOOK_ON_CHIP 1
#else
#define BOOK_ON_CHIP 0
#endif
```

oxivgl's file tests `__xtensa__` alone. On the S31 that test is false, so the S31 would
be built as a desktop: with LVGL's SDL2 driver, which needs SDL's headers, and a pool
for a computer. The other changes are smaller: only the Montserrat sizes the book uses
(14, 20, 28 and 48 pixels, and 32 for Chapter 17's round face), warnings only in LVGL's
log, no performance overlay, a refresh every 33 ms, and the dark variant of the default
theme, since the Lab Monitor is light on black.

### The C compiler and the archiver

The `cc` crate picks a C compiler from the target's name, and for both chips its guess
is wrong. For `riscv32imafc-unknown-none-elf` it looks for `riscv32-unknown-elf-gcc`,
which nobody has installed. For `xtensa-esp32s3-none-elf` it may pick a compiler that
emits big-endian Xtensa, which then fails to link. The archiver is worse, because it
fails without an error: on macOS, `cc` uses the system's `ar`, which does not know ELF
objects and writes a `liblvgl.a` of 96 bytes. The build succeeds, and the link fails
with `undefined reference to lv_init` and every other LVGL function.

The fix is to name the tools, which `cc` reads from `CC_<target>` and `AR_<target>`.
`tools/fw.py` sets them for every build, from the GCC it finds:

```python
def c_env(chip: str) -> dict[str, str]:
    """What a crate that compiles C needs (LVGL, Chapter 16): Espressif's GCC and archiver
    for the chip, since the cc crate would otherwise pick a compiler that does not exist
    (`riscv32-unknown-elf-gcc`) or emits big-endian Xtensa, and the host's `ar`, which on
    macOS drops ELF objects from the archive; on the S3, bindgen told where that GCC's C
    headers are (the S31's `oxivgl-sys` asks its GCC itself)."""
    target = CHIPS[chip]["target"].replace("-", "_")
    gcc = riscv_gcc() if chip == "s31" else shutil.which("xtensa-esp32s3-elf-gcc")
    if not gcc:
        return {}
    env = {f"CC_{target}": gcc, f"AR_{target}": gcc.removesuffix("gcc") + "ar"}
    if chip == "s31":
        return env | {"RISCV32_ESP_ELF_GCC": gcc}
    sysroot = subprocess.run([gcc, "-print-sysroot"], capture_output=True, text=True,
                             check=True).stdout.strip()
    return env | {f"BINDGEN_EXTRA_CLANG_ARGS_{target}": f"--sysroot={sysroot}"}
```

The S31's GCC comes from espup's `--esp-riscv-gcc` option or from ESP-IDF's installer
(Appendix A); `fw.py` looks on `PATH` and in `~/.espressif`, as `oxivgl-sys` does. The
S3's is the one espup installed for linking, and bindgen also needs to know where its C
headers are, which `-print-sysroot` answers.

> [!NOTE]
> **S31:** oxivgl's chip features are `esp32` and `esp32s3`, which suggests a flush
> pipeline for Xtensa only. In 0.9.2 the pipeline needs only two things
> from the chip's crates: esp-hal's `#[ram]` attribute, which puts the flush path in
> internal RAM, and esp-rtos's semaphores. Its `esp-hal` feature takes esp-hal without
> a chip, and Cargo's feature unification gives it the chip that the firmware's own
> `s31` feature chose. So `oxivgl = { features = ["esp-hal", "rtos-sem"] }` works on
> both chips, and the S31 needs no glue that the S3 does not.

To build without network access, `oxivgl-sys` also reads `LVGL_SRC_DIR`, a directory
with LVGL's sources. It uses such a tree as it is, without oxivgl's patches, so it is
for experiments, not for the book's builds. The tarball cached in the target directory
is the better way to stay offline: build once with the network, then keep the target
directory.

## Where LVGL's memory comes from

A firmware with LVGL has four kinds of memory to plan, and only one of them is the
heap.

**LVGL's pool.** LVGL allocates its widgets, their styles and their text with its own
allocator (TLSF, a fast allocator with bounded time), from a static array of
`LV_MEM_SIZE` bytes. The book sets 64 KiB on the chips:

```c
/* LVGL's built-in TLSF allocator — required for runtime memory pools
 * (lv_mem_add_pool); the CLIB backend implements them as a no-op. */
#define LV_USE_STDLIB_MALLOC    LV_STDLIB_BUILTIN
/* LVGL's own pool, for widgets, styles and text: a static array in internal RAM,
 * so its size is a hard RAM cost on the chip. The desktop has RAM to spare. */
#if BOOK_ON_CHIP
#define LV_MEM_SIZE             (64 * 1024U)
#else
#define LV_MEM_SIZE             (512 * 1024U)
#endif
```

The pool is a hard cost: 64 KiB of internal RAM, used or not. On the desktop the same
file gives LVGL 512 KiB, since a computer has it to spare. That difference has a
consequence that the pitfalls come back to: a panel that runs out of pool on the chip
runs fine on the desktop.

**The draw buffers.** Two buffers of 40 rows each, statics in internal RAM:

```rust
/// Both boards' panels: 480 × 480.
pub const WIDTH: u16 = 480;
pub const HEIGHT: u16 = 480;

/// One draw buffer: 40 rows of the panel, two bytes a pixel, 37.5 KiB.
/// (`as` widens here: `usize::from` cannot be called in a `const`.)
const BUFFER_BYTES: usize = WIDTH as usize * COLOR_BUF_LINES * 2;

/// LVGL's two draw buffers, in internal RAM: LVGL renders into one while the other
/// goes to the panel.
static BUFFERS: ConstStaticCell<LvglBuffers<BUFFER_BYTES>> =
    ConstStaticCell::new(LvglBuffers::new());
```

`COLOR_BUF_LINES` is oxivgl's constant, 40. Internal RAM is the right place: LVGL writes
every pixel of a strip at least once, often several times as it draws widgets on top
of each other, and on the S3 PSRAM is slower than internal RAM and is busy feeding the
RGB panel (Chapter 14). PSRAM is for the framebuffer that the scanout reads, not for
the buffers that LVGL renders into.

**The heap.** oxivgl allocates a little from the Rust heap: the semaphore of its flush
pipeline, closures for callbacks. LVGL's render scratch, the temporary layers it needs
for transparency and some shapes, also comes from LVGL's pool, unless you register a
second pool at run time with `oxivgl::mem`. The book does not, so the heap stays small.

**Flash.** LVGL's code and the fonts. The fonts are linked only when used.

The first program measures all of this after a few taps. On the S31:

```text
lvgl: pool 63172 bytes, 7308 in use, 8384 at most
heap: 32768 bytes of internal RAM, 156 in use, 216 at most
```

The pool is 63,172 bytes and not 65,536 because TLSF keeps its own bookkeeping in it. A
screen with a title, a button and a label used 8.4 KB of it at most, so 64 KiB leaves
room for the next chapter's dashboard, which the chapter measures again. The heap
peaked at 216 bytes, so the programs' 32 KiB heap is generous.

The linker's numbers for the S31's `ch16_lvgl_hello` against Chapter 15's
`ch15_gestures`, which draws with `embedded-graphics`:

| Section | `ch15_gestures` | `ch16_lvgl_hello` | `ch16_widgets` |
| --- | --- | --- | --- |
| `.text` and `.rodata` (flash) | 121,910 bytes | 504,978 bytes | 592,328 bytes |
| `.bss` (internal RAM, zeroed) | 22,168 bytes | 198,716 bytes | 199,084 bytes |

LVGL adds about 380 KB of code and data to the flash image, and the two larger fonts of
`ch16_widgets` another 87 KB. In internal RAM it adds 176 KB of statics: the pool, the
two draw buffers and the heap.

Flash has room for that; internal RAM is tighter, and on the S3 it costs something you
might not expect. esp-hal's linker script gives the S3's statics and the main stack one
region of 334 KiB (Appendix D), and the stack gets whatever the statics leave. The S3's
linker reports it as `.stack`: 286,236 bytes in `ch15_gestures`, 108,976 bytes in
`ch16_lvgl_hello`. A hundred kilobytes of stack is still plenty for these programs, but
it is the budget that Chapter 18's Wi-Fi and Chapter 22's second core will draw on too.
On the S31, esp-hal's RAM region is 436 KiB, and the same statics leave more room.

## One UI task

LVGL is not thread-safe. It has no locks inside, and every call into it, from creating
a widget to the timer handler, must come from the same task. In an Embassy firmware
that rule is easy to keep: one task owns LVGL completely, and no other task ever holds a
widget. Other tasks send it values; it sends them back what the user changed.

oxivgl puts that task's work behind a trait. A `View` builds its widgets in `create`,
answers LVGL's events in `on_event`, and does its periodic work in `update`:

```rust
// The shape of oxivgl 0.9.2's View, simplified: the real trait has more provided
// methods, for navigation between views and for registering events.
pub trait View {
    fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError>;
    fn on_event(&mut self, event: &Event) -> NavAction { NavAction::None }
    fn update(&mut self) -> Result<NavAction, WidgetError> { Ok(NavAction::None) }
}
```

`Ui::run(view, config)` is the loop: it waits until the flush path exists, calls
`create`, then alternates `update` (every 33 ms by default) with LVGL's timer handler
and an `embassy-time` sleep for as long as LVGL asked. It never returns. `on_event`
runs inside the timer handler, when LVGL dispatches an event that reached the screen.
The tick is oxivgl's too: it reads `embassy_time::Instant::now()`.

### Why the flush runs on another executor

The flush is where LVGL and Embassy disagree. LVGL calls the flush wait callback from C,
on the UI task's stack, and expects it to return when the strip has reached the panel.
A C callback cannot `.await`. So oxivgl's callback blocks: it waits on an esp-rtos
semaphore, which takes the whole thread off esp-rtos's run queue until the semaphore is
given. And the thread it blocks is the one the thread executor runs on, so every task on
that executor stops until the strip is sent.

That decides where the flush must run. Not on the thread executor: the flush task would
be one of the tasks that stopped, the semaphore would never be given, and the firmware
would hang on its first strip. oxivgl's answer is an `InterruptExecutor`: an executor
that polls its tasks from a software interrupt, at an interrupt priority, so that it
runs whatever the thread is doing, blocked or not. Chapter 22 covers interrupt executors
and priorities in full. Here, one of them at priority 2 runs the flush task, which
receives each strip from LVGL's flush callback through a channel, writes it to the panel
and gives the semaphore.

![The tasks of ch16_widgets and what passes between them. On the thread executor, the sensor task publishes the latest status to the UI task through a signal, and the UI task sends settings back through a channel. On an interrupt executor at priority 2, the flush task takes one strip at a time from the UI task and gives a semaphore when the panel has it, and the touch task writes the pointer state that LVGL reads.](../images/ch16-tasks.svg)

Touch goes on the same interrupt executor, for a reason of its own: Chapter 15's sampler
and the board's panel driver are created together by the board's `start`, and they share
an I²C bus on the 4-inch board. What touch passes to LVGL is oxivgl's `PointerState`,
two atomics with the latest point and whether a finger is down, which LVGL's input
device reads in its timer. Atomics need no task to be awake on the other side, so touch
keeps working while LVGL renders.

The semaphore needs a word too. esp-rtos implements semaphores for esp-radio, the Wi-Fi
and BLE driver, and only registers them when its `esp-radio` feature is on. oxivgl's
`rtos-sem` feature uses the same interface:

```toml
# `esp-hal` puts the flush path in RAM on either chip (oxivgl's `esp32s3`
# feature only picks esp-hal's chip, which `s3` below does too); `rtos-sem`
# makes the UI task wait for a flush on an esp-rtos semaphore.
oxivgl = { workspace = true, features = ["esp-hal", "rtos-sem"] }
```

### The board starts inside the executor

The board's drivers are esp-hal's async drivers, and those are not `Send`: they hold
raw pointers to their peripherals and expect to be woken on the executor that made
them. Spawning a task on an interrupt executor from the main task requires a future
that is `Send`, since the task will run in another context. A task that takes a started
board fails to compile with ``*const ()` cannot be sent between threads safely``.

So the task takes the board's `Parts` instead, the peripherals and pins that
Chapter 15's `lcd4b_board!` and `mosaico_board!` move out of `Peripherals`, which are
plain `Send` tokens. It starts the board itself, inside the executor, and then runs the
flush and touch side by side:

```rust
/// LVGL's pointer: the touch task writes it, LVGL's input driver reads it.
static POINTER: PointerState = PointerState::new();

/// Starts the board on the interrupt executor, where its drivers then run:
/// esp-hal's async drivers stay on the executor that made them. Then sends LVGL's
/// strips to the panel and feeds its pointer, both at once, forever.
#[embassy_executor::task]
async fn devices(parts: board::Parts) {
    let board = board::start(parts).await.expect("the board starts");
    println!("touch: {}", board.about);
    join(
        flush_frame_buffer(Panel(board.screen)),
        feed_pointer(board.touch),
    )
    .await;
}

/// Reports each touch's first finger to LVGL, and its lifting.
async fn feed_pointer(mut touch: board::Touch) {
    loop {
        match touch.next().await {
            Ok(report) => match report.points.first() {
                Some(&(_, point)) => {
                    let x = u16::try_from(point.x).unwrap_or(0);
                    let y = u16::try_from(point.y).unwrap_or(0);
                    POINTER.touch(x, y);
                }
                None => POINTER.release(),
            },
            Err(error) => println!("touch: {error}"),
        }
    }
}
```

`join` runs both futures in one task. Neither returns: the flush loops forever, and so
does the pointer.

`start` puts it together. It starts the interrupt executor on the third software
interrupt, `FROM_CPU_INTR2` (on the S3, esp-hal keeps the first two for itself:
Chapter 22 has the table), registers the semaphore for interrupt context, spawns the
devices task, and starts LVGL with its buffers and pointer:

```rust
/// The interrupt executor the board's drivers run on.
static DEVICES: StaticCell<InterruptExecutor<2>> = StaticCell::new();

/// LVGL, ready to run a view, and its pointer device: LVGL forgets the pointer
/// when it is dropped.
pub struct Lvgl {
    pub ui: Ui,
    pub pointer: PointerIndev,
}

/// Starts the board's drivers on an interrupt executor at priority 2, then
/// LVGL on this task, which from now on is the only one that may call it.
/// Call it once: its buffers are static.
pub fn start(
    parts: board::Parts,
    interrupt: FROM_CPU_INTR2<'static>,
) -> Result<Lvgl, WidgetError> {
    let executor = DEVICES
        .init(InterruptExecutor::new(interrupt))
        .start(Priority::Priority2);
    // The flush task signals from interrupt context, so the semaphore must know.
    set_flush_sync(SemaphoreFlushSync::leak_isr());
    executor.spawn(devices(parts).expect("one devices task"));

    let buffers = Buffers::partial(BUFFERS.take());
    let ui = Ui::init(i32::from(WIDTH), i32::from(HEIGHT), buffers);
    let pointer = PointerIndev::new(&POINTER)?;
    Ok(Lvgl { ui, pointer })
}
```

The order matters in one place. `set_flush_sync` comes before the flush task can run,
because the flush task decides which wait to use when it starts. Without a registered
semaphore, oxivgl falls back to a wait that parks the core until the next interrupt; it
warns about it only if you turned on its `log-04` or `defmt` feature.

`Lvgl` returns the pointer device as well as the UI, because `PointerIndev` removes
LVGL's input device when it is dropped. A program that wrote `let _ =
PointerIndev::new(&POINTER)?` would drop it at once and get a panel that ignores every
touch.

Remember what the semaphore costs: while LVGL waits for a strip, the thread executor is
stopped, and so is every task on it. In this chapter the only other task is the sensor,
which samples every 100 ms and tolerates a delay of a strip or two. A task that must
not wait for the panel belongs on an interrupt executor too, or on the other core
(Chapter 22).

## The glue: strips to the panel

oxivgl's flush task calls one method of yours, `DisplayOutput::show_raw_data`, with a
strip's position, size and pixels. The book's `Panel` wraps each board's screen from
Chapter 15, counts what it is sent, and passes the strip on:

```rust
/// Strips sent to the panel, and their bytes, for the programs to report.
static STRIPS: AtomicU32 = AtomicU32::new(0);
static STRIP_BYTES: AtomicU32 = AtomicU32::new(0);

/// Each board's screen, from Chapter 15.
#[cfg(feature = "s3")]
type Screen = board::RgbScreen;
#[cfg(feature = "s31")]
type Screen = ch15_touch::screen::AmoledScreen;

/// The board's screen, as oxivgl's flush task sees it.
struct Panel(Screen);

impl DisplayOutput for Panel {
    /// Puts one strip that LVGL rendered on the panel. Its pixels are RGB565 with
    /// the high byte first, as oxivgl tells LVGL to render for a panel on a bus.
    async fn show_raw_data(
        &mut self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        data: &[u8],
    ) -> Result<(), UiError> {
        let area = Rectangle::new(
            Point::new(x.into(), y.into()),
            Size::new(w.into(), h.into()),
        );
        STRIPS.fetch_add(1, Ordering::Relaxed);
        let bytes = u32::try_from(data.len()).unwrap_or(u32::MAX);
        STRIP_BYTES.fetch_add(bytes, Ordering::Relaxed);
        self.write_strip(area, data)
            .await
            .map_err(|_| UiError::Display)
    }
}
```

The `cfg` picks the board's screen type. The only other place where the two chips
differ is the board's `write_strip`:

```rust
impl Panel {
    /// The RGB panel's framebuffer is low byte first, as LCD_CAM sends it: the
    /// copy swaps each pixel's two bytes.
    #[cfg(feature = "s3")]
    async fn write_strip(
        &mut self,
        area: Rectangle,
        data: &[u8],
    ) -> Result<(), ch15_touch::Error> {
        self.0
            .write(area, data, ch14_large_panels_logic::ByteOrder::Big)
    }

    /// The CO5300 takes the high byte first, as LVGL rendered it: the strip goes
    /// out as it is.
    #[cfg(feature = "s31")]
    async fn write_strip(
        &mut self,
        area: Rectangle,
        data: &[u8],
    ) -> Result<(), ch15_touch::Error> {
        self.0.write(area, data).await
    }
}
```

### Byte order

The difference between the two is byte order. oxivgl configures LVGL to render RGB565
with the high byte of each pixel first, which LVGL calls `RGB565_SWAPPED`: that is the
order in which SPI panels take pixels, so the strip can go to the bus as it is. The
CO5300 is such a panel, and on the S31 the strip goes straight to Chapter 14's driver,
which gained a method that sends pixels already rendered:

```rust
/// Sends pixels that are already rendered: `pixels` holds `area`'s rows one
/// after the other, high byte first, as the panel takes them. This is what a
/// GUI toolkit that renders its own strips needs (Chapter 16).
pub async fn write(
    &mut self,
    area: Rectangle,
    pixels: &[u8],
    pace: Pace,
) -> Result<(), Error> {
    let mut rest = pixels;
    self.write_area(area, pace, |strip, buffer| {
        let len =
            Framebuffer::bytes_for(strip.size, Framebuffer::row_bytes(strip.size));
        let (now, later) = rest.split_at_checked(len).ok_or(Error::Area(strip))?;
        buffer
            .get_mut(..len)
            .ok_or(Error::Area(strip))?
            .copy_from_slice(now);
        rest = later;
        Ok(len)
    })
    .await
}
```

`write_area` is Chapter 14's: it splits the area into strips that fit the DMA buffer
and sends each as a window of the CO5300's frame memory. Chapter 15's screen calls
`write` with `Pace::Free`, which sends at once instead of waiting for the tearing
signal. Waiting for TE before each of LVGL's strips
would cost up to a frame time per strip, twelve frame times for a full screen; the cost
of not waiting is that a strip can land while the panel scans that area, which shows as
a tear for one frame. Chapter 17 comes back to it.

The S3's RGB panel is different. Its framebuffer is in PSRAM and LCD_CAM sends it low
byte first, as the chip stores a `u16`. So the 4-inch board's copy swaps each pixel's
two bytes on the way into the framebuffer:

```rust
/// Copies rendered pixels into the framebuffer on the panel: `pixels` holds
/// `area`'s rows one after the other, each pixel's bytes in `order`. Each row
/// is copied in its own critical section, so the refill interrupt waits for one
/// row at most. The panel may show a frame that is half old, half new: single
/// buffering, as in Chapter 14. LVGL's strips come this way (Chapter 16).
pub fn write_front(
    &self,
    area: Rectangle,
    pixels: &[u8],
    order: ByteOrder,
) -> Result<(), Error> {
    let panel =
        Rectangle::new(Point::zero(), Size::new(WIDTH.into(), HEIGHT.into()));
    let (Ok(x), Ok(y), Ok(height)) = (
        usize::try_from(area.top_left.x),
        usize::try_from(area.top_left.y),
        usize::try_from(area.size.height),
    ) else {
        return Err(Error::Area(area));
    };
    let run = Framebuffer::row_bytes(area.size);
    if panel.intersection(&area) != area || pixels.len() < run * height {
        return Err(Error::Area(area));
    }
    for (index, row) in pixels.chunks_exact(run).take(height).enumerate() {
        let start = (y + index) * LINE_BYTES + x * 2;
        critical_section::with(|cs| {
            let mut shared = SHARED.borrow_ref_mut(cs);
            let out = shared
                .as_mut()
                .and_then(|shared| shared.front.get_mut(start..start + run));
            if let Some(out) = out {
                copy_little_endian(out, row, order);
            }
        });
    }
    Ok(())
}
```

Each row is copied inside its own critical section, because Chapter 14's bounce
interrupt reads the same framebuffer: with the lock held for one row, the scanout waits
at most a few microseconds. Skip the swap and the panel shows wrong colors, not a wrong
picture: pure red, 0xF800, arrives as 0x00F8, a dark blue-green.

Chapter 14 suggested double buffering for LVGL, with `Scanout::present` taking finished
frames. That fits LVGL's other render mode, in which it draws whole frames into
framebuffers it is given. With partial rendering a strip is a piece of the next frame,
not a frame, so the glue copies it into the framebuffer on screen, which is Chapter
14's single buffering: for one refresh, the panel may show a frame that is part old,
part new. Two framebuffers in PSRAM and LVGL rendering into them would avoid that, at
the cost of rendering into PSRAM, which is slower and which the scanout keeps busy;
Exercise 3 measures what PSRAM costs LVGL's rendering.

## The first screen: `ch16_lvgl_hello`

The first program has a title, a button and a counter, and counts taps. Its `View`:

```rust
/// The screen: a title, a button with a caption, and a counter under it.
#[derive(Default)]
struct Hello {
    widgets: Option<Widgets>,
    taps: u32,
    last_tap: Option<Instant>,
    reported: bool,
}

struct Widgets {
    button: Button<'static>,
    /// The caption belongs to the button, which deletes it: `Child` keeps
    /// oxivgl from deleting it a second time.
    _caption: Child<Label<'static>>,
    count: Label<'static>,
    _title: Label<'static>,
}

impl View for Hello {
    fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
        // The title keeps its style alive: `add_style` stores a counted handle.
        let large = Style::new(|s| {
            s.text_font(MONTSERRAT_28);
        });

        let title = Label::new(screen)?;
        title
            .text("Lab Monitor")
            .add_style(&large, Selector::DEFAULT)
            .align(Align::Center, 0, -120);

        let button = Button::new(screen)?;
        button.size(160, 70).center();
        // Events on the button travel up to the screen, where `on_event` sees them.
        button.bubble_events();
        let caption = Label::new(&button)?;
        caption.text("Count").center();

        let count = Label::new(screen)?;
        count.text("No taps yet").align(Align::Center, 0, 100);

        self.widgets = Some(Widgets {
            button,
            _caption: Child::new(caption),
            count,
            _title: title,
        });
        Ok(())
    }

    fn on_event(&mut self, event: &Event) -> NavAction {
        let Some(widgets) = &self.widgets else {
            return NavAction::None;
        };
        if event.matches(&widgets.button, EventCode::CLICKED) {
            self.taps += 1;
            self.last_tap = Some(Instant::now());
            println!("ui: tap {}", self.taps);
            let mut text = heapless::String::<16>::new();
            let _ = write!(text, "Taps: {}", self.taps);
            widgets.count.text(&text);
        }
        NavAction::None
    }

    fn update(&mut self) -> Result<NavAction, WidgetError> {
        let settled = self.last_tap.is_some_and(|at| at.elapsed() >= SETTLE);
        if self.taps == TAPS && settled && !self.reported {
            self.reported = true;
            report();
        }
        Ok(NavAction::None)
    }
}
```

Three things in it are oxivgl's way of keeping LVGL's memory safe:

- **Widgets are owned.** `Label::new(screen)` creates an LVGL label and returns a Rust
  value that deletes it when dropped. A view keeps its widgets in fields, so they live
  as long as the view. The title is never changed after `create`, but it is kept for
  the same reason.
- **Children are not owned twice.** LVGL deletes a widget's children with it. The
  button's caption is the button's child, so the view holds it as `Child<Label>`, which
  does not delete it again.
- **Styles live as long as their widgets.** LVGL keeps a pointer to each style a widget
  uses. A `Style` is a counted handle, and `add_style` stores a clone of it in the
  widget, so the title keeps its style alive and the view need not.

`bubble_events` makes the button's events travel up to the screen, where `Ui::run`
registered the view's event handler. `event.matches(&widgets.button,
EventCode::CLICKED)` then picks out a click on the button: LVGL sends `CLICKED` when a
finger that pressed the button lifts again without having scrolled anything, which is
what a tap means.

`update` waits until the third tap has been drawn, then reports:

```rust
/// Where the memory went, and what the panel was sent.
fn report() {
    let pool = ch16_lab_ui::pool();
    println!(
        "lvgl: pool {} bytes, {} in use, {} at most",
        pool.size, pool.used, pool.peak
    );
    // The heap's internal RAM: oxivgl's allocations. On the S3, PSRAM holds Chapter
    // 15's two framebuffers, which never change after start-up, so the rest of the
    // heap's peak is internal RAM.
    let heap = esp_alloc::HEAP.stats();
    let (mut size, mut used, mut external) = (0, 0, 0);
    for region in heap.region_stats.iter().flatten() {
        if region.capabilities.contains(MemoryCapability::External) {
            external += region.used;
        } else {
            size += region.size;
            used += region.used;
        }
    }
    let peak = heap.max_usage - external;
    println!("heap: {size} bytes of internal RAM, {used} in use, {peak} at most");
    let (strips, bytes) = ch16_lvgl::strips();
    println!("flush: {strips} strips, {bytes} bytes");
    println!("ch16_lvgl_hello: done");
}
```

The main task starts the chip, esp-rtos and the board's parts, and hands the rest to
`start` and `Ui::run`:

```rust
#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // Internal RAM for oxivgl's own allocations, such as styles and the flush
    // semaphore. LVGL's widgets and its scratch while it renders are in its pool.
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("ch16_lvgl_hello: on the {}", esp_hal::chip!());

    let parts = ch16_lvgl::board_parts!(peripherals);
    let lvgl =
        ch16_lvgl::start(parts, peripherals.FROM_CPU_INTR2).expect("LVGL starts");
    // Held while the UI runs: dropping it would remove LVGL's input device.
    let _pointer = lvgl.pointer;
    lvgl.ui.run(Hello::default(), RenderConfig::default()).await
}
```

The script taps the button three times, at 2.0, 2.5 and 3.0 seconds, holding each for
100 ms. On the S3, with Waveshare's 4-inch board:

```text
ch16_lvgl_hello: on the esp32s3
touch: GT911 (firmware 0x1060), 480 × 480, polled every 15 ms
ui: tap 1
ui: tap 2
ui: tap 3
lvgl: pool 63172 bytes, 7308 in use, 9048 at most
heap: 32768 bytes of internal RAM, 156 in use, 216 at most
flush: 39 strips, 1030608 bytes
ch16_lvgl_hello: done
```

On the S31, with the ESP-Mosaico:

```text
ch16_lvgl_hello: on the esp32s31
touch: CST9220 (firmware 0x1), 480 × 480, interrupt on GPIO 6
ui: tap 1
ui: tap 2
ui: tap 3
lvgl: pool 63172 bytes, 7308 in use, 8384 at most
heap: 32768 bytes of internal RAM, 156 in use, 216 at most
flush: 39 strips, 1030608 bytes
ch16_lvgl_hello: done
```

The first frame is twelve strips of 40 rows, the whole screen. The other 27 are LVGL's
partial updates: each tap redraws the button when it is pressed and again when it is
released, as the theme darkens it, and the counter's label when its text changes, each
in a strip or two of the area that changed. Over three taps that is a million bytes, a
little over two screens' worth; an `embedded-graphics` program that redrew the screen
for each change would have sent seven, the first and two for each tap. Both chips sent
the same strips, although the S31's touch controller interrupts where the GT911 is
polled: each tap reached LVGL at a slightly different time, but not at a different
refresh.

![Waveshare's 4-inch panel after ch16_lvgl_hello on the ESP32-S3: on a near-black screen, the title Lab Monitor in white, a blue rounded button with the caption Count in the middle, and Taps: 3 under it.](../images/screens/ch16-lvgl-hello-s3.png)

![The same screen on the ESP-Mosaico's round panel, from ch16_lvgl_hello on the ESP32-S31.](../images/screens/ch16-lvgl-hello-s31.png)

## A panel that talks to the firmware: `ch16_widgets`

The second program is the shape every LVGL screen in this book takes from now on. A
sensor task samples Chapter 6's simulated heater, smooths it and checks an alarm, as
before. The UI task shows the latest temperature, a bar and an alarm LED, and has two
controls: a slider for the alarm's limit, and a switch that arms the alarm. Neither task
touches the other's state. They pass messages, and Chapter 6 already said which kind:

```rust
/// The sensor task's latest news: a smoothed reading, and whether the alarm is
/// raised (it never is while disarmed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub reading: Reading,
    pub alarm: bool,
}

/// Something the user changed on the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// Raise the alarm above this temperature.
    Limit(Temperature),
    /// Whether the alarm may be raised at all.
    Armed(bool),
}

/// A status is state: only the latest matters, so a newer one replaces one the UI
/// has not seen yet.
pub type StatusSignal = Signal<CriticalSectionRawMutex, Status>;

/// A setting is an event: each one counts, in order.
pub type SettingChannel = Channel<CriticalSectionRawMutex, Setting, 4>;
pub type SettingSender = Sender<'static, CriticalSectionRawMutex, Setting, 4>;
pub type SettingReceiver = Receiver<'static, CriticalSectionRawMutex, Setting, 4>;
```

A status is **state**. The UI wants the newest one, and if two arrive between two
refreshes, the older is worth nothing: a `Signal`, whose `signal` replaces what the
receiver has not yet taken. A setting is an **event**. If the user moves the limit and
then disarms the alarm, the sensor task must apply both, in that order: a `Channel`,
four deep.

The UI's ends of the links travel into the view as a struct, along with the settings
the sensor task starts with, so the controls can show them:

```rust
/// The UI's ends of the two links, and the settings the sensor task starts with.
pub struct Links {
    pub status: &'static StatusSignal,
    pub settings: SettingSender,
    pub limit: Temperature,
    pub armed: bool,
}
```

### The panel

The panel is the `Bench` view in `ch16-lab-ui`. Its layout is a set of offsets from the
middle of the screen, so that it fits inside the Mosaico's round glass as well as on the
4-inch board's square one:

```rust
/// Where the panel puts things, as offsets from the middle of the screen, so that
/// it fits the round 480 × 480 glass of the ESP-Mosaico as well as the square one.
/// The tests that drive the panel with touch scripts use the same numbers.
pub struct Layout;

impl Layout {
    pub const TITLE: (i32, i32) = (0, -150);
    pub const VALUE: (i32, i32) = (0, -85);
    pub const LED: (i32, i32) = (150, -85);
    pub const BAR: (i32, i32) = (0, -20);
    pub const LIMIT: (i32, i32) = (0, 40);
    pub const SLIDER: (i32, i32) = (0, 90);
    pub const SWITCH: (i32, i32) = (-40, 160);
    pub const ARMED: (i32, i32) = (40, 160);
    pub const WIDTH: i32 = 280;
    /// The slider's range, in whole degrees, and the bar's.
    pub const LOWEST: i32 = 20;
    pub const HIGHEST: i32 = 35;
}
```

The view keeps the widgets it changes, and the ones it only needs to keep alive:

```rust
/// The widgets the panel changes after it has built them, and the ones it only
/// keeps: an oxivgl widget deletes its LVGL object when it is dropped.
struct Widgets {
    value: Label<'static>,
    bar: Bar<'static>,
    led: Led<'static>,
    limit: Label<'static>,
    slider: Slider<'static>,
    switch: Switch<'static>,
    _title: Label<'static>,
    _armed: Label<'static>,
}

/// The bench panel.
pub struct Bench {
    links: Links,
    limit: Temperature,
    armed: bool,
    /// Settings the channel had no room for yet.
    unsent_limit: bool,
    unsent_armed: bool,
    widgets: Option<Widgets>,
}
```

`create` builds the tree. Each widget is created on the screen, styled and placed; the
slider and the switch bubble their events to the screen, where `on_event` sees them:

```rust
fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
    // Each widget keeps the styles added to it: these need no owner here.
    let dim = Style::new(|s| {
        s.text_color_hex(DIM);
    });
    let medium = Style::new(|s| {
        s.text_font(MONTSERRAT_20);
    });
    let large = Style::new(|s| {
        s.text_font(MONTSERRAT_48);
    });

    let title = Label::new(screen)?;
    title
        .text("Bench temperature")
        .add_style(&dim, Selector::DEFAULT);
    place(&title, Layout::TITLE);

    let value = Label::new(screen)?;
    value.text("--.-- °C").add_style(&large, Selector::DEFAULT);
    place(&value, Layout::VALUE);

    let led = Led::new(screen)?;
    led.size(24, 24);
    let (r, g, b) = ALARM;
    led.set_color(color_make(r, g, b)).off();
    place(&led, Layout::LED);

    let bar = Bar::new(screen)?;
    bar.set_range_raw(Layout::LOWEST * 100, Layout::HIGHEST * 100);
    bar.size(Layout::WIDTH, 14);
    place(&bar, Layout::BAR);

    let limit = Label::new(screen)?;
    limit
        .text(&limit_text(self.limit))
        .add_style(&medium, Selector::DEFAULT);
    place(&limit, Layout::LIMIT);

    let slider = Slider::new(screen)?;
    slider
        .set_range(Layout::LOWEST, Layout::HIGHEST)
        .set_value(self.limit.centi() / 100);
    slider.width(Layout::WIDTH);
    place(&slider, Layout::SLIDER);
    slider.bubble_events();

    let switch = Switch::new(screen)?;
    if self.armed {
        switch.add_state(ObjState::CHECKED);
    }
    place(&switch, Layout::SWITCH);
    switch.bubble_events();

    let armed = Label::new(screen)?;
    armed.text("Armed");
    place(&armed, Layout::ARMED);

    self.widgets = Some(Widgets {
        value,
        bar,
        led,
        limit,
        slider,
        switch,
        _title: title,
        _armed: armed,
    });
    Ok(())
}
```

The bar takes its range in hundredths of a degree, 2000 to 3500, so that it can show
the reading's own `centi()` without rounding. The slider moves in whole degrees: a limit
of 28.37 °C is precision the user cannot set with a finger and does not need. The
labels can say `°C` because LVGL's built-in Montserrat fonts carry the degree sign:
besides ASCII they have only it, a bullet and LVGL's symbols (`LV_SYMBOL_...`). Any
other character outside ASCII, an umlaut or a µ, draws as an empty box, LVGL's
placeholder for a missing glyph, unless you convert a font that has it, as Chapter 17
does.

`update` runs every 33 ms. It takes the newest status, if the sensor task published one
since the last update, and changes three widgets:

```rust
/// Runs between LVGL's timer runs: shows the sensor task's latest status, if it
/// has published one since the last update.
fn update(&mut self) -> Result<NavAction, WidgetError> {
    self.send_settings();
    let (Some(widgets), Some(status)) =
        (&self.widgets, self.links.status.try_take())
    else {
        return Ok(NavAction::None);
    };
    let value = status.reading.value;
    widgets.value.text(&degrees(value));
    widgets.bar.set_value_raw(value.centi(), false);
    if status.alarm {
        widgets.led.on();
    } else {
        widgets.led.off();
    }
    Ok(NavAction::None)
}
```

`try_take` returns at once, with or without a status. A view's `update` must not wait:
it runs between LVGL's timers, and an `update` that waited for the sensor would stop the
panel.

`on_event` answers the controls:

```rust
/// Runs when a widget reports an event: the slider moved or was let go, or the
/// switch flipped.
fn on_event(&mut self, event: &Event) -> NavAction {
    let Some(widgets) = &self.widgets else {
        return NavAction::None;
    };
    if event.matches(&widgets.slider, EventCode::VALUE_CHANGED) {
        // While the finger moves, only the label follows.
        self.limit = Temperature::from_centi(widgets.slider.get_value() * 100);
        widgets.limit.text(&limit_text(self.limit));
    } else if event.matches(&widgets.slider, EventCode::RELEASED) {
        self.unsent_limit = true;
    } else if event.matches(&widgets.switch, EventCode::VALUE_CHANGED) {
        self.armed = widgets.switch.has_state(ObjState::CHECKED);
        self.unsent_armed = true;
    }
    self.send_settings();
    NavAction::None
}
```

The slider reports `VALUE_CHANGED` at every step the finger crosses, and `RELEASED` when
the finger lifts. The label follows every step, so the user sees the value under the
finger. The sensor task gets only the final value: a drag from 28 to 25 is one setting,
not four, and an alarm that rearmed at 27 and 26 on the way would raise and clear for
nothing.

Sending uses `try_send`, which never waits: the UI task cannot wait for the sensor task
either. If the channel is full, the setting stays marked unsent, and the next update
tries again:

```rust
/// Sends the settings that changed. A channel that is full keeps them for the
/// next update: the sensor task empties it ten times a second.
fn send_settings(&mut self) {
    let settings = &self.links.settings;
    if self.unsent_limit && settings.try_send(Setting::Limit(self.limit)).is_ok() {
        self.unsent_limit = false;
    }
    if self.unsent_armed && settings.try_send(Setting::Armed(self.armed)).is_ok() {
        self.unsent_armed = false;
    }
}
```

The flags keep only the newest value of each setting, which is all that matters once
the channel has room again.

### The sensor

The sensor's logic is in `ch16-lab-ui` too, because the desktop program needs it as
well. `BenchSensor` is Chapter 6's pipeline with settings:

```rust
/// The sensor and its alarm.
pub struct BenchSensor {
    sensor: SimulatedSensor,
    average: MovingAverage<4>,
    alarm: Threshold,
    armed: bool,
}

/// An alarm above `limit` that clears a degree below it.
fn threshold(limit: Temperature) -> Threshold {
    let clear_below = Temperature::from_centi(limit.centi() - 100);
    Threshold::new(limit, clear_below).expect("a degree below the limit")
}

impl BenchSensor {
    /// The heater profile's sensor, with an alarm above `limit`, `armed` or not.
    pub fn new(limit: Temperature, armed: bool) -> Self {
        Self {
            sensor: SimulatedSensor::new(&HEATER_PROFILE, NOISE, SEED),
            average: MovingAverage::new(),
            alarm: threshold(limit),
            armed,
        }
    }

    /// Applies a setting from the panel. A new limit starts a new alarm, which is
    /// not raised until the next sample is above it.
    pub fn apply(&mut self, setting: Setting) {
        match setting {
            Setting::Limit(limit) => self.alarm = threshold(limit),
            Setting::Armed(armed) => self.armed = armed,
        }
    }

    /// Samples the sensor at `at_ms`: the status for the panel, and the alarm's
    /// transition, if the sample caused one. A disarmed alarm still follows the
    /// temperature, so that arming it shows at once whether it is raised.
    pub fn sample(&mut self, at_ms: u32) -> (Status, Option<Alarm>) {
        let value = self.average.push(self.sensor.read(at_ms));
        let reading = Reading { at_ms, value };
        let alarm = self.alarm.update(value).map(|transition| Alarm {
            transition,
            reading,
        });
        let status = Status {
            reading,
            alarm: self.armed && self.alarm.is_raised(),
        };
        (status, alarm)
    }
}
```

A new limit replaces the threshold, which starts unraised; the next sample above the
limit raises it again. Disarming does not stop the threshold, only the alarm the panel
shows, so that arming again shows at once whether the temperature is above the limit.

The firmware's sensor task drains the channel before each sample, prints what it
applied, and publishes the status:

```rust
/// Samples the bench's sensor ten times a second and publishes each status.
/// Before each sample it applies the settings the panel sent.
#[embassy_executor::task]
async fn sensor(settings: SettingReceiver) {
    let mut bench = BenchSensor::new(LIMIT, ARMED);
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
    for at_ms in (0..=RUN_MS / PERIOD_MS).map(|n| n * PERIOD_MS) {
        ticker.next().await;
        while let Ok(setting) = settings.try_receive() {
            bench.apply(setting);
            println!("sensor: {setting} at {at_ms} ms");
        }
        let (status, alarm) = bench.sample(at_ms);
        if let Some(alarm) = alarm {
            println!("sensor: {alarm}");
        }
        STATUS.signal(status);
    }
    println!("ch16_widgets: done");
}
```

The statics are the two links, and `main` spawns the sensor task on the thread executor,
next to the UI task:

```rust
/// The sensor task's latest status, for the panel.
static STATUS: StatusSignal = Signal::new();
/// The panel's settings, for the sensor task.
static SETTINGS: SettingChannel = Channel::new();
```

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("ch16_widgets: on the {}", esp_hal::chip!());

    let parts = ch16_lvgl::board_parts!(peripherals);
    let lvgl =
        ch16_lvgl::start(parts, peripherals.FROM_CPU_INTR2).expect("LVGL starts");
    spawner.spawn(sensor(SETTINGS.receiver()).expect("one sensor task"));

    let bench = Bench::new(Links {
        status: &STATUS,
        settings: SETTINGS.sender(),
        limit: LIMIT,
        armed: ARMED,
    });
    // Held while the UI runs: dropping it would remove LVGL's input device.
    let _pointer = lvgl.pointer;
    lvgl.ui.run(bench, RenderConfig::default()).await
}
```

### Running it

The script drags the slider's knob from 28 °C to 25 °C at 1.5 seconds, taps the switch
to disarm the alarm at 3 seconds, and taps it again to arm it at 4 seconds. On the S3:

```text
ch16_widgets: on the esp32s3
touch: GT911 (firmware 0x1060), 480 × 480, polled every 15 ms
sensor: limit 25.00 °C at 1700 ms
sensor: alarm raised at 25.03 °C (sampled at 2300 ms)
sensor: disarmed at 3100 ms
sensor: armed at 4100 ms
ch16_widgets: done
```

On the S31:

```text
ch16_widgets: on the esp32s31
touch: CST9220 (firmware 0x1), 480 × 480, interrupt on GPIO 6
sensor: limit 25.00 °C at 1700 ms
sensor: alarm raised at 25.03 °C (sampled at 2300 ms)
sensor: disarmed at 3100 ms
sensor: armed at 4100 ms
ch16_widgets: done
```

The drag ended at 1.71 seconds, and the sensor task applied the new limit at its sample
at 1,700 ms of its own clock, which started a little after the chip. With the limit at
25 °C, the rising heater raised the alarm at 2,300 ms, an alarm that the old limit would
have raised only at 3,400 ms (Chapter 6). The disarm reached the sensor at 3,100 ms on
both chips, and the arm at 4,100 ms. The GT911 is polled every 15 ms and the CST9220
interrupts, so each tap reached LVGL at a slightly different time, and the sensor's
100 ms ticks round the difference up or down: two builds of the same source have armed
the S3 at 4,000 and at 4,100 ms, and at revision `dbd421ae` the S3 disarmed a sample
earlier, at 3,000 ms. The emulator moves these times too. Before `f788546f`, the
CST9220 had a model of its own, and the S31 disarmed at 3,000 ms and armed at 4,000 ms;
since then it holds a tap until the firmware has read it, as the GT911's model always
did, and each tap ends a sample later. How long LVGL takes to draw a frame moves them as
well. A golden file that records times of touch-driven events records all of that,
which is why the emulated test below compares the settings in order, without their
times.

![The bench panel on Waveshare's 4-inch board after ch16_widgets on the ESP32-S3: the title Bench temperature in gray, 29.87 °C in large white digits with a red alarm LED to its right, a blue bar two thirds full, the line Alarm above 25 °C, a slider with its knob a third of the way along, and a blue switch that is on, labeled Armed.](../images/screens/ch16-widgets-s3.png)

![The same panel inside the ESP-Mosaico's round glass, from ch16_widgets on the ESP32-S31.](../images/screens/ch16-widgets-s31.png)

### The emulated tests

The emulated tests are in `firmware-tests/tests/ch16_lvgl.rs`. As in Chapter 15, the
scripts come from functions, and the script files in `code/firmware/ch16-lvgl/scripts/`
are what those functions write with `SIM_BLESS=1`:

```rust
/// On the bench panel: the slider's knob dragged from 28 °C down to 25 °C, then
/// the switch tapped twice, to disarm the alarm and to arm it again.
fn widgets_script() -> TouchScript {
    let switch = touch(at(Layout::SWITCH));
    let tap = Duration::from_millis(100);
    let mut script = TouchScript::new();
    script
        .swipe(
            seconds(1.5),
            touch(along(Layout::SLIDER, 28)),
            touch(along(Layout::SLIDER, 25)),
            Duration::from_millis(200),
        )
        .press(seconds(3.0), switch, tap)
        .press(seconds(4.0), switch, tap);
    script
}
```

`along` turns a temperature into the x coordinate where the slider shows it, from the
same layout numbers as the panel. The test crate cannot depend on `ch16-lab-ui`, because
LVGL's C does not build for the host with stable Rust, so the test repeats the layout
and says where it comes from. The widgets' test checks the order of the settings in the
console, and six pixels of the frame: the LED in the alarm's red, the switch on, the
slider's knob at 25 °C and the empty track after it, the bar full to 29 °C and empty at
31 °C:

```rust
#[test]
fn the_bench_panel_sends_its_settings_on_both_chips() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch16-lvgl", "ch16_widgets")?;
        let mut sim = Sim::builder(&firmware)
            .board(board(chip))
            .script(widgets_script().text())
            .boot()?;
        sim.run_until_console("ch16_widgets: done", Duration::from_secs(10))?;

        // The settings reached the sensor task in the order the user made them.
        let lines = sim.program_lines();
        let settings: Vec<&str> = lines
            .iter()
            .filter_map(|l| l.strip_prefix("sensor: "))
            .filter_map(|l| l.split(" at ").next())
            .filter(|l| !l.starts_with("alarm"))
            .collect();
        assert_eq!(settings, ["limit 25.00 °C", "disarmed", "armed"], "{chip}");

        // The alarm is raised and armed: the LED is lit, the switch is on. The
        // knob is at 25 °C, and the bar near 30 °C.
        let frame = sim.frame()?;
        assert_eq!(pixel(&frame, at(Layout::LED)), Some(ALARM_RED));
        assert_eq!(
            pixel(&frame, at(Layout::SWITCH) - Point::new(10, 0)),
            Some(BLUE)
        );
        assert_eq!(pixel(&frame, along(Layout::SLIDER, 25)), Some(BLUE));
        assert_eq!(pixel(&frame, along(Layout::SLIDER, 27)), Some(TRACK));
        assert_eq!(pixel(&frame, along(Layout::BAR, 29)), Some(BLUE));
        assert_eq!(pixel(&frame, along(Layout::BAR, 31)), Some(TRACK));

        golden::check(
            &golden::firmware_file("ch16-lvgl", "ch16_widgets", chip),
            &lines,
        )?;
    }
    Ok(())
}
```

The colors are the default theme's, as the panel's RGB565 holds them: the screen's
0x15171A, the primary blue 0x2196F3, a dark blue for empty tracks. A later LVGL may
change them; the test would then fail on a color, with a message that says which pixel,
and the screens show what changed.

From `code/host`, `cargo test -p firmware-tests --test ch16_lvgl` runs the three tests,
the two programs on both chips each, in about 20 seconds after the first build.

## LVGL on the S31 before Rust

Before Trial T4 there was already a reference for LVGL on the emulated S31: esp32sim's
`examples/mosaico-demo`, an ESP-IDF v6.1 program in C that runs LVGL 9.5.0 through
Espressif's board support for the Mosaico. esp32sim's repository includes its three
images, so you can boot it from your esp32sim checkout, which Appendix A puts next to
the book's repository, as in Chapter 1. The first line changes to that checkout, and the
second writes a script that touches the panel at (300, 200) at 3 seconds and lets go
0.2 seconds later; `--rom` names the ROM you fetched in Appendix A:

```sh
cd ../esp32sim
printf '3.0 touch 300 200 1\n3.2 touch 300 200 0\n' > demo.txt
../firmware-without-a-board/.tools/bin/esp32sim --chip s31 --board mosaico \
  --flash-mb 16 --boot rom \
  --rom ../firmware-without-a-board/.tools/roms/esp32s31_rev0_rom.elf \
  --bootloader web/wasm/fw/public/s31-mosaico-demo-bootloader.bin \
  --ptable web/wasm/fw/public/s31-mosaico-demo-ptable.bin \
  --app web/wasm/fw/public/s31-mosaico-demo.bin \
  --script demo.txt --max-seconds 4 --tft-png demo.png
```

Its own console lines are:

```text
demo: start
demo: sensors imu=1 mag0=1 mag1=1
demo: ui up
demo: t=0s heading=270 accel=+0.00,+0.00,+1.00 mag=20,0,-40
demo: touch 1 at 300,200
```

It draws a compass from the Mosaico's magnetometers. What matters here is the
emulator's summary of the panel: `CO5300 6 RAMWR, 1382400 pixels`. The C demo sends
whole frames, 230,400 pixels each, in step with TE. The Rust programs send strips of 40
rows from internal RAM, at once. Both are LVGL on the same panel, with different
trade-offs between RAM, tearing and the time a change takes to appear. Chapter 17 draws
the demo's face in Rust and compares the two frames pixel by pixel.
`cd ../firmware-without-a-board` takes you back to the book's repository.

## Iterating on the desktop

Changing a panel's layout by building firmware and booting an emulator works, and the
tests above depend on it. But it is a slow loop for moving a label ten pixels. oxivgl's
SDL2 backend runs the same view in a window on your computer, where a build takes
seconds and the mouse is the finger.

The desktop program is in its own workspace, `code/desktop`, for two reasons. It builds
for your computer, not for a chip, so the firmware workspace's targets and settings do
not apply. And it needs nightly Rust: oxivgl turns on `heapless`'s `nightly` feature,
which uses an unstable language feature on targets with 128-bit atomics. Your computer
has them; the chips do not, which is why the S31 builds on stable. The workspace's
`rust-toolchain.toml` picks nightly, and its Cargo configuration points LVGL at the same
`lv_conf.h` as the firmware:

```toml
[env]
# The firmware's `lv_conf.h`: on the computer it turns on LVGL's SDL2 backend
# and gives LVGL a larger pool (Chapter 16).
DEP_LV_CONFIG_PATH = { value = "../firmware/lv-conf", relative = true }
```

There is no `Ui::run` on the desktop: it is async, and the desktop has no executor. The
program does the same steps itself. It opens a window, which also creates LVGL's display
and a mouse input device, starts the sensor as a thread, builds the view on the screen
and routes its events to it, then loops over the view's update and LVGL's timer handler:

```rust
fn main() -> Result<(), WidgetError> {
    let lvgl = LvglDriver::sdl(480, 480)
        .title(c"Lab Monitor: bench")
        .build();
    thread::spawn(|| sensor(SETTINGS.receiver()));

    // What `Ui::run` does on the chip: build the view on the active screen,
    // route its events to it, then run LVGL's timers and the view's updates.
    let mut bench = Bench::new(Links {
        status: &STATUS,
        settings: SETTINGS.sender(),
        limit: LIMIT,
        armed: ARMED,
    });
    let screen = Screen::active().expect("the SDL backend made a screen");
    let container = Obj::from_raw_non_owning(screen.handle());
    bench.create(&container)?;
    register_view_events(&mut bench, &container);
    loop {
        bench.update()?;
        let wait = lvgl.timer_handler().clamp(1, LONGEST_WAIT_MS);
        thread::sleep(Duration::from_millis(u64::from(wait)));
    }
}
```

The sensor thread is the firmware's sensor task with `thread::sleep` instead of a
`Ticker`, going round the heater profile every ten seconds:

```rust
/// The firmware's sensor task, as a thread: the same sensor, the same links.
fn sensor(settings: SettingReceiver) {
    let mut bench = BenchSensor::new(LIMIT, ARMED);
    let mut due = Instant::now();
    for at_ms in (0..CYCLE_MS).step_by(PERIOD_MS).cycle() {
        while let Ok(setting) = settings.try_receive() {
            bench.apply(setting);
            println!("sensor: {setting} at {at_ms} ms");
        }
        let (status, alarm) = bench.sample(at_ms);
        if let Some(alarm) = alarm {
            println!("sensor: {alarm}");
        }
        STATUS.signal(status);
        due += PERIOD;
        thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}
```

The links are the same `Signal` and `Channel`. embassy-sync's types work between
threads on the desktop once `critical-section` has its `std` implementation, a mutex,
which the desktop crate turns on. oxivgl links `embassy-time` on the desktop too, and
its `std` feature gives it the computer's clock; LVGL's tick there reads the system
time.

To run it, install SDL2 (`brew install sdl2` on macOS, `libsdl2-dev` on Debian and
Ubuntu), then from `code/desktop`:

```sh
cargo run -p ch16-desktop
```

If the build stops at `'SDL2/SDL.h' file not found`, another `pkg-config` came first on
your `PATH` (GStreamer's framework installs one on macOS): run it as
`PKG_CONFIG_PATH=/opt/homebrew/lib/pkgconfig cargo run -p ch16-desktop`, as Appendix A
explains.

The window shows the bench panel, and the terminal the sensor's lines. Drag the slider
with the mouse and the sensor applies the limit when you let go; click the switch and
it disarms. The UI code is the firmware's, byte for byte: what you change in
`ch16-lab-ui` here is what the next emulated run flashes.

The desktop is for layout and behavior, not for resources. Its pool is 512 KiB, its
draw buffers are a full window, and its CPU is fast. Whether the panel fits in 64 KiB
of pool, and how long a strip takes to reach the panel, are questions for the emulator
and the board.

## The Lab Monitor

The Lab Monitor now has a UI crate, `ch16-lab-ui`, with no chip in it: a bench panel,
the messages between the UI and the sensor, and a sensor whose settings the panel
changes. It builds for the S3, the S31 and the desktop. The firmware side is
`ch16-lvgl`'s glue: LVGL's buffers, a `DisplayOutput` per board, the flush and touch on
an interrupt executor, and one UI task. Chapter 17 grows the panel into a dashboard with
pages, charts and an alarm list, on the same glue. Because oxivgl runs on both chips,
Chapter 25's capstone keeps one UI crate for both boards instead of two.

## On a board

- **Render time.** In the emulator a strip takes as long as the emulated CPU needs to
  render it, which is close to the chip's but not cycle for cycle: flash and PSRAM
  caches, in particular, cost more on silicon. On a board, time `show_raw_data` and the
  refresh with `Instant`, and look at the longest frame, not the average.
- **Printing.** On the author's 5-inch S3 board, `println!` with no serial monitor
  attached could stall in a critical section long enough to delay the panel. Keep
  prints out of the flush and the UI task's hot path, or make sure something reads the
  console.
- **Tearing on the AMOLED.** `Pace::Free` lets a strip land while the panel scans it.
  On glass, a fast-changing area such as a value label can show a tear for a frame.
  Whether it is visible depends on the content. If it is, send the strips with
  `Pace::Te` and measure what the waits cost the refresh.
- **PSRAM contention on the S3.** The RGB panel's scanout reads PSRAM all the time, and
  the copy of each strip into the framebuffer writes it. On a board, a busy PSRAM bus
  shows as a scanout that misses a refill (Chapter 14): keep the draw buffers in
  internal RAM, and watch the bounce buffers' deadline.
- **Fonts and glass.** A font that is readable in a 480 × 480 screenshot on a monitor
  may be too small on a 4-inch panel at arm's length. Look at the panel itself before
  you settle a size.
- **Even windows on the AMOLED.** LVGL's areas start and end on any pixel. Chapter 15
  rounded the CO5300's windows to even columns and rows, as vendor code does, and the
  emulator's model accepts any window, which is why this chapter's programs work
  without rounding. On glass, widen each area in a handler for LVGL's
  `LV_EVENT_INVALIDATE_AREA`; oxivgl 0.9.2 has no wrapper for it, so the handler is
  registered through `oxivgl-sys`.
- **Touch coordinates.** LVGL needs the pointer in display coordinates. Chapter
  15's transform does that on both boards; a board whose panel is turned needs its
  transform set, or LVGL's widgets will respond to touches in the wrong place.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no panel,
> `ch16_lvgl_hello` and `ch16_widgets` stopped at the board's bring-up with a panic,
> "the board starts: Display(I2c(AcknowledgeCheckFailed(Address)))", before LVGL
> started. Render time, tearing and touch wait for Waveshare's board or the Mosaico.

## Common pitfalls

- **Calling LVGL from a second task.** A sensor task that sets a label's text works for
  a while and then corrupts LVGL's memory. Send it a message instead.
- **The flush on LVGL's executor.** The UI task blocks waiting for a strip that a
  stopped task was meant to send. The first frame never appears.
- **No flush semaphore registered.** oxivgl falls back to a wait that parks the core,
  silently unless its log feature is on. Register `SemaphoreFlushSync::leak_isr()`
  before the flush task starts, and turn on esp-rtos's `esp-radio` feature.
- **Async drivers spawned onto an interrupt executor.** `*const ()` cannot be sent
  between threads. Pass the board's parts, and start the board inside the task.
- **The pointer device dropped.** `let _ = PointerIndev::new(...)` drops it at once, and
  the panel ignores every touch. Keep it alive for the program's life.
- **A child deleted twice.** A label created on a button belongs to the button. Hold it
  as `Child`, or the drop deletes it again.
- **Swapped bytes.** Right shapes, wrong colors: red shows as dark blue-green. LVGL
  renders high byte first; swap only where the panel wants low byte first.
- **`cc` picking the wrong compiler or archiver.** `riscv32-unknown-elf-gcc` not found,
  or `undefined reference to lv_init` from a 96-byte `liblvgl.a`. Set `CC_<target>` and
  `AR_<target>`, as `tools/fw.py` does.
- **`lv_conf.h` for the wrong target.** A test for `__xtensa__` alone builds the S31
  as a desktop, and the build fails looking for SDL's headers.
- **Trusting the desktop's pool.** 512 KiB on the computer, 64 KiB on the chip. Measure
  the pool in the emulator.
- **Waiting in `update`.** A view's `update` that awaits or loops stops the panel. Take
  what is there with `try_take` and `try_send`, and return.
- **Dark text on a dark panel.** LVGL's default theme is light; on a black panel its
  labels are hard to read. Set `LV_THEME_DEFAULT_DARK`, or style the screen.

## Summary

- LVGL keeps a retained widget tree, renders the areas that changed into small draw
  buffers, and hands each strip to a flush callback; an input device, a tick and a
  timer handler that you call in a loop complete the contract.
- oxivgl 0.9.2 binds LVGL 9.5 with safe owned widgets, a `View` trait and a flush
  pipeline that runs on both chips. Pin it exactly; check its license headers before
  you ship.
- `oxivgl-sys` downloads, patches and compiles LVGL's C for the chip. The build needs
  an `lv_conf.h` through `DEP_LV_CONFIG_PATH`, Espressif's GCC and archiver named in
  `CC_<target>` and `AR_<target>`, a libclang, and Python with `pypng` and `lz4`.
- LVGL's memory is its pool (64 KiB static), two 40-row draw buffers in internal RAM,
  a few hundred bytes of heap, and about 380 KB of flash. PSRAM holds only the RGB
  panel's framebuffer.
- One task owns LVGL. The flush blocks that task's whole executor on a semaphore, so
  the flush and touch run on an interrupt executor, and the board's `!Send` drivers
  start inside it.
- Each board's glue is one `DisplayOutput`: straight to the CO5300, byte-swapped into
  the RGB panel's framebuffer.
- Other tasks reach the UI through messages: a `Signal` for state, a `Channel` for
  events, and a view that never waits.
- The desktop runs the same view in an SDL2 window for fast layout work; the emulator
  confirms memory, timing and the chip build, and its tests check pixels.

## Exercises

1. **A sampling rate from the panel.** Add a roller to the bench panel with 50, 100 and
   200 ms, and make the sensor task sample at the chosen period.
   *Hint:* add a `Setting::Period` and give the sensor task a `Ticker` it can replace;
   an LVGL `Roller` reports `VALUE_CHANGED` when it stops on an option, so it needs no
   `RELEASED` handling. Try it on the desktop first.

2. **Render time.** Measure how long each refresh takes on both chips, from the first
   strip of a change to the last, and print the longest after the script ends.
   *Hint:* `show_raw_data` knows when each strip starts and ends; record times in
   atomics, as `STRIPS` does, and read them from the view's `update`. Compare a refresh
   that changes the value label with one that redraws the whole screen.

3. **Draw buffers in PSRAM.** Move the S3's draw buffers to PSRAM and compare the render
   times of Exercise 2.
   *Hint:* `Buffers::partial` takes a `&mut LvglBuffers`, which LVGL keeps using for
   the program's life; allocate one in PSRAM with `allocator-api2` and leak it
   (Chapter 8). Expect the difference to be larger on a board than in the emulator,
   and say why.

4. **How much pool.** Shrink `LV_MEM_SIZE` until `ch16_widgets` fails, and find out what
   failing looks like.
   *Hint:* `lv_conf.h` turns on `LV_USE_ASSERT_MALLOC`, and oxivgl's assertion handler
   panics, so a failed allocation ends in esp-backtrace's report, not in a hang. The
   pool's peak from `ch16_lab_ui::pool()` tells you how close the panel was before.

5. **Keys on the desktop.** Let the desktop program change the limit with the arrow keys
   as well as the mouse.
   *Hint:* `LvglDriver::sdl(...).keyboard(true)` creates a keyboard input device; an
   LVGL group decides which widget gets the keys. Put the slider in a group and assign
   the group to the keyboard; the slider then reports `VALUE_CHANGED` on each key. A
   key sends no `RELEASED`, so decide when a limit set by keys goes to the sensor.
