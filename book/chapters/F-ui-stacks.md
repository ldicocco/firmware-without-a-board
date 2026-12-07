# Appendix F · Other UI Stacks

The book builds its user interfaces with LVGL through oxivgl (Chapters 16 and 17). That
is a choice, not the only way to put a dashboard on a microcontroller's screen, and it
has costs: a C library in your build, a C compiler for each chip, and a heap. This
appendix sets out the two alternatives a Rust programmer is most likely to weigh,
embedded-graphics on its own and Slint, next to LVGL, and says when each fits.

It also has a second job. If trial T4 finds that neither oxivgl nor a thin binding of
LVGL's C can be made to work on the ESP32-S31 in time, Chapters 16 and 17 run on the
ESP32-S3 only, and this appendix becomes Chapter 17b, *A Rust-Native UI on the S31*
(the last section).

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
property that makes it the first candidate for Chapter 17b.

What to weigh:

- **A heap.** Slint uses `alloc` for its element tree and strings, so it needs
  esp-alloc, as LVGL does (check how much for the dashboard in the trial).
- **Flash size.** A toolkit with a compiled UI language costs more flash than
  embedded-graphics. Measure it with `cargo bloat` (Chapter 26) before you commit.
- **The license.** Slint is offered under several licenses, and their terms for
  embedded devices differ from the MIT or Apache-2.0 of the rest of the book's stack.
  Read them for your product before you choose it.
- **Tooling.** Slint has its own language, a live preview and editor support, which
  helps a team where someone other than the firmware author designs the screens.

The version on crates.io when this was written was 1.19.1. The book has not built
Slint for either chip yet; Chapter 17b would pin it exactly, as it pins oxivgl, and
check the names of the software renderer's API against that release.

**When it fits:** dashboards with many screens and real widgets, teams that want a
designer's workflow, and chips where a C toolchain is a problem. It costs a heap, more
flash than embedded-graphics, and a license decision.

## LVGL through oxivgl

The book's choice, for reasons Chapter 16 gives in full. LVGL is a C library with a
retained widget tree, a large set of mature widgets (charts, arcs, scales, tabs,
lists, keyboards), styles and themes, and wide use on microcontrollers.
oxivgl wraps it in safe `no_std` Rust and, on Xtensa, provides an esp-hal flush
pipeline. The author already ships LVGL 9.5 through oxivgl on a real S3 board.

What it costs: LVGL's C sources are compiled for the chip in your build, which needs
Espressif's GCC on the S3 and a RISC-V C compiler on the S31; LVGL is not
thread-safe, so it lives in one task that others reach through channels; and it
allocates, which the book routes to esp-alloc. On the S31 the C side is proven,
since esp32sim's `mosaico-demo` runs LVGL 9.5 on the Mosaico's round panel, but
oxivgl 0.9.2 enables its esp-hal glue only on Xtensa. Trial T4 decides whether the
book's own glue, or a thin binding over `oxivgl-sys`, closes that gap.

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
| In the book | from Chapter 11 on | Chapter 17b, if needed | Chapters 16, 17, 25 |

Some older projects use the `lvgl` crate (0.6.2), which binds LVGL 8 and is not
maintained at oxivgl's pace. The book does not use it.

## Chapter 17b: if LVGL cannot follow on the S31

The plan for this case is fixed in advance, so that the rest of the book does not
depend on how trial T4 ends.

- **Chapters 16 and 17** run on the S3 only, and say plainly that what is missing on
  the S31 is the Rust binding, not the chip: esp32sim's C demo draws LVGL on the
  emulated Mosaico.
- **Chapter 17b** builds the round instrument face of Chapter 17 for the Mosaico in
  pure Rust, on Chapter 14's CO5300 driver and Chapter 15's touch. It uses Slint's
  software renderer if the trial shows it fits the S31's RAM and flash with the Lab
  Monitor's other tasks, and embedded-graphics otherwise. Its frames are captured with
  `--tft-png` and compared with the C demo's, as Chapter 17 would have done.
- **The capstone** (Chapter 25) keeps one `lab-core` crate for the logic and gets two
  UI crates, one per chip. The split between logic and hardware that the book keeps
  from Chapter 6 on is what makes that a small change.

> [!NOTE]
> This section waits for trial T4. If oxivgl builds for `riscv32imafc` and the book's
> glue reproduces the demo's frames, or a thin binding does, there is no Chapter 17b
> and this appendix stays a comparison.
