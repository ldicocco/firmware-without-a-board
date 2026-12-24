# Framebuffers, PSRAM and Large Panels

Chapter 11's panel had 76,800 pixels and memory of its own: you sent it a rectangle and
it kept the picture. The panels on the Lab Monitor's real boards are larger, and one of
them has no memory at all. The Waveshare ESP32-S3-Touch-LCD-4B carries a 480 × 480
ST7701S on a parallel RGB bus. Such a panel shows only what arrives on its sixteen data
lines, line by line, sixty times a second, so the chip must stream every pixel of every
frame for as long as the screen is on. The picture has to live somewhere on the chip's
side, and at two bytes per pixel it needs 460,800 bytes: more than the S3 can spare
from its internal SRAM. That memory is PSRAM, and this chapter is where Chapter 8's
PSRAM stops being an exercise.

The AMOLEDs work the other way. The CO5300 on Waveshare's 1.8-inch AMOLED board and on
the Mosaico keeps its own frame memory and takes updates over quad SPI, a window at a
time. It needs no framebuffer on the chip, but it raises a different problem: if you
write a region while the panel is scanning it out, the top of the region shows the new
frame and the bottom the old one. The panel's tearing-effect (TE) signal says when it
is safe to write, and a driver that waits for it does not tear.

Both paths end with a picture drawn by `embedded-graphics` into memory you control, and
both meet the same questions: where the pixels live, who reads them when, and how fast.
The CO5300 path also ends in one driver that runs on both chips, the first time the
book's chip-independent design meets a device with real bandwidth.

**In this chapter you will learn:**

- how RGB565 pixels, stride and framebuffers are laid out, and what they cost
- what single and double buffering are, and why tearing happens
- how the S3's LCD_CAM drives an RGB panel from a PSRAM framebuffer, directly or through
  bounce buffers that an interrupt refills
- how to bring up a panel whose init commands go through an I/O expander
- how a QSPI AMOLED takes windows of pixels, and how to send them in step with TE
- how to write one panel driver for two chips, with board details kept outside it
- how to measure frame rate in emulated time, and what that number means

## What runs where

Trial T3 tried esp-hal's LCD_CAM and SPI drivers in esp32sim first
(`trials/t3-displays`). Every run in this chapter is emulated, in esp32sim 0.5.0, on the
board the table names.

| Program | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| `ch14_rgb_direct` | `waveshare-lcd4b`: LCD_CAM in DPI mode, from PSRAM | no: esp-hal 1.3 has an S31 LCD_CAM driver, but esp32sim does not model the S31's LCD_CAM, and the Mosaico has no RGB panel |
| `ch14_rgb_panel` | `waveshare-lcd4b`: bounce buffers, double buffering | no, as above |
| `ch14_amoled` | `waveshare-amoled18-v2`: CO5300, 368 × 448 | `mosaico`: CO5300, 480 × 480 |

The two RGB programs are S3-only through `required-features`, as Chapter 13's were.
`ch14_amoled` is one source file for both chips.

## Pixels, stride and buffers

A framebuffer is a picture in memory: every pixel of a frame, row after row. The book
uses RGB565 throughout, five bits of red, six of green and five of blue in one `u16`,
two bytes per pixel. That is enough color for instruments, and half the memory of 24-bit
color.

Two bytes raise the question of which comes first. An SPI panel takes each pixel high
byte first, as Chapter 11's canvas wrote them. The S3's LCD_CAM reads memory as
little-endian 16-bit words and puts each word on its sixteen data lines as it is, so an
RGB framebuffer holds the low byte first. The chapter's logic crate names the choice:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/framebuffer.rs:order}}
```

Get it wrong and every color changes: red, `0xF800`, read with its bytes swapped is
`0x00F8`, a dark blue-green. The logic crate's first test checks exactly that.

### Stride

The second number a framebuffer needs is its **stride**: how many bytes from the start
of one row to the start of the next. For a packed frame it is the width times two, 960
bytes for a 480-pixel row. It can be more. A DMA engine may want each row to start on
an aligned address, a controller's memory may be wider than its glass, and a
framebuffer that holds a part of a larger picture has the larger picture's stride.
The bytes past a row's last pixel belong to no pixel.

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/framebuffer.rs:framebuffer}}
```

`Framebuffer` borrows its bytes rather than owning them: the same type wraps a static
array, a `DmaTxBuf`'s memory or a vector in PSRAM. `new` checks the shape once, so the
drawing code can rely on it. The checks return a `ShapeError` with `Display` and
`core::error::Error`, the book's usual driver error shape.

Where a pixel starts follows from the stride:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/framebuffer.rs:offset}}
```

The conversions go through `try_from`, so a negative coordinate is `None`, not an
enormous index. That makes clipping free: a pixel off the frame has no offset.

The `DrawTarget` implementation is Chapter 11's canvas with a stride:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/framebuffer.rs:draw_target}}
```

`draw_iter` is all `embedded-graphics` needs. `fill_solid` is an optional override, and
it is worth having: a clear or a filled rectangle is a run of identical bytes in each
row, and filling runs is much faster than placing pixels one by one. The method clips
the rectangle to the frame, finds the offsets of its first and last pixels, and fills
`run` bytes in each row with `chunks_mut(stride)`. A host test draws the same rectangle
both ways and compares the bytes.

### Sizes

The book's panels, in RGB565:

| Panel | Pixels | One frame | Where the frame lives |
| --- | --- | --- | --- |
| ILI9341 (Chapter 11) | 240 × 320 | 150 KiB | the panel's memory |
| ST7701S (`waveshare-lcd4b`) | 480 × 480 | 450 KiB | PSRAM, streamed by LCD_CAM |
| CO5300 (`waveshare-amoled18-v2`) | 368 × 448 | 322 KiB | the panel's memory |
| CO5300 (`mosaico`) | 480 × 480 | 450 KiB | the panel's memory |

The S3 has 512 KiB of internal SRAM in all, for code, stacks, statics and Wi-Fi later.
A 450 KiB frame does not fit beside them, two frames certainly not. Both chips have
PSRAM: 8 MiB on the S3 boards, 16 MiB in the S31's package.

### Single buffering, double buffering and tearing

A panel shows a frame by scanning it, top to bottom, about sixty times a second.
Drawing a frame takes time too. If you draw into the memory the panel is scanning,
**single buffering**, the scan can overtake the drawing: the top of the panel shows the
new frame, the bottom the old one, with a line between them that moves from frame to
frame. That line is a **tear**. With a slowly changing screen it is a flicker; with a
moving needle it is a needle in two pieces.

**Double buffering** separates the two. The panel scans the *front* buffer while the
program draws the *back* buffer; when the back buffer is finished, the two swap, at the
moment a new scan starts. The panel only ever shows finished frames. It costs a second
frame of memory, and it moves the problem to the swap: it must happen between scans,
never during one.

A panel with its own memory gives you a third option, **partial updates**: send only
the rectangles that changed, as Chapter 11 did with tiles. The panel's memory is the
front buffer, and the question becomes when to write into it, which is what TE answers.

## The S3's RGB interface on `waveshare-lcd4b`

An RGB panel, also called a DPI panel (display pixel interface), has no memory and no
commands on its data bus. It has sixteen data lines, one per bit of a pixel, and four
control lines:

- **PCLK**, the pixel clock: the panel takes one pixel at each rising edge.
- **HSYNC**, a pulse at the start of each line.
- **VSYNC**, a pulse at the start of each frame.
- **DE**, data enable: high while the data lines carry visible pixels.

A line is not just its 480 pixels. It is a sync pulse, a **back porch** of idle clocks,
the active pixels, and a **front porch**, a habit kept from cathode-ray tubes that gave
the beam time to return. A frame has the same shape in lines. A panel's datasheet
gives the numbers, and the logic crate holds this board's as data:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/timing.rs:axis}}
```

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/timing.rs:timing}}
```

A line takes 520 clocks, a frame 510 lines, so a frame is 265,200 clocks: 16,575 µs at
16 MHz, 60.331 frames a second. While a line's active part is on the wire the pixels
leave memory at 32 MB/s, and the average over a frame is 27.8 MB/s. That stream never
stops while the screen is on. Keep the figure in mind; it is the reason for most of
this chapter.

Where did these numbers come from? Not from a datasheet. Waveshare publishes the board,
but the timing a panel actually works with is whatever its maker's firmware programs.
The book ran a firmware image that ships with esp32sim for this board,
`web/wasm/fw/public/panel-demo.bin`, under `--debug lcd`, and read the values back from
LCD_CAM's registers. The pins came the same way, from the GPIO matrix
(`--peek`). Reading a working firmware's registers in an emulator is a legitimate way
to recover a board's facts when its sources are not at hand, and a good one to check
them when they are.

### The board's pins

The board's display takes twenty pins of the S3, plus the I²C bus to its expander. They
are a parameter struct in the board module, so that the driver can take them as one
value:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/board.rs:lcd4b_parts}}
```

Data line `n` carries bit `n` of the pixel: blue on lines 0 to 4, green on 5 to 10,
red on 11 to 15. The board routes red to GPIOs 10 to 14 and blue to 40, 41, 42, 2 and
1, the opposite of the example in esp-hal's documentation, which is for Espressif's own
development board. Copy a pin list from a different board and red and blue swap
places, a mistake the test pattern below makes obvious at a glance.

Moving twenty-five fields out of `Peripherals` by hand in every program is noise, and
a function cannot do it without taking the whole struct. A macro can:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/board.rs:lcd4b_macro}}
```

`lcd4b_parts!(peripherals)` expands to the struct literal, which moves those fields
and leaves the others in `peripherals` for the rest of the program.

### esp-hal's DPI driver

LCD_CAM in DPI mode is esp-hal's `lcd_cam::lcd::dpi::Dpi`. Its `Config` holds the clock
and the frame's shape:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:dpi_config}}
```

Two details need care. esp-hal's `FrameTiming` calls the blank part before the active
area the "front porch", where a datasheet calls it sync plus back porch, so
`before_active` does that sum in one place. And `enable_2byte_mode` sends each pixel as
one 16-bit word on all sixteen lines, rather than as two bytes on eight.

The driver itself is built with one `with_` call per pin:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:lcd4b}}
```

`with_frequency` takes the pixel clock you want. An S3 erratum requires LCD_CAM's
clock divider to be at least 2, so esp-hal doubles the requested rate internally and
divides it back down: ask for 16 MHz and the panel gets 16 MHz. A firmware that
programs the registers itself shows the same divider of 2 at the end of its clock
chain.

`Dpi::send(next_frame_en, buffer)` starts a transfer. With `next_frame_en` false,
LCD_CAM sends one frame from the buffer and stops; you wait for it and send the next.
With `next_frame_en` true it goes on to a new frame each time the DMA delivers one,
which only makes sense if the DMA never runs out of pixels. ESP-IDF's RGB driver uses
the second mode, with a ring of DMA descriptors whose last points back to its first.
This chapter does too, for a reason the emulator gave:

> [!NOTE]
> **Emulator:** in one-shot mode (`send(false, …)`), esp32sim's LCD_CAM never clears
> LCD_START at the frame's end, so `DpiTransfer::is_done` never turns true and a
> frame-by-frame loop waits forever after the first frame (found in Trial T3; the plan's
> Section 14 lists it among the emulator's gaps). Continuous mode on a descriptor ring
> works, and is what a real RGB panel wants anyway: the panel expects its clock without
> a gap between frames.

### A ring of descriptors

Chapter 11 met DMA descriptors as something esp-hal's buffer types manage. A ring is
not among those types, so the chapter writes one:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:circular}}
```

`new` takes the pieces of memory in order, each a pointer, a length and whether it
ends with an EOF ("end of frame", really end of a transfer unit). It fills one
descriptor per piece and links each to the next, the last to the first. A descriptor's
length is 12 bits, at most 4,095 bytes, so a 460,800-byte frame takes 115 descriptors:
114 of 4,032 bytes, 63 bursts of 64 each, and a last one of 1,152.

The `DmaTxBuffer` trait is how esp-hal's drivers take any DMA buffer. It is an `unsafe`
trait: implementing it promises the driver that the descriptors stay valid and the
memory stays put for the transfer. `prepare` returns the first descriptor and how the
DMA should treat the memory. `check_owner: Some(false)` tells the DMA not to check the
descriptors' owner bits, and `auto_write_back: false` not to write them back, so the
same ring can go round forever without the CPU handing descriptors back to the DMA.
`accesses_psram` says whether the pieces are in PSRAM. `burst_align` is the alignment
the buffer guarantees, the largest burst that every piece's start is a multiple of,
which `new` works out from the addresses (`burst_for`). The burst size is not the
buffer's to choose: it is the driver's DMA configuration, which the next program sets.

### Scanning straight from PSRAM

The first program, `ch14_rgb_direct`, does the simplest thing: one framebuffer in
PSRAM, the DMA reading it round and round.

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_rgb_direct.rs:framebuffer}}
```

Chapter 8 introduced `psram_allocator!` and the allocators of `allocator-api2`;
`DmaCompatibleExternalMemory` aligns the frame to 64 bytes, the cache line, as the DMA
needs. `Vec::leak` turns the vector into a `&'static mut [u8]`, since the frame lives
as long as the program. The frame is then wrapped in a `Framebuffer`, little-endian for
LCD_CAM, and a test pattern is drawn into it:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/scene.rs:test_pattern}}
```

The pattern is built to fail visibly. Swapped bytes turn the bars into other colors,
swapped red and blue data lines exchange the red and blue bars, a wrong stride slants
every edge, and a missing row at the top or the bottom takes the white edge with it.

Starting the scanout is where the cache comes in:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:direct}}
```

The CPU drew the frame through its data cache, and some of those writes may still be
in cache lines, not in PSRAM. The DMA reads PSRAM directly. `DmaAlignedMut::new`
checks that the frame is memory a DMA can read, aligned as it must be, and
`writeback` pushes the frame's cache lines out to PSRAM. Without it, the panel can show
what PSRAM held before the CPU drew, in stripes as wide as the lines that had not been
written back.

Before it starts the transfer, `start` asks the DMA for 64-byte bursts from external
memory with `apply_dma_config`: PSRAM gives its best in bursts of a cache line, and
every piece of the ring holds whole bursts.

The interrupt is the second new thing. The DPI driver owns DMA channel 0 but takes no
interrupt from it, so the program binds its own handler to `DMA_OUT_CH0` and enables
the channel's EOF interrupt with a register write. Each frame's last descriptor has
its EOF bit set, so `frame_sent` runs once per frame and ticks a `FrameClock` in a
`Mutex<RefCell<…>>`, Chapter 4's pattern for state an interrupt shares. The order
matters: creating a blocking DMA channel, which `Dpi::new` does, disables the
channel's interrupt, so the handler is bound after the driver exists, in `start`.

The `FrameClock` is a small type of the logic crate, which the AMOLED program uses too:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/frames.rs:clock}}
```

It reports the average rate and the shortest and longest gap between frames, because
one long gap is a visible stutter that an average hides. The program then waits a
second, with the CPU doing nothing at all:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_rgb_direct.rs:start}}
```

```text
{{#include ../../code/firmware/ch14-large-panels/golden/ch14_rgb_direct-s3.txt}}
```

The frame came from the first byte of PSRAM, `0x3c03_0000`: esp-hal maps PSRAM after the
pages the flash already uses (Chapter 8), three of them in this program. Sixty frames in
a second at 60.243 Hz, against 60.331 Hz computed: 0.15 % slow. That difference is the
emulator's, not the program's. esp32sim spreads each frame's bytes over the whole frame
period and rounds a fraction of a byte away at each step, so its frames run about 24 µs
long. A board's frame takes the 16,575 µs the timing says.

![The RGB panel of the Waveshare ESP32-S3-Touch-LCD-4B, 480 × 480, from ch14_rgb_direct: eight vertical color bars over the top two thirds (white, yellow, cyan, green, magenta, red, blue, black), and under them a ramp of 32 grays from black on the left to white on the right.](../images/screens/ch14-rgb-direct-s3.png)

The bars are in order, red where red should be: the byte order, the data lines and the
timing are right.

> [!NOTE]
> **On a board:** on the S3, flash and PSRAM share one SPI memory controller. While the
> DMA reads a framebuffer from PSRAM, every cache miss of the CPU, on code in flash or
> data in PSRAM, competes with it for the same bus. When the DMA does not get its bytes
> in time, LCD_CAM sends whatever it has, and the panel shifts or flickers. Direct
> scanout works while the CPU is quiet, as here; with LVGL rendering into the same
> PSRAM it often does not. ESP-IDF's answer, and the next section's, is bounce buffers.
> The emulator does not model the shared bus, so it cannot show the problem.

### Bounce buffers

A **bounce buffer** is a small block of internal RAM that the DMA reads instead of
PSRAM. Internal RAM is not on the shared bus, so the DMA always gets its bytes on time.
The CPU copies the framebuffer into the blocks, a few lines at a time, just after the
DMA has finished with each. The copy reads PSRAM too, but through the cache and at the
CPU's pace, with a deadline measured in hundreds of microseconds rather than the DMA's
nanoseconds.

The chapter uses two blocks of sixteen lines. The DMA reads block 0 (lines 0 to 15),
then block 1 (lines 16 to 31); while it reads block 1, the CPU fills block 0 with lines
32 to 47, and so on round the ring. A frame is thirty **segments** of sixteen lines,
taking turns in the two blocks.

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/bounce.rs:bounce}}
```

`segments` refuses a layout whose blocks do not divide the frame evenly, because the
ring of blocks must start again exactly where a frame starts. `deadline_ns` is the
budget: from the moment the DMA finishes a block until it comes back to it, it reads
every other block, so with two blocks of sixteen lines the CPU has sixteen line times,
520 µs, to refill one. More blocks or more lines give more time and take more RAM.

The bookkeeping, which segment goes into which block next, is easy to get wrong and
easy to test on the host, so it is a type of its own:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/bounce.rs:refill}}
```

`done(block)` is called when the DMA has finished `block`, and answers which segment to
copy into it, whether that segment starts a frame, and how many blocks were missed. A
missed block is one that finished without a call, because the interrupt came too late.
The DMA is already reading such a block again, with its old lines, and the panel shows
those sixteen lines twice: a tear. The refill plan cannot undo that, but it moves on
past the missed blocks so that it stays in step with the scan, and it counts them. A
property test checks that, for every layout `segments` accepts, each segment is copied
once a frame and in order; a unit test checks that a missed block is counted and that
the plan stays in step after it.

The program's side keeps the blocks and their descriptors in statics:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:bounce_layout}}
```

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_rgb_panel.rs:statics}}
```

`#[repr(C, align(4))]` gives each block the word alignment the DMA needs in internal
RAM. Chapter 8's `ConstStaticCell` hands out `&'static mut` references to them, once.

### The refill interrupt

Everything the interrupt needs sits in one struct, in a `Mutex<RefCell<Option<…>>>`:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:shared}}
```

`front` is the framebuffer on the panel. `pending` is one the program wants on the
panel next, and `retired` the one it replaced. Those three fields are double
buffering. The interrupt does the rest:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:refill_interrupt}}
```

Each block's last descriptor ends with an EOF, and the DMA's `OUT_EOF_DES_ADDR`
register says which descriptor raised it, so `block_sent` knows which block finished
without counting interrupts. It asks the refill plan for the segment to copy. If that
segment starts a frame and a framebuffer is pending, this is the moment to swap: the
panel is about to start a frame, and every line of it will come from the new front.
Then it copies sixteen lines, 15,360 bytes, into the block.

The interrupt runs at priority 3, high enough that the book's other interrupts do not
hold it up, and it preempts any task. Its work runs inside a critical section, because
the program's side takes the same lock; the program's sections only move a reference
or copy the counts, a few instructions, well inside the 520 µs.

The bounce path needs no cache write-back. The CPU wrote the framebuffer through the
cache and reads it back through the same cache, and the DMA only reads the blocks in
internal RAM, which has no cache.

### Presenting a frame

The program's side starts the scanout and presents frames:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:scanout}}
```

`start` fills both blocks with the frame's first two segments, builds an eight-
descriptor ring over them (each block in four pieces, its last with the EOF), records
the two EOF addresses, puts the shared state in place, and starts LCD_CAM. `present`
hands a finished framebuffer to the interrupt and waits on an Embassy `Signal` until
the interrupt has swapped it in. It returns the old front, which nothing reads any more:
the program's next back buffer. Ownership makes the protocol hard to misuse: once a
framebuffer is presented, the program has no reference to it, and it gets one back only
when the scan has let go of it.

### Putting it together: `ch14_rgb_panel`

`ch14_rgb_panel` puts Chapter 11's Lab Monitor screen on the large panel. The title and
tiles are drawn whole into the back buffer each time, centered on 480 × 480:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/scene.rs:lab_screen}}
```

The program wakes the panel (the next section), allocates two framebuffers in PSRAM,
and starts the scanout on the first:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_rgb_panel.rs:start}}
```

These framebuffers come from `ExternalMemory`, not the DMA-compatible allocator: the
DMA never reads them, so any PSRAM will do. Then, ten times a second, it samples
Chapter 6's simulated heater, draws the whole screen into the back buffer, and presents
it:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_rgb_panel.rs:loop}}
```

```text
{{#include ../../code/firmware/ch14-large-panels/golden/ch14_rgb_panel-s3.txt}}
```

Read it from the bottom. 45 screens drawn and 45 swaps: every frame the program drew
reached the panel whole. 8,159 refills in 272 frames is thirty per frame, one per
segment, and not one block was missed. Drawing a whole screen took at most 8.6 ms of
emulated time, half a frame, which leaves room. The alarm went up at 3,400 ms, as in
Chapters 6 and 11.

![The Lab Monitor's screen on the Waveshare ESP32-S3-Touch-LCD-4B's 480 × 480 RGB panel, from ch14_rgb_panel: a blue title bar reading Lab Monitor in the middle of a black screen, a Temperature tile showing 29.91 °C at 4400 ms, a Highest tile showing 29.97 °C, and a red Alarm tile reading ALARM.](../images/screens/ch14-rgb-panel-s3.png)

The screen shows the reading of 4,400 ms, not the last line's 4,500 ms. The program
presented its last frame and printed its counts, and the run ended before that frame
had been scanned: the panel shows what the scan has reached, which is the point of
double buffering.

> [!NOTE]
> **On a board:** a late refill shows as a band of sixteen lines from an older frame,
> for one frame. Keep the `missed` counter on a debug screen while you develop; the
> book's author keeps one in the UI of a 1024 × 600 S3 project. If blocks are missed,
> use more of them, or longer ones, and keep the interrupt short. ESP-IDF's RGB driver
> can also place the refill code in internal RAM (`#[ram]` in Chapter 8's terms), since
> a refill that waits for a cache miss on its own code is the slowest kind.

## A panel behind an I/O expander

Before the ST7701S shows anything it needs an init sequence, and on this board that
sequence does not travel over the RGB bus. The ST7701S takes commands on a separate
three-wire SPI, nine bits a word. Waveshare did not spend three of the S3's pins on
it; the clock, data and chip select are outputs of a TCA9554 I/O expander at I²C
address 0x20 (I2C0, SDA 47, SCL 48): chip select on EXIO0, data on EXIO1, clock on
EXIO2. Each edge of each SPI bit is an I²C write. Finding this out is a skill no
datasheet teaches: reading the board, not the chip, to learn where a signal comes from.

### The TCA9554

The TCA9554 has eight pins and four registers: input, output, polarity inversion and
configuration. A driver for what this board needs is short:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/expander.rs:tca9554}}
```

It is generic over `embedded_hal_async::i2c::I2c`, like Chapter 9's drivers, so the
host tests run it against a fake bus. `new` writes the output register before the
configuration: a pin that becomes an output starts at the level already written,
rather than at whatever the register held. Here that keeps chip select high, inactive,
from the first moment. The driver remembers the output register, so `set` changes the
pins it is given and keeps the rest.

### A 9-bit SPI, two I²C writes a bit

A command is an opcode and its parameters, each a 9-bit word whose first bit tells
the panel which it is:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/expander.rs:command}}
```

Sending one over the expander is a loop over the words' bits:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/expander.rs:three_wire}}
```

Each bit is two writes: data with the clock low, then the same with the clock high,
which is when the panel samples it. Chip select stays low through the command and goes
high after it. The firmware the book read on this board used three writes a bit; two
are enough, since the panel only needs the data stable at the rising edge.

The sequence itself is data, a slice of `Command`s:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/expander.rs:init}}
```

That is all 35 commands. Most of them are the panel maker's tuning, voltages and gamma
curves in register banks selected by 0xFF, and only a handful are commands a datasheet
explains: sleep out (0x11, then 120 ms), memory access control (0x36), pixel format
(0x3A), inversion on (0x21) and display on (0x29). Like the timing, the table was
recovered from a firmware's run in esp32sim: `--debug i2c` logs every write to the
expander, and following the clock and data bits through those writes spells out the
commands. (`--buslog` does the same for panels bit-banged on GPIOs.) A host test drives
the whole table through a fake I²C bus that decodes the bits that way, and checks that
35 commands and 195 words arrive in 3,547 writes.

The firmware side is a loop:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/rgb.rs:panel_on}}
```

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_rgb_direct.rs:wake}}
```

It took 434 ms in `ch14_rgb_direct`'s output: 140 ms of waits the panel asks for, and
about 3,500 I²C writes at 400 kHz. Slow, and done once at boot. The function gives the
bus back at the end, because the board's touch controller (Chapter 15) is on it too.

> [!NOTE]
> **On a board:** the firmware the book read also made EXIO3 an output and held it low;
> this chapter's program leaves it an input. Check on the board's schematic what EXIO3
> and the expander's other pins drive (panel reset, touch reset, the backlight are the
> usual candidates) and set them before the init sequence. esp32sim's panel needs no
> reset and has no backlight, so a missing step there costs nothing in the emulator and
> a dark screen on the desk.

## QSPI AMOLEDs: windows, RAMWR and TE

The CO5300 has its own frame memory, so it is closer to Chapter 11's ILI9341 than to
the ST7701S: CASET and RASET open a window, RAMWR writes pixels into it, and RAMWRC
continues where the last write stopped. Chapter 11 drove it on the Mosaico; this
chapter adds Waveshare's 1.8-inch AMOLED board on the S3, and the tearing signal.

The framing is Chapter 11's, a command byte and a 24-bit address with the DCS command
in the middle, then the data on one line or four:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/co5300.rs:framing}}
```

### Geometry and windows

The two boards use the same controller with different glass. The Mosaico's round panel
is 480 × 480 from the controller's column 0. The 1.8-inch board's is 368 × 448, and its
first visible column is column 16 of the controller's memory. Forget the offset and the
picture lands 16 pixels left, its first columns off the glass. The offset belongs to
the board, not to the driver:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/qspi.rs:geometry}}
```

`window` turns a rectangle in panel coordinates into CASET's and RASET's four bytes
each, with the offset added, and refuses a rectangle that is not all on the glass.

### The tearing signal

The CO5300 scans its memory onto the glass top to bottom, about sixty times a second,
like any panel. A write that crosses the scan tears, exactly as single buffering does.
TEON (0x35) switches on the TE output: a pulse when the scan enters its vertical
blanking, the short pause between the last line and the first. A write that starts at
that edge has a frame's time before the scan comes round again, and if it is faster
than the scan, which a quad SPI at 80 MHz is, it stays ahead of the scan all the way
down. The driver's choice is an enum:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/co5300.rs:pace}}
```

Waiting for TE has a cost you can predict. If one frame takes a little longer than the
panel's period, drawing and sending included, the next TE pulse has just passed when
the driver is ready, and it waits almost a whole period for the one after. The frame
rate drops from 60 Hz to 30, not to 55. The measurements below show exactly that.

## One driver crate, two chips

Chapter 11 had two drivers and a type alias. This chapter's `Co5300` runs on both
chips, and knows neither a pin nor a chip:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/co5300.rs:panel}}
```

`SpiDma<'static, Async>` is the same type on both chips; only the DMA channel inside it
differs, and esp-hal hides that once the bus is built. The bus and the strip buffer are
`Option`s because a DMA transfer takes both by value and gives them back when it ends,
Chapter 11's buffer-moving pattern. If a transfer were dropped half-way, they would not
come back, and every later call returns `Error::Lost` rather than panicking.

```rust
{{#include ../../code/firmware/ch14-large-panels/src/co5300.rs:new}}
```

`new` sends the panel the five commands both boards need. The last, WRDISBV (0x51)
with 0xFF, is easy to forget: an AMOLED has no backlight to switch on, and the CO5300's
datasheet gives its brightness a power-on value of 0 (§7.5.38), so a panel that is
awake, on and full of pixels can still be dark. Powering the panel and taking it out of
reset is the board's business, and it differs: the Mosaico switches the supply with
GPIO 60 and resets the panel with GPIO 44, while Waveshare's board does both through a
TCA9554 and an AXP2101 power manager.

> [!NOTE]
> **Emulator:** esp32sim keeps the CO5300's sleep, display on/off and brightness since
> revision `09d66784` (pull requests #473 and #494), and the Mosaico's report prints
> them at the end of a run. While the display is off or the panel asleep, the emulated
> screen is black, as the glass would be; brightness is reported but not drawn. That
> report is how the book's driver lost its blind spot. Without WRDISBV, `ch14_amoled`'s
> run on the Mosaico ended with
>
> ```text
> [emu] mosaico: CO5300 54 RAMWR, 10121472 pixels, display on, awake, brightness 0; power on, reset released; 0 transactions dropped; gpio events 10; speaker amp off
> ```
>
> a perfect picture in the emulator and, by the datasheet, a black one on a board.
> With it, the line says `brightness 255`. Waveshare's AMOLED 1.8 keeps the same state
> but does not print it.

### Where the boards differ

Each board has an `amoled_board` module, selected by the chip feature, with the same
three items: a `GEOMETRY`, an `AmoledParts` struct of its pins, and an `amoled`
function that builds the bus and returns the panel. On the S3:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/board.rs:amoled_s3}}
```

On the S31, with the supply and the reset:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/board.rs:amoled_s31}}
```

The S31's `Amoled` keeps the two `Output`s in private fields. That says what the code
means: these pins hold the panel powered and out of reset for as long as the panel
lives, and nothing else may take them.

The program's only `cfg`s are the two parts literals, since each names its board's pins:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_amoled.rs:parts}}
```

> [!NOTE]
> **Emulator:** esp32sim's `waveshare-amoled18-v2` does not model the board's TCA9554
> and AXP2101, so its panel is powered and out of reset from the start, and the S3's
> `amoled` sends nothing to them. On a board, power the panel through the AXP2101 and
> release its reset through the expander before `Co5300::new`, in the order Waveshare's
> examples use.

### Sending an area

Both ways of putting pixels on the panel share one loop: open a window, wait for TE if
asked, and send the area strip by strip through the DMA buffer:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/co5300.rs:write_area}}
```

The strip buffer holds 15,360 bytes, sixteen rows of the widest panel, and a strip is
as many whole rows of the area as fit: 24 rows of a 320-pixel area. `strips` cuts the
area:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/qspi.rs:strips}}
```

The first strip goes with RAMWR, the rest with RAMWRC, so all of them land in the
window one after another. `fill` is the part that differs, and there are two.

`flush` draws without a framebuffer. Each strip of the buffer becomes a small
`Framebuffer`, and the scene is drawn into it, translated so that the strip's top row is
row 0:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/co5300.rs:flush}}
```

This needs no memory beyond the strip, the same economy as Chapter 11's tiles, each
drawn into a buffer of its own size. Its cost is in the comment: the whole scene is
drawn once per strip, and `embedded-graphics` clips most of it away. For a background
fill that is nothing. For a gauge with arcs, a needle and text in fourteen strips it is
fourteen gauges, and the first version of this chapter's program managed 4.8 frames a
second that way.

`show` sends a framebuffer that is already drawn. It copies each strip's rows into the
DMA buffer:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/co5300.rs:show}}
```

`Framebuffer::rows` gives the rows of an area as slices, so the copy is one
`copy_from_slice` per row when the framebuffer is already in the panel's byte order, and
a swap per pixel when it is not:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/framebuffer.rs:rows}}
```

`rows` takes the area by value. In Rust 2024, an `impl Trait` return type captures every
lifetime in the signature, so with `&Rectangle` the iterator would borrow the rectangle
too, and the caller's temporary rectangle would not live long enough.

### Putting it together: `ch14_amoled`

The program's gauge is the logic crate's:

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/scene.rs:gauge}}
```

It clears its own square, so each frame overwrites the last completely: a gray track
over 270°, the value's arc in green, amber from 70 % or red from 90 %, ticks, a needle,
a hub and the figures. `at` places points on the circle with `libm`'s `sinf` and
`cosf`, since `core` has no trigonometry.

The program clears the panel with `flush` and a filled rectangle, allocates a
framebuffer for the gauge's square in PSRAM, in the panel's byte order, and sweeps the
gauge from 0 to 100 % twice, once free and once in step with TE. Each frame is drawn
once into the framebuffer and sent with `show`:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_amoled.rs:sweeps}}
```

`psram_config` is Chapter 8's: the S3's PSRAM size is read from the chip, and the
Mosaico's 16 MiB are named, because esp32sim's S31 reports less.

```rust
{{#include ../../code/firmware/ch14-large-panels/src/board.rs:psram}}
```

On the S3:

```text
{{#include ../../code/firmware/ch14-large-panels/golden/ch14_amoled-s3.txt}}
```

On the S31:

```text
{{#include ../../code/firmware/ch14-large-panels/golden/ch14_amoled-s31.txt}}
```

Free, a frame takes 16.8 to 17.6 ms on the S3, 58 frames a second, and 21.2 to 21.8 ms
on the S31, 46.5 frames a second: the S31's gauge is 432 pixels across, the S3's 320.
With TE, both run at 30.0 Hz, their frames 33,333 or 33,334 µs apart: two TE periods.
That is the cost predicted above: each frame takes a little more than the panel's
16.7 ms period, so it misses the next TE pulse and waits for the one after. Faster
drawing would not raise the TE rate gradually; it would jump to 60 Hz the moment a
frame fits in a period.

![The 368 × 448 AMOLED of Waveshare's 1.8-inch board, from ch14_amoled on the ESP32-S3: a round gauge on black, its track filled in amber to 72 %, white ticks every tenth, a white needle pointing up and to the right, and 72 % in figures below the hub.](../images/screens/ch14-amoled-s3.png)

![The ESP-Mosaico's 480 × 480 round AMOLED, from ch14_amoled on the ESP32-S31: the same gauge, larger, filled in amber to 72 %.](../images/screens/ch14-amoled-s31.png)

## Frame rate in emulated time

What do those rates measure? `Instant::now()` is emulated time: the instructions the
CPU ran, at its clock, plus the time the program slept. The frame rates above count the
firmware's work faithfully, the drawing, the copies and the waiting, but esp32sim's SPI
model moves bytes without taking wire time, so the transfers cost nothing. The program
prints what they would cost on a board:

```rust
{{#include ../../code/firmware/ch14-large-panels/src/bin/ch14_amoled.rs:real_bus}}
```

```rust
{{#include ../../code/firmware/ch14-large-panels-logic/src/qspi.rs:wire_time}}
```

204,800 bytes on four lines at 80 MHz take 5.1 ms, 373,248 take 9.3 ms. On a board,
add that to each free frame: about 22 ms on the S3, 31 ms on the S31, and with TE both
would still be 30 Hz. The board modules set the bus to 40 MHz, which the emulator
ignores; the estimate assumes 80 MHz. At 40 MHz the wire times double, and the S31's
frame, about 40 ms, would miss two TE pulses and run at 20 Hz. The emulator also does
not model the caches' timing, as Chapter 8 showed, so drawing into PSRAM costs the same
here as drawing into internal RAM, which a board will not confirm.

So use emulated frame rates to compare designs, not to promise a number. Drawing once
into a framebuffer instead of once per strip took the S3 from 4.8 to 58 frames a
second, and that ratio is the firmware's own. Whether a board reaches 58, or 45, is a
question for the board.

## Testing the panels

The emulated tests read the panels' pixels, as Chapter 11's did, and check them against
the logic crate's own constants. The test pattern on the RGB panel:

```rust
{{#include ../../code/host/firmware-tests/tests/ch14_panels.rs:pattern}}
```

The double-buffered screen, before and after the alarm:

```rust
{{#include ../../code/host/firmware-tests/tests/ch14_panels.rs:alarm}}
```

This test cannot check the program's golden file. Stopping the emulator at
`run_until_console` and resuming it moves the interrupts by a few microseconds, so the
frame gaps print differently from an uninterrupted run. It checks the lines that must
not change instead: no block missed, and the alarm on at the end.

The gauge, on both chips, from the same `Gauge` the firmware draws:

```rust
{{#include ../../code/host/firmware-tests/tests/ch14_panels.rs:gauge}}
```

`Gauge::at` and `track_radius` give the points on the arc. At 72 %, a tenth of the way
round and seven tenths of the way round are amber, nine tenths is still the gray
track, and the hub is white. A wrong column offset, a swapped byte or a missing strip
fails one of them on one board.

## The Lab Monitor

The Lab Monitor's display layer now has its two large panels. On the S3 it is the RGB
panel with bounce buffers, which Chapters 16 and 17 connect to LVGL: `Scanout::present`
takes the finished frames of double buffering, and `Scanout::write_front` copies the
strips LVGL renders into the frame on the panel. On the S31 it is the CO5300 driver,
whose `write`, one more user of `write_area`, sends the strips of Chapter 16's flush
callback on the Mosaico. The board modules are the first draft of Chapter 25's
`bsp-lcd4b` and `bsp-mosaico` crates: pins and power in one place, drivers that take
them as values.

## On a board

- **The S3's memory bus.** Direct scanout from PSRAM competes with every cache miss for
  the bus flash and PSRAM share. Use bounce buffers whenever the CPU is busy while the
  panel scans, which is always with LVGL. Raising the PSRAM's clock helps; it is a
  setting of the board's module, so check what yours supports.
- **Atomics in PSRAM.** The author's S3 project found that atomic operations on PSRAM
  addresses do not work on the S3. Keep `Mutex`es, `Signal`s and atomics in internal
  RAM, and PSRAM for pixels and other plain data. This chapter's statics are all
  internal.
- **Missed refills.** Count them, as `ScanoutStats` does, and show the count somewhere
  during development.
- **The panel's clock.** An RGB panel expects PCLK without pause. Stopping LCD_CAM
  between frames, as a one-shot loop does, makes some panels blank or roll.
- **Porches.** Timings from another panel may give a picture that is shifted, wraps at
  an edge or flickers. Start from the values the board's own firmware uses.
- **AMOLED power.** Power the panel before releasing reset, and set its brightness
  (0x51), which starts at 0; on the way down, send display off (0x28) and sleep in
  (0x10) before cutting the supply. The Mosaico's report in esp32sim shows the state
  the firmware left the panel in.
- **Tearing.** The emulator cannot show a tear. A phone's slow-motion video of a moving
  needle can: run the sweep with `Pace::Free` and `Pace::Te` and compare.
- **TE on Waveshare's board.** esp32sim's TE on GPIO 13 is a fixed 60 Hz square wave
  that ignores TEON's parameter. Measure the board's with a logic analyzer before
  relying on its timing.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), which has none
> of this chapter's panels, `ch14_rgb_direct` and `ch14_rgb_panel` stopped at their
> first step with a panic, "the panel wakes: I2c(AcknowledgeCheckFailed(Address))": the
> I/O expander that carries the panel's commands on Waveshare's board did not answer.
> `ch14_amoled` printed its first line and nothing more until the time limit. Scanout,
> bounce buffers and tearing wait for the boards themselves.

## Common pitfalls

- **Byte order.** Little-endian for LCD_CAM, big-endian for SPI panels. Colors that
  are all wrong but stable mean swapped bytes.
- **Red and blue swapped.** The data pins of a different board, or BGR order set in the
  panel's memory access control (0x36).
- **A framebuffer the DMA cannot read.** Use `DmaCompatibleExternalMemory` for PSRAM
  the DMA reads, and check with `DmaAlignedMut::new`.
- **Cache lines not written back.** A frame drawn by the CPU must be written back before
  the DMA reads it from PSRAM; stripes of old content are the sign.
- **esp-hal's "front porch".** `FrameTiming`'s front porch is sync plus back porch in
  datasheet terms.
- **Binding the interrupt too early.** Creating the DPI driver disables the DMA
  channel's interrupt; bind the handler afterward.
- **One-shot DPI in the emulator.** `send(false, …)` never completes in esp32sim 0.5.0;
  use a descriptor ring and continuous mode.
- **A refill that is too slow.** Long critical sections elsewhere, or a lower interrupt
  priority than the work around it, and blocks are missed.
- **The column offset.** A CO5300 picture shifted left by 16 pixels on Waveshare's
  board.
- **Drawing the whole scene per strip.** Fine for a fill, ruinous for a complex scene:
  draw once into a framebuffer and copy, or flush only what changed.
- **Expecting TE to cost a little.** A frame that misses the period by a millisecond
  halves the rate.

## Summary

- A framebuffer is a size, a stride and a byte order over borrowed bytes; a
  `DrawTarget` over it with a run-filling `fill_solid` serves every panel in this
  chapter.
- Single buffering tears when the scan overtakes the drawing; double buffering swaps
  finished frames between scans; partial updates write only what changed.
- An RGB panel needs every pixel of every frame; on `waveshare-lcd4b` that is 450 KiB
  in PSRAM, streamed at up to 32 MB/s by LCD_CAM through a ring of DMA descriptors.
- Direct scanout from PSRAM needs a cache write-back first and competes with the CPU
  for the memory bus on a board. Bounce buffers in internal RAM, refilled by the DMA's
  EOF interrupt within their deadline, remove that competition, and the same interrupt
  swaps framebuffers at a frame's start.
- The ST7701S's init goes through a TCA9554 as a bit-banged 9-bit SPI, two I²C writes a
  bit; the timing, the pins and the table were read from a working firmware in the
  emulator.
- The CO5300 takes windows over quad SPI; TE marks the moment a write cannot tear, and
  waiting for it rounds the frame rate down to the panel's rate divided by a whole
  number.
- One `Co5300` driver runs on both chips; geometry, pins, power and the DMA channel live
  in per-board modules.
- Emulated frame rates count the firmware's work but no wire time and no cache timing:
  compare designs with them, and measure speed on a board.

## Exercises

1. **Partial updates.** Between two gauge values, only the arc's new part, the needle
   and the figures change. Send only the bounding boxes of what changed, through `show`
   with a sub-area, and compare the bytes per frame and the frame rate.
   *Hint:* `rows` already takes any area of the framebuffer; give `show` an area
   parameter, or a second `Framebuffer` view over the changed rows.

2. **Sixty with TE.** Overlap drawing with sending: draw frame `n + 1` into a second
   PSRAM framebuffer while the DMA sends frame `n`. Does the TE rate reach 60 Hz?
   *Hint:* `send_strip` waits for each transfer; split it so that the copy into the
   strip buffer for the next strip happens while the current one is on the bus, with
   two strip buffers.

3. **More blocks.** Change `BOUNCE` to four blocks of eight lines, then two blocks of
   twenty-four. Which layouts does `Bounce::segments` accept for 480 lines, what is each
   deadline, and how much internal RAM does each take?
   *Hint:* write the table as a host test first, with `deadline_ns` and `block_bytes`.

4. **Watch a refill miss.** Make the refill too slow on purpose, by adding a busy loop
   to `Shared::block_sent` that runs longer than the deadline. What do the counts say,
   and what does `--tft-png` show?
   *Hint:* `RefillPlan::done` reports `missed`; a missed block shows lines from the
   previous pass of the ring.

5. **EXIO3.** Add the expander's EXIO3 to `panel_on` as an output held low, as
   the board's firmware does, and check with `--debug i2c` that the configuration write
   changes from `0xf8` to `0xf0`.
   *Hint:* `ThreeWire::pins` gives the pins to make outputs; add EXIO3's mask to what
   `Tca9554::new` receives.
