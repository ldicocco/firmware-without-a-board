# SPI, DMA and a First Display

Chapter 9's sensors send a few bytes at a time, and I²C at 400 kHz carries them with
time to spare. A display is a different kind of device. An ILI9341 has 240 × 320
pixels at two bytes each, so one full screen is 153,600 bytes. At 400 kHz, with nine
clock cycles per I²C byte, that is three and a half seconds per frame. At an SPI clock
of 40 MHz the same frame takes about 31 ms. Screens are why SPI exists on almost every
microcontroller, and why its drivers have a second mode that the CPU barely touches.

That second mode is DMA. Even at 40 MHz, a CPU that feeds SPI's 64-byte buffer by hand
spends the whole frame doing it. A DMA controller walks a list of buffer descriptors
and feeds the peripheral on its own, and the CPU learns that the transfer is done
from an interrupt. In Embassy terms, that interrupt wakes a task, so sending a frame
becomes an `.await` that leaves the executor free for the sensor and network tasks.

This chapter takes you from the protocol to the Lab Monitor's first screen. You set up
esp-hal's SPI master, give it DMA buffers, wrap it as an `embedded-hal` device, and
hand it to `mipidsi`, which knows the ILI9341's commands. `embedded-graphics` then
draws shapes and text. You measure what drawing costs on the bus, straight onto the
panel and through a buffer in RAM, and the difference is large. On the ESP32-S31 the
Mosaico's round AMOLED takes the same screen over four data lines, through a small
driver of the book's own that moves its DMA buffer in and out of each transfer. The
emulator saves what each panel shows as a PNG, and the tests of Chapter 10 read its
pixels.

**In this chapter you will learn:**

- how SPI works: clock, data lines, chip select, the four modes, the panel's D/C pin,
  and the command, address and data phases of quad SPI
- how to set up esp-hal's SPI master with DMA, and what blocking, async and DMA
  transfers cost
- what DMA descriptors and buffers are, which memory DMA can read, and how ownership
  keeps you away from a buffer while a transfer reads it
- how `SpiBus` and `SpiDevice` divide the work, and how a device wrapper adds a chip
  select
- how to drive an ILI9341 with `mipidsi` and draw with `embedded-graphics`
- why drawing into a buffer and sending it once beats drawing straight onto the panel
- how to capture a screen as a PNG and check its pixels in a test

## SPI: a clock, data lines and a select

SPI has no addresses and no acknowledgments. The controller drives a clock (SCLK),
shifts bits out on MOSI and in on MISO on the same edges, and pulls one chip-select
line (CS) low to say which device is listening. Every clock moves one bit each way, so
a transfer is full duplex, even when one side has nothing to say. A transaction is
everything between CS going low and CS going high again. A device with no MISO, such
as a panel that is only written to, simply leaves that wire out.

Two settings must match the device: the clock's idle level, CPOL, and the edge on
which data is sampled, CPHA. Together they give the four SPI modes:

| Mode | Clock idles | Data sampled on | esp-hal |
| --- | --- | --- | --- |
| 0 | low | rising edge | `Mode::_0` |
| 1 | low | falling edge | `Mode::_1` |
| 2 | high | falling edge | `Mode::_2` |
| 3 | high | rising edge | `Mode::_3` |

Most panels, the ILI9341 among them, use mode 0. A wrong mode shifts every byte by a
bit or garbles it outright; the panel stays white or shows noise.

Panels add a wire that SPI does not have: D/C, data or command. The ILI9341 reads a
byte with D/C low as a command (set the column range, start a memory write) and a byte
with D/C high as a parameter or a pixel. D/C is a plain GPIO that the driver sets
before each part of a transaction, which is why `mipidsi` takes it as a pin of its own.

The controller does not have to send data alone. esp-hal's SPI master can send a
transaction in up to four phases: a command of up to 16 bits, an address of up to 32,
some dummy clocks, and then data. Each phase can use one data line, two
(`DataMode::Dual`) or four (`DataMode::Quad`), with the data lines renamed SIO0 to SIO3
since they now carry data both ways. That is half duplex: data flows one way at a time,
four bits per clock. The flash chip your firmware runs from talks to the ESP32 this way,
and so does the Mosaico's display, as you will see at the end of this chapter.

How fast can the clock go? The panel's datasheet says. The ILI9341's specifies a write
cycle of 100 ns, 10 MHz, while most modules work well above that, and 40 MHz is a
common choice that this chapter uses. The emulator accepts any speed: it models
transactions, not the wire. On a board, the speed is where long jumper wires and
signal integrity start to matter, which this chapter's last section takes up.

## esp-hal's SPI master

The S3 has two general-purpose SPI controllers, SPI2 and SPI3 (SPI0 and SPI1 read the
flash). Here is how this chapter's ILI9341 panel driver sets SPI2 up, in
`code/firmware/ch11-spi-dma-display/src/ili9341.rs`:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/ili9341.rs:spi}}
```

The pattern is Chapter 3's. `Spi::new` takes the peripheral singleton by value, so no
other code can configure SPI2 behind the driver's back, and a `Config` with the clock
and mode. It returns a `Result`, because not every frequency can be divided from the
controller's source clock. `with_sck` and `with_mosi` take their pins by value too, and
route the controller's signals to them through the GPIO matrix. No `with_miso`: the
panel never answers. No `with_cs` either, for a reason the section on devices gives.

`with_dma` takes a DMA channel and turns the driver into an `SpiDma`, and
`with_buffers` gives it two buffers to copy through, which the next section explains.
Before DMA, though, it helps to see what the driver does without it.

A plain `Spi<Blocking>` has a 64-byte buffer in the controller, sixteen 32-bit
registers. To send more, the CPU fills the buffer, starts the controller, spins until
it is done, and fills it again: 2,400 rounds for one ILI9341 frame. `into_async` gives
an `Spi<Async>` whose methods are futures, and the controller's interrupt wakes the
task when a chunk is done, so other tasks run in between. But the CPU still copies
every byte, and wakes up 2,400 times per frame. With DMA, the controller reads memory
by itself, and the CPU wakes once, at the end:

| Driver | Who moves the bytes | The CPU during a frame |
| --- | --- | --- |
| `Spi<Blocking>` | the CPU, 64 bytes at a time | busy for the whole frame |
| `Spi<Async>` | the CPU, 64 bytes at a time | free between chunks, woken per chunk |
| `SpiDma<Blocking>` | the DMA controller | waits once, spinning |
| `SpiDma<Async>` | the DMA controller | free, woken once at the end |

All four implement `embedded-hal`'s `SpiBus`, the blocking one, and the async ones
also implement `embedded_hal_async::spi::SpiBus`, so a driver written against the
traits does not care which you hand it.

## DMA: descriptors, buffers and ownership

A DMA controller copies between memory and a peripheral without the CPU. The ESP32's
GDMA does not take one big buffer, though. It takes a chain of descriptors. A
descriptor is twelve bytes in RAM: a word of flags with the buffer's size, the length
of valid data and an owner bit that says whether the hardware may use it; a pointer to
a piece of buffer; and a pointer to the next descriptor. One descriptor covers at most
4,092 bytes in esp-hal (`esp_hal::dma::CHUNK_SIZE`), so a 30,800-byte buffer needs a
chain of eight. The controller follows the chain to its end, sets the owner bits back,
and raises an interrupt.

esp-hal wraps a buffer and its chain in `DmaTxBuf` (for sending) and `DmaRxBuf` (for
receiving). The macros `dma_tx_buffer!(N)` and `dma_rx_buffer!(N)` declare both as
statics, sized for N bytes, and return the wrapper:

```rust,ignore
// Illustrative: 30,800 bytes and the eight descriptors that cover them, in a static.
let mut pixels: DmaTxBuf = esp_hal::dma_tx_buffer!(30_800)?;
pixels.as_mut_slice()[0] = 0xf8; // write into the buffer like any slice
pixels.set_length(2);            // send only the first two bytes next time
```

### The memory DMA can read

The DMA controller sees the chip's internal RAM. It does not see flash, where your
constants live, and the PSRAM of Chapter 8 only with care that Chapter 14 takes. This
matters even when you never name a DMA buffer, because `SpiDma` also accepts plain
slices. When you call `write(&bytes)`, the driver checks where `bytes` is. In internal
RAM, it points descriptors straight at your slice and sends it in place. Anywhere else,
it copies the slice into the buffers that `with_buffers` gave it, in pieces, and sends
those. A constant like `&[0x55]` is in flash. A driver that sends commands from
constants, as `mipidsi` does, needs copy buffers. Without them, the first command
fails:

```text
DmaError(BufferTooSmall)
```

That was the first result of Trial T3 on the S3, before `with_buffers` went in. The
two copy buffers of 4,092 bytes are the most esp-hal puts behind one descriptor.
`with_buffers`'s documentation adds that one SPI DMA transfer moves at most 32,736
bytes, eight descriptors' worth, and that larger buffers waste memory.

> [!NOTE]
> **Changed in esp-hal 1.x:** older tutorials configure the channel with
> `configure(false, DmaPriority::Priority0)` before `with_dma`, and get a separate
> `SpiDmaBus` type from `with_buffers`. In esp-hal 1.3.0, `with_dma` takes the channel
> as it is, `with_buffers(rx, tx)` returns the same `SpiDma`, and that one type has the
> slice methods, the async ones and the buffer-moving ones.

### A buffer that moves into the transfer

The slice methods wait for their transfer before they return, so your slice is never
read after you get it back. For the biggest transfers you want something else: start
the transfer, let the task sleep or do other work, and touch the buffer again only when
the hardware is done with it. esp-hal expresses that with ownership. Here is
`half_duplex_write_buffer`'s signature, abridged:

```rust,ignore
// esp-hal 1.3.0, src/spi/master/dma.rs, abridged.
pub fn half_duplex_write_buffer<TX: DmaTxBuffer>(
    self,                    // the driver, by value
    data_mode: DataMode,
    cmd: Command,
    address: Address,
    dummy: u8,
    bytes_to_write: usize,
    buffer: TX,              // the buffer, by value
) -> Result<SpiDmaTransfer<'d, Dm, TX>, (Error, Self, TX)>;
```

The method takes the driver and the buffer by value and returns an `SpiDmaTransfer`
that owns both. While the transfer runs, you have neither: the compiler will not let
you write to memory the DMA is reading, or start a second transfer on a busy bus.
`transfer.wait()` blocks until the end and gives both back as a pair;
`transfer.wait_for_done().await` sleeps until the interrupt first. If the transfer
cannot start, the error carries both back too, so nothing is lost on that path either.

Here is how the S31's panel driver uses it. The driver and the buffer live in
`Option`s in the panel's struct, because a method that holds only `&mut self` must take
them out before it can move them:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/co5300.rs:panel}}
```

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/co5300.rs:send}}
```

The `match` takes both out of their `Option`s; if one is missing, it puts the other back
and reports `Error::Lost`. Then the transfer starts, the task sleeps in `wait_for_done`
while the DMA sends up to 32,736 bytes, and both go back into their places.

Why might they ever be missing? Because a future can be dropped while it waits. If a
`select` or a timeout drops `send_pixels` during `wait_for_done`, the
`SpiDmaTransfer` is dropped with it. Its `Drop` stops the hardware first, so the DMA
never touches freed memory, and then the driver and the buffer go with it. The
panel cannot send anything again, and every later call says so with `Error::Lost`
instead of panicking. Rust's ownership does not make cancellation free, but it does
make it safe: the worst case is a lost peripheral, never a DMA transfer reading a
buffer that something else now owns.

> [!NOTE]
> **Emulator:** esp32sim models GP-SPI2's command, address, dummy and data phases on
> both chips and completes GDMA TX descriptor chains (SPI2 on GDMA trigger 0 on the S3,
> the AXI-GDMA on the S31). Bytes read on MISO reach memory by DMA too, on the S31 and,
> since esp32sim's commit `1dd0575d`, on the S3. No panel answers on MISO, so this
> chapter's transfers are all writes; Chapter 24 reads a part of its own by DMA.
> Transfers complete without the time their bits would take on a wire: Trial T3 cleared
> the ILI9341 in 256 µs of emulated time, where 40 MHz needs about 31 ms. The CPU's own
> work is emulated, so the overhead of each transaction shows, but a transfer's duration
> does not. This chapter measures in transactions and bytes, which the emulator gets
> exactly right.

## Devices on a bus

`embedded-hal` 1.0 separates the bus from the device. `SpiBus` is the clock and the
data lines: `read`, `write`, `transfer`, `flush`, with no idea of chip select.
`SpiDevice` is one device on a bus: a `transaction` method that takes a list of
operations, asserts the device's CS, runs them, and releases CS, so that no other
device's traffic can come in between. Drivers take an `SpiDevice`. That is what lets
`mipidsi` run on any HAL, and lets several drivers share one bus without knowing about
each other.

With one device on the bus, the device wrapper only has to own the bus and the CS pin.
`embedded-hal-bus` 0.3 has `ExclusiveDevice` for that:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/ili9341.rs:device}}
```

`ExclusiveDevice::new(bus, cs, delay)` takes the `SpiDma` from before, CS as an
`Output` that starts high (no device selected), and a delay, which it needs for the
`DelayNs` operation a transaction may contain. That is why `Spi::new` got no
`with_cs`: the wrapper drives CS as a GPIO. The controller could drive CS itself, and
it does on the S31, where every transaction is a single half-duplex write; here,
`mipidsi` makes a transaction of each part of a command, and the wrapper frames each.
D/C starts low and goes to `mipidsi` separately.

The next two lines are for this chapter's measurements. `CountingDevice` is an
`SpiDevice` that wraps another, counts what passes through, and passes it on. It lives
in the chapter's logic crate, `ch11-spi-dma-display-logic`, which builds for the host
and both chips:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display-logic/src/traffic.rs:traffic}}
```

The counter, a `BusCounter` around a `Cell<Traffic>`, stays with the program, while the
device itself goes into `mipidsi`, which owns it from then on. A `Cell` allows changes
through a shared reference, and is fine here because one task owns the panel. `Traffic`
implements `Add`, so each transaction adds to the count; `Sub`, so `after - before` is
the traffic between two moments; and `Display`, so it prints. Its host test feeds it
from `embedded-hal-mock`'s SPI mock, as Chapter 10 did for I²C. A wrapper like this is
possible only because drivers ask for the trait and not for esp-hal's type: logging,
counting or fault injection slot in between without the driver knowing.

With two devices on one bus, say a panel and an SD card, each needs a CS of its own,
and the bus must be shared. `embedded-hal-bus` has blocking wrappers over a
`RefCell` or a critical section; `embassy-embedded-hal` has an async `SpiDevice` over a
bus in an Embassy `Mutex`, the SPI version of the shared I²C bus in Chapter 6.

## mipidsi and the ILI9341

Most small color panels speak MIPI DCS, the Display Command Set: the same command
numbers on the ILI9341, the ST7789, the ILI9486 and, as you will see, the CO5300. A
handful of commands do almost everything:

| Command | Code | What it does |
| --- | --- | --- |
| SLPOUT | 0x11 | wakes the panel from sleep, after which it needs a pause |
| DISPON | 0x29 | turns the picture on |
| CASET, RASET | 0x2A, 0x2B | set the window: first and last column, first and last row |
| RAMWR | 0x2C | starts writing pixels into the window, left to right, top to bottom |
| MADCTL | 0x36 | memory access order: rotation, mirroring, RGB or BGR |
| COLMOD | 0x3A | pixel format, such as 0x55 for 16 bits per pixel |
| WRDISBV | 0x51 | brightness, 0 to 255, on a panel that sets its own, such as an AMOLED |

Drawing anything comes down to "set a window, write its pixels": CASET with four bytes,
RASET with four bytes, RAMWR followed by width × height pixels. The panel keeps the
pixels in its own memory, its GRAM, and shows them until they are overwritten. You
never have to send a whole frame again unless the whole frame changes.

`mipidsi` 0.10 knows each model's start-up sequence, its size, and how MADCTL works on
it, and it implements `embedded-graphics`' `DrawTarget`. Building the driver takes the
device, the D/C pin and a buffer:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/ili9341.rs:mipidsi}}
```

`SpiInterface` is `mipidsi`'s side of the bus: it toggles D/C and writes commands and
pixels through the `SpiDevice`. It converts pixels into bytes in the buffer it is
given and sends the buffer whenever it fills, so its size sets how many pixels go in
one transaction. `Builder::new` names the model, `ILI9341Rgb565` for 16-bit color,
and `init` sends the start-up sequence with the delays the panel needs, which is why it
takes a `DelayNs`.

`color_order(ColorOrder::Bgr)` is there because most ILI9341 modules wire their
glass with red and blue exchanged. MADCTL has a bit for that, and without it, red
comes out blue. Orientation is the other MADCTL setting. The panel scans in portrait,
240 wide and 320 high, and `.orientation(Orientation::new().rotate(Rotation::Deg90))`
would make it a 320 × 240 landscape panel. This chapter's screen is portrait.

The types end up long, so the module names them once:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/ili9341.rs:types}}
```

`NoResetPin` says the panel's reset line is not on a GPIO (the `custom` board's panel
has none), so `init` resets the panel with DCS's software reset command, 0x01,
instead.

One thing `mipidsi` 0.10 does not have is an async interface. Its methods block, and
so does the SPI driver underneath, spinning until each DMA transfer ends. In an Embassy
program that means the display task holds the executor while a tile goes out: about
6 ms per tile at 40 MHz on a board. The sampler of this chapter's program ticks every
100 ms and tolerates that. Embassy's `Ticker` catches up on missed ticks, so a late
sample is late but none is lost. The S31's driver below is async already, and Chapter
14's large panels drive the S3 the same way.

> [!NOTE]
> **Emulator:** the `custom` board's `ili9341` decodes every transaction that reaches
> its SCLK, MOSI and CS pins, whether software toggles them or a GP-SPI host drives
> them through the GPIO matrix, with D/C as a GPIO. At the end of a run esp32sim
> prints what the panel received, `tft: 85 RAMWR, 1363800 pixels, madctl=0x8` for this
> chapter's first screen. `madctl=0x8` is the BGR bit alone: portrait, no mirroring.
> A wrong orientation shows there at once.

## Drawing with embedded-graphics

`embedded-graphics` 0.8 is the drawing library almost every Rust display driver
supports. Its center is one trait, `DrawTarget`: a type with a size and a color type
that can draw pixels. The trait has one required method, `draw_iter`, which takes an
iterator of `Pixel(point, color)`, and three provided ones that a driver can override
to go faster: `fill_contiguous` for a rectangle of given colors, `fill_solid` for a
rectangle of one color, and `clear`.

On top of that trait sit things you can draw. Primitives (`Rectangle`, `Circle`,
`Line`, `RoundedRectangle`, `Triangle`) become drawable with a `PrimitiveStyle`: a
fill color, a stroke color and width. Text uses `MonoTextStyle`, a monospaced font and
a color, and `Text` places it at a point with a baseline and an alignment. Images come
from `ImageRaw`, raw pixel data in flash, usually converted from a PNG on the host;
this chapter's exercises add one.

Colors on these panels are `Rgb565`: five bits of red, six of green, five of blue, in
16 bits. Green gets the extra bit because the eye is most sensitive to it. Pure red is
0xF800, and the panel takes the high byte first. `Rgb565::new(5, 10, 5)` gives each
channel in its own range, and constants such as `Rgb565::CSS_STEEL_BLUE` come from
the `WebColors` trait.

Everything that draws a whole thing, primitives and text included, implements the
`Drawable` trait: a `draw` method generic over any `DrawTarget` with the right color.
The Lab Monitor's screen pieces implement it too. Here is the title bar, from
`ch11-spi-dma-display-logic`:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display-logic/src/screen.rs:title}}
```

`draw` fills a 220 × 40 rectangle in the title color and writes "Lab Monitor" 10
pixels from the left, centered vertically by `Baseline::Middle`. It draws at (0, 0) of
whatever target it is given; where the title appears on the panel is someone else's
decision. The `?` after each `draw` passes the target's error on, whatever type that
is.

A tile shows a label, a value in a large font, and, on the temperature tile, the time
of the reading:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display-logic/src/screen.rs:tile}}
```

The value is formatted into a `heapless::String`, Chapter 8's fixed-capacity string,
since there is no heap to format into. `write!` works on it because it implements
`core::fmt::Write`. The fonts come from `mono_font::iso_8859_1`, not from the `ascii`
module that most examples use: the temperature's `Display` implementation from
Chapter 6 prints "°C", and `°` is not ASCII. With the `ascii` fonts it would draw as a
question mark. The tile first fills its whole area with the background, then a
rounded rectangle over it, so the corners show the background whatever was there
before.

### Where the pieces go

`Layout` puts a column 220 pixels wide in the middle of the panel: the title, then
three tiles of 70 pixels with gaps of 10:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display-logic/src/screen.rs:layout}}
```

On the ILI9341, 240 × 320, the column starts at (10, 20). On the Mosaico's 480 × 480
panel it starts at (130, 100), and its corners stay inside the circle that the round
glass shows, which a host test checks with Pythagoras. A panel too small for the
column gets no layout at all, `None`, rather than a screen drawn off its edge.
`Point + Size` gives a point, which `embedded-graphics` defines, so the arithmetic stays
in unsigned sizes until the last step.

### What changed

Each value the screen shows belongs to one tile, and the display should redraw only
the tiles whose value changed:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display-logic/src/screen.rs:values}}
```

`changed_tiles` returns an iterator, not a collection, so it allocates nothing.
`Option::is_none_or` makes the first draw, with no previous values, redraw every tile.
The host tests check the cases a screen gets wrong in practice: the first draw, a
repeat of the same values, a new reading that changes only the temperature, and an
alarm that changes only its tile.

## Straight to the panel, or through a canvas

There are two ways to put a tile on the panel. The first is to draw it on `mipidsi`'s
driver directly, which implements `DrawTarget`. `translated` from
`DrawTargetExt` shifts everything by an offset, so the tile drawn at (0, 0) lands at
its place:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/bin/ch11_draw_cost.rs:direct}}
```

The second is to draw the tile into a buffer in RAM, and send the buffer to the panel
as one window. The logic crate has a `DrawTarget` for that, `Canvas`, which keeps
pixels as the panel wants them, big-endian RGB565:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display-logic/src/canvas.rs:canvas}}
```

The canvas borrows its memory from the caller, so the caller decides where it lives:
in a static, or inside a DMA buffer. `as_chunks_mut::<2>()` views the bytes as
two-byte pixels, so storing a color is one assignment, and `bytes()` views them back as
a flat slice for the wire. Points outside the canvas are skipped, which is what
`DrawTarget` requires: drawing off the edge clips, it does not fail. Its error type is
`Infallible`, since writing to RAM cannot fail. The `fill_solid` override fills a
rectangle a row at a time, each row one `fill` of a slice, without going through `Pixel`
values one by one.

The S3's panel draws through the canvas like this:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/ili9341.rs:draw}}
```

`let Ok(_) = item.draw(&mut canvas);` is a pattern that cannot fail: the error type is
`Infallible`, which has no values, so Rust knows `Err` cannot happen and asks for no
`unwrap`. Then `fill_contiguous` sends the canvas's colors to the area: one window, and
the pixels in order.

### What each one costs

`ch11_draw_cost` draws the same Temperature tile both ways, the direct copy in the
first tile's place and the canvas copy in the second's, and prints the traffic of
each:

```sh
tools/fw.py s3 run -p ch11-spi-dma-display --bin ch11_draw_cost -- --board custom \
    --device 12:11:10:9:ili9341 --exit-on "ch11_draw_cost: done" --max-seconds 10
```

```text
{{#include ../../code/firmware/ch11-spi-dma-display/golden/ch11_draw_cost-s3.txt}}
```

(Emulated, esp32sim 0.5.0, as every run in this chapter.) The last column is the bytes'
time on a 40 MHz wire, which the emulator leaves out. The clear, 153,611 bytes in 44
transactions, is the 31 ms the introduction promised.

The direct draw takes 2,289 transactions for one tile; the canvas takes 14. Every
primitive and every run of text pixels became a window of its own: CASET, RASET,
RAMWR, each a command and its parameters, then the pixels. `mipidsi` batches pixels
that lie next to each other in a row, which is why it is "only" about 330 windows, but
a 20-pixel-high glyph still breaks into many runs.

The bytes tell a second story. The direct draw sent 66,194 bytes for a tile of 15,400
pixels, more than twice the canvas's 30,811. The tile is drawn in layers: the
background over the whole area, the rounded rectangle over almost all of it, then the
text. Straight onto the panel, every layer crosses the bus, and the bottom ones are
covered a moment later. In a canvas, the layers overwrite each other in RAM, and only
the final pixels go out. Overdraw is free in memory and costs bus time on the panel.

On a board there is a third cost you can see: the direct draw paints in stages. For a
few milliseconds the tile is a gray rectangle, then text appears on it, and a value
that changes ten times a second flickers. The canvas replaces the tile in one pass.

And the transactions cost more than their bytes. Each one has the driver's setup, the CS
and D/C edges, and the wait for the end of the transfer. On a board, 2,289 of them take
longer than the 13 ms their data needs; how much longer depends on the driver, and is
worth measuring once with a logic analyzer.

Why 14 transactions for the canvas and not three? Because `mipidsi` copies pixels
into its `SpiInterface` buffer, 4,096 bytes, and sends the buffer each time it is full:
30,800 bytes are eight writes, plus the six of the window. A larger interface buffer
would reduce that to one, at 26 KiB more RAM. The S31's driver below has no such copy.

The canvas has its own cost: 30,800 bytes of RAM, and it must be as large as the
largest area drawn at once. A full-screen framebuffer for the ILI9341 would be 153,600
bytes, a large part of the internal RAM Chapter 8 counted, and the 480 × 480 AMOLED's
would be 460,800 bytes, more than fits in the internal RAM a program has on the S31.
This chapter draws one tile at a time, which is enough for a screen made of tiles.
Chapter 14 takes on full frames in PSRAM, where a panel needs them.

Are the two copies really the same picture? Chapter 10's harness answers that. Its
`frame()` returns what the panel shows, and the test compares the two tiles' pixels:

```rust
{{#include ../../code/host/firmware-tests/tests/ch11_screen.rs:same}}
```

`pixels` reads every point of a tile's area from the frame, row by row. The test uses
the logic crate's `Layout` to find the areas, the same code the firmware used to put
them there: the host workspace depends on `ch11-spi-dma-display-logic` by path, since
the crate builds for the host.

## Capturing the screen

`--tft-png FILE` makes esp32sim write the frame the panel shows when the run stops, as
the glass would show it: for the ILI9341 that is its 240 × 320 portrait scan, so a
program that rotates its output to landscape appears turned on its side, as the
panel would be on your desk before you turned it. `--gram-png FILE` writes the
panel's memory instead, before any of the glass's own geometry. Add either to a run:

```sh
tools/fw.py s3 run -p ch11-spi-dma-display --bin ch11_first_screen -- --board custom \
    --device 12:11:10:9:ili9341 --tft-png first-screen.png \
    --exit-on "ch11_first_screen: done" --max-seconds 10
```

Every display image in this book comes from a run like that. The program's harness
line names the image, `screen=ch11-first-screen`, and
`tools/run_examples.py --screens` saves it to `book/images/screens/` for each chip the
program runs on.

A PNG in a chapter shows the reader what you saw. A test that reads the pixels checks
it every time. Here is this chapter's emulated test of the first screen, on both chips:

```rust
{{#include ../../code/host/firmware-tests/tests/ch11_screen.rs:alarm}}
```

It boots `ch11_first_screen` with each chip's panel, waits for the title, and lets two
seconds of readings pass. Then it reads three facts off the glass: the title bar is
in the title color, the alarm tile is green, and, after the program prints that the
alarm is raised and one more sampling period passes, the alarm tile is red. The
colors come from the same `palette` module the firmware draws with. `tile_color` reads
one pixel near the bottom edge of a tile, where no text ever goes.

Testing a screen by a few chosen pixels is deliberate. A whole-frame comparison with a
golden image breaks at every change of font, layout or color, and a reviewer cannot
tell from a failed comparison what went wrong. A pixel that should be red and is green
says exactly what is broken.

## The S31: the Mosaico's CO5300 over quad SPI

The ESP-Mosaico's display is a CO5300 driving a 480 × 480 round AMOLED. It sits on the
S31's SPI2 in quad mode: clock on GPIO 42, CS on GPIO 50, the four data lines SIO0 to
SIO3 on GPIOs 36, 51, 35 and 9, reset on GPIO 44, and the panel's supply switched on
by GPIO 60 low. It speaks the same DCS commands as the ILI9341, but it has no D/C pin.
Each transaction says what it carries in its first bytes:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/co5300.rs:framing}}
```

A register write is the command byte 0x02, then a 24-bit address with the DCS command
in its middle byte, then the parameters, all on one line. A pixel write is 0x32, the
address with RAMWR (0x2C) or RAMWRC (0x3C, "continue where the last write ended"),
and then the pixels on four lines. esp-hal's half-duplex methods send exactly that
shape: `Command::_8Bit` for the first byte, `Address::_24Bit` for the address, and a
`DataMode` for the data phase.

The driver's peripherals come in a parameter struct, the board's wiring in one place:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/co5300.rs:spi}}
```

The chain is the S3's with four data pins, a CS the controller drives itself, and the
S31's DMA channel, `DMA_AXI_CH0` on its AXI-GDMA. `into_async` at the end makes the
driver an `SpiDma<Async>`. The copy buffers are small, since only commands go through
them. The pixels have a `DmaTxBuf` of their own, 30,800 bytes, which the panel moves
into each transfer, as `send_pixels` showed. Before this, `Panel::new` switches the
supply on, holds reset low for 10 ms and waits 120 ms after releasing it. After it, the
driver sends four commands: SLPOUT, COLMOD with 0x55, DISPON, and WRDISBV with 0xFF.
An AMOLED has no backlight, each pixel makes its own light, and the CO5300's datasheet
gives WRDISBV a power-on value of 0 (§7.5.38): without the last command the panel is
awake and on, and dark.

The S31's draw is where the canvas pays off fully:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/co5300.rs:draw}}
```

The canvas wraps the DMA buffer's own memory. The tile is drawn straight into the
bytes the DMA will read, `set_length` says how many to send, and after the window the
whole tile goes in one transfer: no copy, and the task sleeps until the DMA interrupt.
Three transactions per tile, CASET, RASET and the pixels. `window` converts the
rectangle's corners to `u16` with `try_from`, so an area off the panel is an
`Error::Area`, not a wrapped coordinate. Commands go through `half_duplex_write_async`,
the slice method, which is enough for four bytes.

Both panels have the same few methods, `new`, `size`, `clear`, `draw` and `traffic`,
and the crate's `lib.rs` exports whichever the chip feature selects under one name,
`Panel`. The programs never name the driver. There is no trait for the two:
an `async fn` in a public trait would warn that callers cannot require its future to
be `Send`, and with two implementations and one program, a cfg'd type alias is the
simpler tool. Chapter 14 replaces the alias with one CO5300 driver that runs on both
chips.

Both drivers return the same error type:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/lib.rs:error}}
```

It implements `Display` and `core::error::Error`, and `From<esp_hal::spi::Error>` so
that `?` converts SPI errors. On the S3, more `From` implementations map `mipidsi`'s
error types onto it; their `Infallible` branches, for the CS and D/C pins that cannot
fail, are matched with `match never {}`, which the compiler accepts because a value of
an empty type never exists.

> [!NOTE]
> **S31:** Trial T3 passed on the Mosaico: esp-hal 1.3.0's SPI2 in quad mode with the
> AXI-GDMA reaches esp32sim's CO5300 model. A full 480 × 480 frame in 30 transfers of
> 16 lines arrives as one RAMWR and 230,400 pixels. The book's driver does not wait for
> the panel's tearing-effect signal (TE, on GPIO 43), so on silicon a tile can be
> replaced while the panel scans it; Chapter 14 synchronizes the flush with TE.

## Putting it together: `ch11_first_screen`

`ch11_first_screen` is the Lab Monitor's first screen on both chips. It has two tasks.
A sampler runs Chapter 6's simulated heater through the filter and the threshold, ten
times a second, and publishes what the screen should show. The main task owns the
panel and draws.

The two talk through a `Watch`, Chapter 6's latest-value channel:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/bin/ch11_first_screen.rs:watch}}
```

A queue would be wrong here. If the display falls behind, a queue makes it draw every
stale value in turn; a watch keeps only the latest, and a slow display skips straight
to it. The screen shows the newest reading, never a backlog.

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/bin/ch11_first_screen.rs:sampler}}
```

The sampler is Chapter 6's pipeline folded into one task, since nothing else needs its
intermediate steps, plus the highest value so far. It prints only the alarm's
transitions. Its readings go to the screen.

The board-support part is the only `cfg` in the program, the parts each chip's panel
takes:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/bin/ch11_first_screen.rs:parts}}
```

After clearing the panel and drawing the title, the main task waits for new values
and redraws what changed, until its deadline:

```rust
{{#include ../../code/firmware/ch11-spi-dma-display/src/bin/ch11_first_screen.rs:display}}
```

`with_deadline` from `embassy-time` wraps the wait: it gives `Ok(values)` while there is
time and `Err(TimeoutError)` at the deadline, which ends the `while let`. `draw` takes a
reference to any `Drawable` with `Rgb565` colors, here a `TileView`. A failed draw is
printed and the loop goes on, since one missed tile is redrawn at the next change. The
program counts the redraws per tile, using `Tile::row` as an index, and prints them at
the end with the traffic:

```sh
tools/fw.py s3 run -p ch11-spi-dma-display --bin ch11_first_screen -- --board custom \
    --device 12:11:10:9:ili9341 --tft-png first-screen.png \
    --exit-on "ch11_first_screen: done" --max-seconds 10
```

```text
{{#include ../../code/firmware/ch11-spi-dma-display/golden/ch11_first_screen-s3.txt}}
```

![The Lab Monitor's first screen on the ESP32-S3's ILI9341, 240 × 320, after 4.5 seconds: a blue title bar reading Lab Monitor, a Temperature tile showing 29.97 °C at 4400 ms, a Highest tile showing 30.01 °C, and a red Alarm tile reading ALARM.](../images/screens/ch11-first-screen-s3.png)

The temperature tile was redrawn 44 times, once per reading. The highest value
changed 37 times, and stood still whenever a noisy reading came in below it. The alarm
tile was drawn twice: once at the start, once when the alarm rose at 3,400 ms. Those
83 tile updates took 1,162 transactions, 14 each.

On the S31:

```sh
tools/fw.py s31 run -p ch11-spi-dma-display --bin ch11_first_screen -- --board mosaico \
    --tft-png first-screen.png --exit-on "ch11_first_screen: done" --max-seconds 10
```

```text
{{#include ../../code/firmware/ch11-spi-dma-display/golden/ch11_first_screen-s31.txt}}
```

![The same screen on the ESP32-S31's 480 × 480 CO5300 AMOLED, in the middle of the panel: the title bar, a Temperature tile showing 29.97 °C at 4400 ms, a Highest tile showing 30.01 °C, and a red Alarm tile.](../images/screens/ch11-first-screen-s31.png)

The same tiles, centered on the larger panel, at 3 transactions each. A tile costs
almost the same bytes as on the S3, 30,820 against 30,811: the same pixels, plus four
header bytes per transaction. Both runs end at the reading of 4,400 ms: the sampler's
4,500 ms tick comes just after the program's deadline. The PNG shows the whole square;
the round glass shows the circle inside it, and the column fits within.

## The Lab Monitor

The first screen sets three rules that later chapters keep.

- **The display task owns the panel.** No other task draws. Others publish what the
  screen should show, and the display task decides when and how to draw it. That keeps
  a blocking driver's pauses in one task, and gives a single place to change when
  Chapter 16 replaces the tiles with LVGL widgets.
- **The screen is a function of its values.** `TileView` draws from a `Values` and
  nothing else, so the same values draw the same pixels on the host, on the S3 and on
  the S31, and a test can check them.
- **Draw what changed, in one window.** A tile is redrawn only when its value
  changed, and it goes to the panel in one window from a buffer in RAM.

The layout and the palette carry on to Chapter 14, which puts this screen on a
480 × 480 RGB panel, and the palette to Chapter 15's touch pages.

## On a board

An ILI9341 module, the common 2.4- or 2.8-inch kind with a red board and an SD slot,
connects to the S3 with five wires and power: SCK to GPIO 12, MOSI (often labeled SDI)
to GPIO 11, CS to GPIO 10, D/C (sometimes DC or RS) to GPIO 9, and RESET to 3.3 V,
since this chapter resets the panel in software. VCC goes to 3.3 V, and the LED pin,
the backlight, to 3.3 V as well or, better, through a transistor to a GPIO, so
Chapter 12 can dim it. Leave MISO unconnected.

If the panel stays white, the init sequence never arrived: check the wiring, then
lower the clock to 10 MHz, the datasheet's figure. If it shows the picture with red
and blue swapped, flip `ColorOrder`. If the picture is mirrored, your module mounts its
glass differently: try `Orientation::new().flip_horizontal()`. Above 20 MHz, keep
the wires short, a few centimeters, with a ground wire next to the clock; long jumpers
ring, and the panel reads garbage on some edges and not others. A logic analyzer on
SCK, CS and D/C shows the transactions this chapter counted, and the gaps between them
that the emulator leaves out.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no panel
> connected, `ch11_first_screen` and `ch11_draw_cost` printed exactly what esp32sim
> prints. That is less than it seems: both programs count the transactions and bytes
> they send, and SPI sends them whether or not a panel listens. The picture, the wire
> time and the gaps between transactions wait for an ILI9341.

## Common pitfalls

- **No copy buffers.** `SpiDma` without `with_buffers` fails with
  `DmaError(BufferTooSmall)` the first time a driver sends from flash, which
  `mipidsi`'s init does at once.
- **A DMA buffer in flash or PSRAM by mistake.** A `const` array is in flash, and a
  `static` with a large initializer may be placed there by attributes you copied. DMA
  reads internal RAM; esp-hal copies anything else, slowly, or fails if it cannot.
- **More than 32,736 bytes in one DMA transfer.** The slice half-duplex write fails
  with `Overflow` past its copy buffer, and the buffer method with
  `MaxDmaTransferSizeExceeded` past 32,736 bytes. Send large areas in bands, as the
  S31's `clear` does with 32 lines at a time.
- **Wrong color order or SPI mode.** Swapped red and blue mean `ColorOrder`; noise or
  a white panel often means a mode other than 0.
- **A CS claimed twice.** Giving the controller `with_cs` and also wrapping the bus
  with `ExclusiveDevice` on another pin leaves the panel selected by one and not the
  other. Pick one owner of CS.
- **`ascii` fonts and a degree sign.** Text with `°` drawn in a font from
  `mono_font::ascii` shows a replacement glyph. Use `mono_font::iso_8859_1`.
- **Redrawing the whole screen for one number.** At 31 ms per ILI9341 frame on a
  board, redrawing everything ten times a second leaves the bus busy a third of the
  time and the screen flickering. Draw what changed.
- **Dropping a DMA transfer.** A `select` that drops the display's future while a
  transfer runs loses the driver with it. Keep panel calls out of `select` and
  timeouts, or let the transfer finish first.

## Summary

- SPI is a clock, data lines and a chip select, in one of four modes. Panels add a
  D/C pin, or, in quad SPI, a command and an address phase before four-line data.
- esp-hal's `Spi::new(peripheral, config)` with `with_sck`, `with_mosi` and the other
  pin methods sets up a controller. `with_dma(channel)` makes it an `SpiDma`,
  `with_buffers` gives it copy buffers, and `into_async` makes its methods futures.
- DMA follows a chain of descriptors over a buffer in internal RAM. `dma_tx_buffer!`
  declares a buffer and its chain; `half_duplex_write_buffer` moves the driver and
  the buffer into an `SpiDmaTransfer`, and `wait` or `wait_for_done` gives them back.
- Drivers take an `SpiDevice`; `ExclusiveDevice` from `embedded-hal-bus` makes one
  from a bus and a CS pin, and wrappers such as `CountingDevice` can sit in between.
- `mipidsi` 0.10 drives the ILI9341 (blocking) and implements `DrawTarget`;
  `embedded-graphics` 0.8 draws primitives, text and images on any `DrawTarget`, and
  screen pieces implement `Drawable`.
- Drawing into a canvas in RAM and sending it as one window took 14 transactions and
  30,811 bytes for a tile that took 2,289 transactions and 66,194 bytes drawn straight
  onto the panel.
- `--tft-png` saves what the panel shows; the harness's `frame()` lets a test check
  pixels against the layout and palette the firmware uses.
- On the S31, the Mosaico's CO5300 takes the same screen over quad SPI through a small
  async driver, which draws into its DMA buffer and sends it without a copy.

## Exercises

1. **A bigger interface buffer.** Give `mipidsi`'s `SpiInterface` a buffer of 30,800
   bytes instead of 4,096 and run `ch11_draw_cost` again. How many transactions does
   the canvas draw take now, and what does the direct draw's count do? Is the RAM worth
   it?
   *Hint:* the window's six transactions stay. Check that the buffer stays in internal
   RAM, or esp-hal copies it through the 4,092-byte copy buffer.

2. **An icon.** Add a small thermometer icon, 16 × 32 pixels, to the left of the
   temperature value. Convert a PNG to raw big-endian RGB565 on the host, include it
   with `include_bytes!`, and draw it with `ImageRaw::<Rgb565>` and `Image`. Then move
   the value right to make room.
   *Hint:* `ImageRaw::<Rgb565>::new(BYTES, 16)` takes the width; the height follows
   from the length. A short Python script with Pillow writes the bytes.

3. **Only the digits.** The temperature tile redraws all 15,400 pixels when only the
   digits change. Draw only the value's area, 80 × 20 pixels, through a smaller canvas,
   and measure the bytes per update with `traffic()`. What must you draw under the text
   so the old digits disappear?
   *Hint:* give the `MonoTextStyle` a background color with
   `MonoTextStyleBuilder::background_color`, or fill the area first in the canvas.

4. **A landscape screen.** Rotate the ILI9341 to landscape with
   `Orientation::new().rotate(Rotation::Deg90)` and lay out the three tiles in a row of
   narrower tiles. What does `madctl` say at the end of the run, and how does the PNG
   look?
   *Hint:* `Layout::new` refuses a 320 × 240 panel as it is: the column is 280 high.
   The PNG shows the panel's portrait scan, so your landscape screen appears turned.

5. **A test for the highest value.** Write an emulated test that checks the Highest
   tile's value does not go down: read the tile's pixels at two moments after the peak
   of the heater profile and assert they are equal, while the Temperature tile's
   pixels differ.
   *Hint:* the heater profile peaks at 30 °C between 4 and 5 seconds; run the program
   longer by changing `RUN_TIME`, or compare at 4.2 s and 4.4 s.
