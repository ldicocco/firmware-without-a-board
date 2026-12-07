# Chapter 16 · LVGL from Rust

> [!NOTE]
> **Sketch, 7 December 2026.** Part III, third chapter. Builds on Chapters 5 and 6
> (executors, tasks, channels), 8 (the heap), 14 (framebuffers, the CO5300 driver, TE)
> and 15 (touch). Chips: S3 per Trial T4 on `waveshare-lcd4b`. S31: LVGL itself runs on
> the emulated S31 (esp32sim's `examples/mosaico-demo`, C on ESP-IDF v6.1); the Rust
> binding is Trial T4, because oxivgl 0.9.2 wires esp-hal only on Xtensa. Boards:
> `waveshare-lcd4b` (S3), `mosaico` (S31). Crates: `oxivgl` =0.9.2 with `oxivgl-sys`
> (LVGL 9.5), esp-hal 1.2.3, esp-rtos 0.4.0 (an `InterruptExecutor`), `esp-alloc`
> 0.11.0. oxivgl names below were verified in oxivgl 0.7.0 through the author's S3
> project; all must be checked again in 0.9.2. Plan: Sections 2 (decision 7), 7, 8.1
> (item 4), 8.2, 8.3 and 11.

Chapters 11 and 14 drew with `embedded-graphics`, which is the right tool for a
status screen: you decide what to draw and when. A dashboard with tabs, scrolling
lists, a slider that follows a finger and a chart that redraws only its newest point
is a different problem. Somebody has to keep track of which widgets exist, which ones
changed, which part of the screen they cover, and which widget a touch landed on. That
somebody is a GUI toolkit, and on microcontrollers the toolkit most products use is
LVGL.

LVGL is a C library. It keeps a tree of widgets (a retained mode, as in a browser's
DOM), marks the areas that changed, renders them in software into small draw buffers,
and hands each buffer to a flush callback that you write for your panel. It reads input
through an input driver, also yours, and it advances animations and timers by a tick
you give it. Everything else happens in one function, the timer handler, which you
call in a loop. That is the whole contract, and each piece of it has a natural place in
an Embassy firmware.

The Rust side is a binding. This book uses oxivgl, which gives safe `no_std` bindings to
LVGL 9, an esp-hal flush pipeline for the S3 and an SDL2 backend for the desktop. On the
S3 the pieces fit together almost out of the box. On the S31 they do not yet, and that
turns out to be useful: the S31 makes you write the glue oxivgl's S3 feature writes for
you, and you start from a C program that already shows LVGL working on the same
emulated panel.

**In this chapter you will learn:**
- what LVGL is: a widget tree, draw buffers, a flush callback, an input driver, a tick
  and a timer handler
- which Rust bindings exist for LVGL, and why the book uses oxivgl, pinned exactly
- how LVGL's C sources are built for each chip, and what the build needs on your machine
- where LVGL's memory comes from: its pool, the Rust heap, internal RAM and PSRAM
- how to run LVGL in one Embassy task and reach it from other tasks
- how to connect a flush pipeline to Chapter 14's panels and Chapter 15's touch
- how to iterate on a UI on the desktop and confirm it in the emulator

## LVGL in one page

Plan:
- The widget tree, styles and events; invalidated areas rendered into one or two draw
  buffers; the flush callback and the "flush ready" signal; the input driver's read
  callback; the tick and the timer handler. A diagram of one frame.

## Bindings, and why oxivgl

Plan:
- The options: `lvgl` 0.6.2 (LVGL 8, not maintained at the same pace), raw bindgen over
  LVGL's headers, and oxivgl 0.9.2 (LVGL 9, safe wrappers, `no_std`, esp-hal flush
  pipeline, SDL2 host backend). The author already ships LVGL 9.5 on an S3 through
  oxivgl 0.7.0.
- oxivgl is pre-1.0 and not API-stable: pin `=0.9.2` and its `oxivgl-sys`, and keep
  Appendix C's change list. What still needs raw `oxivgl-sys` calls (the author's
  project calls `lv_display_set_color_format` and `lv_mem_monitor`).

## Building LVGL's C for the chip

In the author's S3 project, `oxivgl-sys`'s build script downloads LVGL's 9.5.0 sources
(a SHA-256-pinned tarball), compiles them with the `cc` crate and generates the Rust
declarations with bindgen. That makes the firmware's build depend on four things beyond
Cargo: a C cross-compiler for the target, a libclang for bindgen, the target's C headers,
and an `lv_conf.h` with your LVGL configuration.

Plan:
- The S3 setup, from that project: `DEP_LV_CONFIG_PATH` names the directory with
  `lv_conf.h`; `CC_xtensa_esp32s3_none_elf` picks Espressif's GCC (another compiler
  emitted big-endian objects that failed to link); `BINDGEN_EXTRA_CLANG_ARGS` gives
  bindgen the Xtensa newlib sysroot; libclang from espup's toolchain. Check each for
  oxivgl 0.9.2.
- `lv_conf.h`: 16-bit color, `LV_USE_OS` none, pool size, fonts, refresh period; and
  a build without network access (vendor the tarball; check how 0.9.2 allows it).
- The S31: does `oxivgl-build` compile LVGL for `riscv32imafc` (T4, question 1)?

## Where LVGL's memory comes from

Plan:
- LVGL's own pool (`LV_MEM_SIZE`, a static in internal RAM; the author's 1024 × 600 UI
  sets 48 KiB) for widgets and styles, versus routing LVGL's allocations to `esp-alloc`
  (the C demo uses the C library's `malloc` instead).
- Draw buffers: `LvglBuffers` in internal RAM, a few lines of the panel each. oxivgl
  serves draw buffers and render scratch from the Rust global allocator, so that
  allocator must be internal RAM for speed.
- PSRAM holds the framebuffer of an RGB panel (Chapter 14) and nothing LVGL renders
  into directly: software rendering into PSRAM is slow, and on the S3 it competes with
  the scanout.
- Measuring: `lv_mem_monitor`, `esp_alloc::HEAP` statistics, and the main stack.

## One UI task

LVGL is not thread-safe: every call into it must come from the same task, the one that
runs the timer handler. That rule fits Embassy well. The UI task owns LVGL completely,
and other tasks never touch a widget. Sensor tasks send values through channels or
publish them in a `Watch`, the UI task drains them between timer runs, and events from
widgets travel back the same way.

Plan:
- oxivgl's `View` trait (`create` builds the tree, `update` runs each cycle and returns
  a `NavAction`) and `run_app`, which initializes LVGL, calls `create`, then loops over
  `update` and the timer handler, and never returns. `oxivgl::timer::Timer` for slower
  periodic work inside the view.
- The flush runs elsewhere: oxivgl's flush pipeline hands each rendered area to a flush
  task, and its wait callback spins inside the LVGL task until the flush task answers.
  The two must therefore run on different executors: the flush (and, on the lcd4b, the
  scanout) on an esp-rtos `InterruptExecutor`, LVGL on the thread executor.
- Input: a static `PointerState` set by Chapter 15's touch task, read by a `PointerIndev`.

## The S3: oxivgl's pipeline on `waveshare-lcd4b`

Plan:
- `DisplayOutput` with `show_raw_data(x, y, w, h, data)`: copy the rendered area into
  Chapter 14's PSRAM framebuffer; `flush_frame_buffer` as the flush task.
- Byte order: oxivgl registers the display as RGB565 with swapped bytes, right for SPI
  panels; the RGB bus wants native order, so the author's project switches the format
  with one raw call before anything renders.

```rust
// Illustrative shape, after the author's S3 project (oxivgl 0.7.0); check in 0.9.2.
async fn show_raw_data(&mut self, x: u16, y: u16, w: u16, h: u16, data: &[u8])
    -> Result<(), UiError>; // copy h rows of w pixels into the framebuffer at (x, y)
```

## The S31: from the C reference to Rust glue

Start by running what already works. esp32sim ships the Mosaico demo's images (an
ESP-IDF v6.1 build with LVGL 9.5.0 through Espressif's esp-mosaico-bsp, its LVGL memory
on the C heap, PSRAM enabled), so you can boot LVGL on the emulated S31 before writing a
line: `--board mosaico --flash-mb 16 --boot rom` with the demo's bootloader, partition
table and app, and `--imu-motion 1` to turn the board. The demo flushes in step with the
CO5300's TE, takes CST9220 touch, and prints a console line starting with `demo: ` for
every input. It is the reference for everything this section builds.

Plan:
- The glue, piece by piece (T4, question 2): a flush callback registered through
  `oxivgl-sys` that sends each area to Chapter 14's CO5300 driver as a window, waiting
  for TE, then signals LVGL that the buffer is free; a tick from `embassy-time`; LVGL's
  allocations routed to `esp-alloc`. The LVGL C calls involved, such as
  `lv_display_set_flush_cb`, `lv_display_flush_ready` and `lv_tick_set_cb` (check all in
  LVGL 9.5).
- SPI panels usually take RGB565 high byte first, which is why oxivgl registers the
  swapped format; check that the CO5300 model agrees, so no swap is needed here.
- Frames compared with the C demo's with `--tft-png` (T4, question 3), in Chapter 17.

> [!NOTE]
> **S31:** oxivgl 0.9.2 depends on esp-hal, esp-rtos and embassy-executor only under
> `cfg(target_arch = "xtensa")` and has chip features for `esp32` and `esp32s3` only, so
> its flush pipeline does not exist on the S31. If `oxivgl-build` compiles LVGL for
> RISC-V, the book adds the glue above and keeps oxivgl's widgets. If it does not, the
> S31 uses `oxivgl-sys` or its own bindgen binding behind a small safe wrapper. If
> neither works in time, Chapters 16 and 17 run on the S3 only and Appendix F becomes
> Chapter 17b, *A Rust-Native UI on the S31*.

## Iterating on the desktop

oxivgl's SDL2 backend runs the same `View` in a desktop window, with sensor values from
the logic crate's simulators. You iterate there, and the emulator confirms the chip
build and the flush path.

## Putting it together

Plan:
- `ch16_lvgl_hello`: a label, a button and a counter, touch through Chapter 15's driver;
  a script taps the button and the golden output and PNG show the count.
- `ch16_widgets`: a slider, a switch, an LED, a roller and a live touch readout, fed by
  a sensor task through a channel. S3 on `waveshare-lcd4b`; S31 on `mosaico` per T4.

## The Lab Monitor

The `lab-ui` crate begins: the UI task, its channels, and the flush glue per board.

## Common pitfalls

Plan: LVGL called from two tasks, the flush task on LVGL's executor (a deadlock),
draw buffers in PSRAM, swapped bytes, a stopped tick, an `lv_conf.h` not picked up.

## On a board

Plan: from the author's S3 project: prints with no serial monitor attached can stall
in a critical section and delay the panel; measure the pool, heap and main stack.

> [!IMPORTANT]
> **Open questions.** T4 decides the S31 shape (plan, Section 8.3). Re-check every oxivgl
> name used here in 0.9.2 (`run_app`, `View`, `NavAction`, `LvglBuffers`,
> `flush_pipeline::{DisplayOutput, UiError, flush_frame_buffer}`, `PointerState`,
> `PointerIndev`, `Timer`; `oxivgl::mem::reserve_pool` appears only in a comment (check)),
> the `oxivgl-sys` version that 0.9.2 uses, its build-time download and environment
> variables, and whether its build needs Python packages. The plan's Section 7 puts
> LVGL's draw buffers in PSRAM; the author's S3 project keeps them in internal RAM for
> speed: decide and fix the plan. Decide channels versus atomics for UI input (the S3
> project uses atomics).
