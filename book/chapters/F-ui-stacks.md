# Appendix F · Other UI Stacks

The book builds its user interfaces with LVGL through oxivgl (Chapters 16 and 17). That
is a choice, not the only way to put a dashboard on a microcontroller's screen, and it
has costs: a C library in your build, a C compiler for each chip, and a heap. This
appendix sets out the two alternatives a Rust programmer is most likely to weigh,
embedded-graphics on its own and Slint, next to LVGL, and says when each fits.

The book's plan kept a second job for this appendix: if LVGL could not be made to run
from Rust on the ESP32-S31, it would have become a chapter on a Rust-native UI for that
chip. Trial T4 found that oxivgl runs on both chips with the same glue (Chapter 16), so
the appendix stays a comparison.

## What a UI stack does for you

Every stack in this appendix ends at the same place: pixels in a buffer, sent to a
panel by a driver like the ones of Chapters 11 and 14. What differs is how much of the
work between your data and those pixels the stack does:

- **Drawing:** lines, shapes, text in a font, images.
- **Layout:** where things go, and where they go when the text or the screen changes.
- **Widgets:** buttons, sliders, charts, lists, tabs, keyboards, with their states.
- **Input:** turning touch points and key presses into events on the right widget
  (Chapter 15 does the low half of this).
- **Redraw:** knowing which parts of the screen changed, and redrawing only those.
- **Memory:** where all of that lives, statically or on the heap.

embedded-graphics does the first item and leaves the rest to you. LVGL and Slint do
all six.

## embedded-graphics alone

embedded-graphics (0.8) is a pure-Rust drawing library. A display driver implements
one trait, `DrawTarget`, from the companion crate `embedded-graphics-core`, and
everything that implements `Drawable` can draw on it: primitives such as `Rectangle`
styled by a `PrimitiveStyle`, `Text` in a `MonoTextStyle`, and images. It needs no
allocator, no C and no build script, so it runs on both chips with the toolchains you
already have. The book uses it in Chapter 11 with `mipidsi` for the first Lab Monitor
screen, and its `Framebuffer` type is one way to draw into memory first and flush in
one transfer.

```rust
// Illustrative: a reading drawn with embedded-graphics on any DrawTarget.
let style = MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE);
Text::new("21.4 C", Point::new(16, 40), style).draw(&mut display)?;
```

What you write yourself is everything above drawing: where each value goes, which
screen is showing, what a touch at (x, y) means, and which rectangles to redraw when a
value changes. For one screen with a few numbers that is a page of code. For tabs,
scrolling lists, charts and a settings page with sliders it becomes a widget toolkit
of your own.

The ecosystem fills some of the gap. embedded-graphics' README lists companion crates
for layout (`embedded-layout`), wrapped text (`embedded-text`), more fonts
(`u8g2-fonts`, `profont`), image formats (`tinybmp`, `tinytga`, `tinyqoi`), plots
(`embedded-plots`), off-screen canvases (`embedded-canvas`) and DMA-friendly
framebuffers (`embedded-graphics-framebuf`). They are maintained independently, so
check each one's version against embedded-graphics 0.8 before you use it.

**When it fits:** small panels and monochrome OLEDs, one or a few fixed screens,
instruments that show numbers and simple graphs, firmware where every kilobyte of
flash and RAM is counted, and projects that must not depend on C. It is also the
quickest way to test a new display driver, since anything that implements
`DrawTarget` can show a rectangle.

## Slint

Slint is a UI toolkit written in Rust, with its own declarative language: you describe
the interface in `.slint` files (elements, layouts, properties, bindings and
callbacks), and a build step compiles them into Rust. Your code sets properties and
handles callbacks; Slint decides what to redraw. On a microcontroller it renders with
its software renderer, which draws into a buffer you provide, either a whole frame or
one line at a time, so a large panel does not need a full framebuffer in RAM. You
supply a platform: how time advances, how the window learns its size, and how touch
reaches it. That glue is the same kind of code as Chapter 16's LVGL glue, written in
Rust against Rust traits.

Because both the toolkit and its renderer are Rust, Slint needs no C compiler, and it
builds wherever Rust does, the stable RISC-V target of the S31 included. That is the
property that would have made it the S31's UI stack if LVGL had not followed there.

What to weigh:

- **A heap.** Slint uses `alloc` for its element tree and strings, so it needs
  esp-alloc. How much depends on the interface; the book has not measured it, so
  measure your own screens with esp-alloc's statistics (Chapter 8) before you size the
  heap.
- **Flash size.** A toolkit with a compiled UI language costs more flash than
  embedded-graphics. Measure it with `cargo bloat` (Chapter 26) before you commit.
- **The license.** Slint is offered under several licenses, and their terms for
  embedded devices differ from the MIT or Apache-2.0 of the rest of the book's stack.
  Read them for your product before you choose it.
- **Tooling.** Slint has its own language, a live preview and editor support, which
  helps a team where someone other than the firmware author designs the screens.

The version on crates.io when this was written (December 2026) was 1.19.1. The book has not built
Slint for either chip; a project that does should pin it exactly, as the book pins
oxivgl, and check the names of the software renderer's API against that release.

**When it fits:** dashboards with many screens and real widgets, teams that want a
designer's workflow, and chips where a C toolchain is a problem. It costs a heap, more
flash than embedded-graphics, and a license decision.

## LVGL through oxivgl

The book's choice, for reasons Chapter 16 gives in full. LVGL is a C library with a
retained widget tree, a large set of mature widgets (charts, arcs, scales, tabs, lists,
keyboards), styles and themes, and wide use on microcontrollers. oxivgl wraps it in safe
`no_std` Rust and provides a flush pipeline for esp-hal on both chips, and an SDL2
backend for the desktop. The author already ships LVGL 9.5 through oxivgl on a real S3
board.

What it costs: LVGL's C sources are compiled for the chip in your build, which needs
Espressif's GCC on the S3 and a RISC-V C compiler on the S31; LVGL is not
thread-safe, so it lives in one task that others reach through channels; and it
allocates, from a static pool of its own, 64 KiB in the book, next to two draw buffers
of 37.5 KiB each in internal RAM (Chapter 16).

**When it fits:** touch dashboards with many widgets, when you want LVGL's widget set
and its documentation, and when a C toolchain in the build is acceptable.

## Side by side

| | embedded-graphics | Slint | LVGL (oxivgl) |
| --- | --- | --- | --- |
| Written in | Rust | Rust, plus the `.slint` language | C, with Rust bindings |
| Toolchain | Rust only | Rust only | Rust and a C compiler per chip |
| Heap | not needed | needed | needed |
| Widgets and layout | yours to write | built in | built in |
| Redraw tracking | yours to write | built in | built in |
| Desktop iteration | `embedded-graphics-simulator` | Slint's own preview and desktop backends | oxivgl's SDL2 backend |
| In the book | from Chapter 11 on | not used | Chapters 16, 17, 25 |

Some older projects use the `lvgl` crate (0.6.2), which binds LVGL 8 and is not
maintained at oxivgl's pace. The book does not use it.
