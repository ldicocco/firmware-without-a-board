# Chapter 11 · SPI, DMA and a First Display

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
let config = Config::default()
    .with_frequency(Rate::from_mhz(40))
    .with_mode(Mode::_0);
let spi = Spi::new(parts.spi, config)
    .map_err(|_| Error::Config)?
    .with_sck(parts.sclk)
    .with_mosi(parts.mosi)
    .with_dma(parts.dma)
    // Copy buffers, for data the DMA cannot read where it is (flash).
    .with_buffers(
        esp_hal::dma_rx_buffer!(4092).map_err(|_| Error::Config)?,
        esp_hal::dma_tx_buffer!(4092).map_err(|_| Error::Config)?,
    );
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

```rust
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

```rust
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
/// The CO5300. The SPI driver and the pixel buffer each live in an `Option`: a DMA
/// transfer takes both and gives them back when it ends.
pub struct Panel {
    spi: Option<SpiDma<'static, Async>>,
    pixels: Option<DmaTxBuf>,
    traffic: Traffic,
    _power: Output<'static>,
    _reset: Output<'static>,
}
```

```rust
/// Sends the pixel buffer, as far as its length, after `command`, on four lines.
/// The driver and the buffer move into the transfer; this task sleeps until the
/// DMA interrupt says it ended, and then takes both back.
async fn send_pixels(&mut self, command: u8) -> Result<(), Error> {
    let (spi, pixels) = match (self.spi.take(), self.pixels.take()) {
        (Some(spi), Some(pixels)) => (spi, pixels),
        // One of them is missing: put back the other, and fail.
        (spi, pixels) => {
            self.spi = spi;
            self.pixels = pixels;
            return Err(Error::Lost);
        }
    };
    let len = pixels.len();
    let mut transfer = match spi.half_duplex_write_buffer(
        DataMode::Quad,
        Command::_8Bit(u16::from(WRITE_PIXELS), DataMode::Single),
        address(command),
        0,
        len,
        pixels,
    ) {
        Ok(transfer) => transfer,
        Err((error, spi, pixels)) => {
            self.spi = Some(spi);
            self.pixels = Some(pixels);
            return Err(Error::Spi(error));
        }
    };
    transfer.wait_for_done().await;
    let (spi, pixels) = transfer.wait();
    self.spi = Some(spi);
    self.pixels = Some(pixels);
    self.count(len);
    Ok(())
}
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
let cs = Output::new(parts.cs, Level::High, OutputConfig::default());
let dc = Output::new(parts.dc, Level::Low, OutputConfig::default());
let device =
    ExclusiveDevice::new(spi, cs, Delay::new()).map_err(|_| Error::Config)?;

static COUNTER: StaticCell<BusCounter> = StaticCell::new();
let counter = &*COUNTER.init(BusCounter::new());
let device = CountingDevice::new(device, counter);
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
/// How much went over a bus: transactions (one chip-select low each) and bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traffic {
    pub transactions: u32,
    pub bytes: u32,
}

impl Traffic {
    /// One transaction of `bytes` bytes.
    pub fn transaction(bytes: usize) -> Self {
        Self {
            transactions: 1,
            bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
        }
    }
}

impl Add for Traffic {
    type Output = Traffic;

    fn add(self, more: Traffic) -> Traffic {
        Traffic {
            transactions: self.transactions.wrapping_add(more.transactions),
            bytes: self.bytes.wrapping_add(more.bytes),
        }
    }
}

impl AddAssign for Traffic {
    fn add_assign(&mut self, more: Traffic) {
        *self = *self + more;
    }
}

impl Sub for Traffic {
    type Output = Traffic;

    /// The traffic between two counts, the earlier one subtracted.
    fn sub(self, earlier: Traffic) -> Traffic {
        Traffic {
            transactions: self.transactions.wrapping_sub(earlier.transactions),
            bytes: self.bytes.wrapping_sub(earlier.bytes),
        }
    }
}

impl fmt::Display for Traffic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} transactions, {} bytes",
            self.transactions, self.bytes
        )
    }
}

/// The running count a `CountingDevice` adds to. It stays with the caller while the
/// device itself goes into a driver, so the program can read it at any time.
#[derive(Debug, Default)]
pub struct BusCounter(Cell<Traffic>);

impl BusCounter {
    pub const fn new() -> Self {
        Self(Cell::new(Traffic {
            transactions: 0,
            bytes: 0,
        }))
    }

    /// Everything counted so far.
    pub fn traffic(&self) -> Traffic {
        self.0.get()
    }

    /// Adds `more` to the count.
    fn count(&self, more: Traffic) {
        self.0.set(self.0.get() + more);
    }
}

/// An `SpiDevice` that passes every transaction on to `device` and counts it.
pub struct CountingDevice<'a, D> {
    device: D,
    counter: &'a BusCounter,
}

impl<'a, D: SpiDevice> CountingDevice<'a, D> {
    pub fn new(device: D, counter: &'a BusCounter) -> Self {
        Self { device, counter }
    }
}

impl<D: SpiDevice> ErrorType for CountingDevice<'_, D> {
    type Error = D::Error;
}

impl<D: SpiDevice> SpiDevice for CountingDevice<'_, D> {
    fn transaction(
        &mut self,
        operations: &mut [Operation<'_, u8>],
    ) -> Result<(), D::Error> {
        let bytes: usize = operations
            .iter()
            .map(|operation| match operation {
                Operation::Read(words) => words.len(),
                Operation::Write(words) => words.len(),
                Operation::Transfer(read, write) => read.len().max(write.len()),
                Operation::TransferInPlace(words) => words.len(),
                Operation::DelayNs(_) => 0,
            })
            .sum();
        self.counter.count(Traffic::transaction(bytes));
        self.device.transaction(operations)
    }
}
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
// `mipidsi` copies pixels into this buffer and sends it whenever it is full.
static INTERFACE: StaticCell<[u8; 4096]> = StaticCell::new();
let interface = SpiInterface::new(device, dc, INTERFACE.init([0; 4096]));

let display = Builder::new(ILI9341Rgb565, interface)
    .color_order(ColorOrder::Bgr)
    .init(&mut Delay::new())?;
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
/// SPI2 with a DMA channel, wrapped as a device with its own chip select, counted.
type Device = CountingDevice<
    'static,
    ExclusiveDevice<SpiDma<'static, Blocking>, Output<'static>, Delay>,
>;

/// `mipidsi`'s driver for the ILI9341 on that device, with GPIO9 as D/C.
pub type Ili9341 =
    Display<SpiInterface<'static, Device, Output<'static>>, ILI9341Rgb565, NoResetPin>;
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
/// The title bar, drawn with its top left corner at (0, 0) of the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Title;

impl Drawable for Title {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        Rectangle::new(Point::zero(), Layout::TITLE)
            .into_styled(PrimitiveStyle::with_fill(palette::TITLE))
            .draw(target)?;
        let style = MonoTextStyle::new(&FONT_10X20, palette::TEXT);
        let left_middle = Point::zero() + Size::new(10, Layout::TITLE.height / 2);
        Text::with_baseline("Lab Monitor", left_middle, style, Baseline::Middle)
            .draw(target)?;
        Ok(())
    }
}
```

`draw` fills a 220 × 40 rectangle in the title color and writes "Lab Monitor" 10
pixels from the left, centered vertically by `Baseline::Middle`. It draws at (0, 0) of
whatever target it is given; where the title appears on the panel is someone else's
decision. The `?` after each `draw` passes the target's error on, whatever type that
is.

A tile shows a label, a value in a large font, and, on the temperature tile, the time
of the reading:

```rust
/// One tile showing `values`, drawn with its top left corner at (0, 0) of the
/// target: a rounded panel, a label, and a value in a large font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileView {
    pub tile: Tile,
    pub values: Values,
}

impl Drawable for TileView {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let Self { tile, values } = *self;
        let mut value: String<24> = String::new();
        let (label, fill) = match tile {
            Tile::Temperature => {
                write!(value, "{}", values.reading.value).ok();
                ("Temperature", palette::TILE)
            }
            Tile::Highest => {
                write!(value, "{}", values.highest).ok();
                ("Highest", palette::TILE)
            }
            Tile::Alarm if values.alarm => {
                value.push_str("ALARM").ok();
                ("Alarm", palette::ALARM)
            }
            Tile::Alarm => {
                value.push_str("OK").ok();
                ("Alarm", palette::OK)
            }
        };

        let area = Rectangle::new(Point::zero(), Layout::TILE);
        area.into_styled(PrimitiveStyle::with_fill(palette::BACKGROUND))
            .draw(target)?;
        RoundedRectangle::with_equal_corners(area, Size::new(8, 8))
            .into_styled(PrimitiveStyle::with_fill(fill))
            .draw(target)?;

        let small = MonoTextStyle::new(&FONT_7X13, palette::LABEL);
        let large = MonoTextStyle::new(&FONT_10X20, palette::TEXT);
        Text::with_baseline(label, Point::new(10, 8), small, Baseline::Top)
            .draw(target)?;
        Text::with_baseline(&value, Point::new(10, 32), large, Baseline::Top)
            .draw(target)?;

        if tile == Tile::Temperature {
            let mut when: String<24> = String::new();
            write!(when, "at {} ms", values.reading.at_ms).ok();
            let right = TextStyleBuilder::new()
                .alignment(Alignment::Right)
                .baseline(Baseline::Top)
                .build();
            Text::with_text_style(&when, Point::new(210, 8), small, right)
                .draw(target)?;
        }
        Ok(())
    }
}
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
/// Where everything goes: a column 220 pixels wide, a 40-pixel title and three
/// 70-pixel tiles 10 pixels apart, centered on the panel. The column fits a
/// 240 × 320 ILI9341 and the circle a 480 × 480 round AMOLED shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    origin: Point,
}

impl Layout {
    pub const TITLE: Size = Size::new(220, 40);
    pub const TILE: Size = Size::new(220, 70);
    pub const GAP: u32 = 10;
    /// The whole column: the title, then a gap and a tile, three times.
    pub const COLUMN: Size = Size::new(
        Self::TITLE.width,
        Self::TITLE.height + 3 * (Self::GAP + Self::TILE.height),
    );

    /// The layout for a panel of `display` pixels, or `None` if the column does not fit.
    pub fn new(display: Size) -> Option<Self> {
        let spare_x = display.width.checked_sub(Self::COLUMN.width)?;
        let spare_y = display.height.checked_sub(Self::COLUMN.height)?;
        let origin = Point::new(
            i32::try_from(spare_x / 2).ok()?,
            i32::try_from(spare_y / 2).ok()?,
        );
        Some(Self { origin })
    }

    /// The title bar's place on the panel.
    pub fn title(&self) -> Rectangle {
        Rectangle::new(self.origin, Self::TITLE)
    }

    /// A tile's place on the panel.
    pub fn tile(&self, tile: Tile) -> Rectangle {
        let step = Self::GAP + Self::TILE.height;
        let row = u32::try_from(tile.row()).unwrap_or_default();
        let top = Self::TITLE.height + Self::GAP + row * step;
        Rectangle::new(self.origin + Size::new(0, top), Self::TILE)
    }
}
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
/// What the screen shows: the latest filtered reading, the highest value so far, and
/// whether the alarm is raised. The display task keeps the last `Values` it drew and
/// redraws only the tiles whose part of it changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Values {
    pub reading: Reading,
    pub highest: Temperature,
    pub alarm: bool,
}

/// The screen's tiles, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Temperature,
    Highest,
    Alarm,
}

impl Tile {
    pub const ALL: [Tile; 3] = [Tile::Temperature, Tile::Highest, Tile::Alarm];

    /// The tile's row on the screen, from 0 at the top: also its index in `ALL`.
    pub const fn row(self) -> usize {
        match self {
            Tile::Temperature => 0,
            Tile::Highest => 1,
            Tile::Alarm => 2,
        }
    }

    /// Whether this tile shows something that differs between `old` and `new`.
    fn differs(self, old: &Values, new: &Values) -> bool {
        match self {
            Tile::Temperature => old.reading != new.reading,
            Tile::Highest => old.highest != new.highest,
            Tile::Alarm => old.alarm != new.alarm,
        }
    }
}

/// The tiles to redraw when `new` replaces `old`: all of them on the first draw.
pub fn changed_tiles<'a>(
    old: Option<&'a Values>,
    new: &'a Values,
) -> impl Iterator<Item = Tile> + 'a {
    Tile::ALL
        .into_iter()
        .filter(move |tile| old.is_none_or(|old| tile.differs(old, new)))
}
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
let origin = layout.tile(Tile::Temperature).top_left;
let before = panel.traffic();
TILE.draw(&mut panel.direct().translated(origin))
    .map_err(Error::from)
    .expect("drawn directly");
report("direct", panel.traffic() - before);
```

The second is to draw the tile into a buffer in RAM, and send the buffer to the panel
as one window. The logic crate has a `DrawTarget` for that, `Canvas`, which keeps
pixels as the panel wants them, big-endian RGB565:

```rust
/// A rectangle of RGB565 pixels in memory the caller provides, two bytes per pixel,
/// most significant byte first: the order a panel takes them over SPI. Drawing on it
/// costs no bus traffic; sending it is one transfer.
pub struct Canvas<'a> {
    size: Size,
    pixels: &'a mut [[u8; 2]],
}

impl<'a> Canvas<'a> {
    /// A canvas of `size` over the start of `bytes`, or `None` if `bytes` is too
    /// small to hold it.
    pub fn new(size: Size, bytes: &'a mut [u8]) -> Option<Self> {
        let len = Self::len_of(size)?;
        let pixels = bytes.get_mut(..len)?.as_chunks_mut::<2>().0;
        Some(Self { size, pixels })
    }

    /// The bytes a canvas of `size` needs, if that fits in a `usize`.
    pub fn len_of(size: Size) -> Option<usize> {
        let pixels = usize::try_from(size.width)
            .ok()?
            .checked_mul(usize::try_from(size.height).ok()?)?;
        pixels.checked_mul(2)
    }

    /// The pixels as they go on the wire.
    pub fn bytes(&self) -> &[u8] {
        self.pixels.as_flattened()
    }

    /// The pixels as colors, row by row from the top left.
    pub fn colors(&self) -> impl Iterator<Item = Rgb565> + '_ {
        self.pixels.iter().copied().map(color_of)
    }

    /// The color at `point`, if it is on the canvas.
    pub fn pixel(&self, point: Point) -> Option<Rgb565> {
        let index = self.index(point)?;
        self.pixels.get(index).copied().map(color_of)
    }

    /// Where the pixel at `point` is, if it is on the canvas.
    fn index(&self, point: Point) -> Option<usize> {
        let x = u32::try_from(point.x)
            .ok()
            .filter(|&x| x < self.size.width)?;
        let y = u32::try_from(point.y)
            .ok()
            .filter(|&y| y < self.size.height)?;
        usize::try_from(y * self.size.width + x).ok()
    }
}

/// A pixel's two bytes as a color.
fn color_of(pair: [u8; 2]) -> Rgb565 {
    Rgb565::from(RawU16::new(u16::from_be_bytes(pair)))
}

impl OriginDimensions for Canvas<'_> {
    fn size(&self) -> Size {
        self.size
    }
}

impl DrawTarget for Canvas<'_> {
    type Color = Rgb565;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            if let Some(index) = self.index(point) {
                self.pixels[index] = color.into_storage().to_be_bytes();
            }
        }
        Ok(())
    }

    fn fill_solid(
        &mut self,
        area: &Rectangle,
        color: Self::Color,
    ) -> Result<(), Self::Error> {
        let pair = color.into_storage().to_be_bytes();
        let area = area.intersection(&self.bounding_box());
        // Each row of the area is a run of `run` pixels in memory.
        let run = usize::try_from(area.size.width).unwrap_or_default();
        for y in area.rows() {
            let start = self.index(Point::new(area.top_left.x, y));
            if let Some(row) =
                start.and_then(|start| self.pixels.get_mut(start..start + run))
            {
                row.fill(pair);
            }
        }
        Ok(())
    }
}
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
/// Draws `item` on a canvas the size of `area`, then sends the canvas to that
/// area of the panel: one window and one memory write.
pub async fn draw<T>(&mut self, area: Rectangle, item: &T) -> Result<(), Error>
where
    T: Drawable<Color = Rgb565>,
{
    let mut canvas = Canvas::new(area.size, self.pixels.as_mut_slice())
        .ok_or(Error::Area(area))?;
    let Ok(_) = item.draw(&mut canvas);
    Ok(self.display.fill_contiguous(&area, canvas.colors())?)
}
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
init: 16 transactions, 11 bytes, 2 us of data at 40 MHz
clear: 44 transactions, 153611 bytes, 30722 us of data at 40 MHz
direct: 2289 transactions, 66194 bytes, 13238 us of data at 40 MHz
canvas: 14 transactions, 30811 bytes, 6162 us of data at 40 MHz
ch11_draw_cost: done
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
#[test]
fn a_tile_drawn_directly_matches_one_drawn_through_a_canvas() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch11-spi-dma-display", "ch11_draw_cost")?;
    let mut sim = Sim::boot(&firmware, board(Chip::S3))?;
    sim.run_until_console("ch11_draw_cost: done", Duration::from_secs(5))?;

    let frame = sim.frame()?;
    let direct = pixels(&frame, &layout(&frame).tile(Tile::Temperature));
    let canvas = pixels(&frame, &layout(&frame).tile(Tile::Highest));
    assert_eq!(direct.len(), 220 * 70);
    assert!(direct == canvas, "the two copies of the tile differ");
    Ok(())
}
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
#[test]
fn the_alarm_tile_turns_red_when_the_alarm_is_raised() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware =
            Firmware::build(chip, "ch11-spi-dma-display", "ch11_first_screen")?;
        let mut sim = Sim::boot(&firmware, board(chip))?;
        sim.run_until_console("display: cleared, title drawn", SOON)?;
        sim.run_for(Duration::from_secs(2))?;

        let warming = sim.frame()?;
        let title = layout(&warming).title();
        assert_eq!(
            pixel(&warming, title.top_left + Point::new(5, 5)),
            Some(palette::TITLE),
            "{chip}: the title bar"
        );
        assert_eq!(
            tile_color(&warming, Tile::Alarm),
            Some(palette::OK),
            "{chip}"
        );

        sim.run_until_console("sampler: alarm raised", Duration::from_secs(3))?;
        // The display task redraws within one sampling period.
        sim.run_for(Duration::from_millis(100))?;
        let raised = sim.frame()?;
        assert_eq!(
            tile_color(&raised, Tile::Alarm),
            Some(palette::ALARM),
            "{chip}"
        );

        sim.run_until_console("ch11_first_screen: done", Duration::from_secs(2))?;
        golden::check(
            &golden::firmware_file("ch11-spi-dma-display", "ch11_first_screen", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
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
/// The first byte of every transaction: a register access on one line, or pixels
/// on four.
const WRITE_REGISTER: u8 = 0x02;
const WRITE_PIXELS: u8 = 0x32;

/// MIPI DCS commands, the same numbers as the ILI9341's.
const SLEEP_OUT: u8 = 0x11;
const PIXEL_FORMAT: u8 = 0x3a;
const DISPLAY_ON: u8 = 0x29;
const BRIGHTNESS: u8 = 0x51;
const COLUMNS: u8 = 0x2a;
const ROWS: u8 = 0x2b;
const MEMORY_WRITE: u8 = 0x2c;
const MEMORY_WRITE_CONTINUE: u8 = 0x3c;

/// The command goes in the middle byte of the 24-bit address.
fn address(command: u8) -> Address {
    Address::_24Bit(u32::from(command) << 8, DataMode::Single)
}
```

A register write is the command byte 0x02, then a 24-bit address with the DCS command
in its middle byte, then the parameters, all on one line. A pixel write is 0x32, the
address with RAMWR (0x2C) or RAMWRC (0x3C, "continue where the last write ended"),
and then the pixels on four lines. esp-hal's half-duplex methods send exactly that
shape: `Command::_8Bit` for the first byte, `Address::_24Bit` for the address, and a
`DataMode` for the data phase.

The driver's peripherals come in a parameter struct, the board's wiring in one place:

```rust
let config = Config::default()
    .with_frequency(Rate::from_mhz(40))
    .with_mode(Mode::_0);
let spi = Spi::new(parts.spi, config)
    .map_err(|_| Error::Config)?
    .with_sck(parts.sclk)
    .with_cs(parts.cs)
    .with_sio0(parts.sio0)
    .with_sio1(parts.sio1)
    .with_sio2(parts.sio2)
    .with_sio3(parts.sio3)
    .with_dma(parts.dma)
    // Small copy buffers, for the commands' arguments.
    .with_buffers(
        esp_hal::dma_rx_buffer!(64).map_err(|_| Error::Config)?,
        esp_hal::dma_tx_buffer!(64).map_err(|_| Error::Config)?,
    )
    .into_async();
// The pixels' own buffer, in internal RAM, with its DMA descriptors.
let pixels =
    esp_hal::dma_tx_buffer!(PIXEL_BUFFER).map_err(|_| Error::Config)?;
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
/// Draws `item` on a canvas the size of `area` in the DMA buffer itself, then
/// sends the buffer to that area of the panel: one window, one transfer, no copy.
pub async fn draw<T>(&mut self, area: Rectangle, item: &T) -> Result<(), Error>
where
    T: Drawable<Color = Rgb565>,
{
    let pixels = self.pixels.as_mut().ok_or(Error::Lost)?;
    let mut canvas =
        Canvas::new(area.size, pixels.as_mut_slice()).ok_or(Error::Area(area))?;
    let Ok(_) = item.draw(&mut canvas);
    let len = canvas.bytes().len();
    pixels.set_length(len);

    self.window(&area).await?;
    self.send_pixels(MEMORY_WRITE).await
}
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
/// What can go wrong between the program and its panel.
#[derive(Debug)]
pub enum Error {
    /// The SPI driver failed, DMA errors included.
    Spi(esp_hal::spi::Error),
    /// The area is not on the panel, or larger than the pixel buffer.
    Area(Rectangle),
    /// The panel driver refused the panel's settings (`mipidsi`, at start-up).
    Config,
    /// A transfer was dropped before it ended, and took the bus with it: the panel
    /// is no longer usable.
    Lost,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Spi(error) => write!(f, "SPI: {error:?}"),
            Error::Area(area) => write!(
                f,
                "{} × {} at ({}, {}) does not fit",
                area.size.width, area.size.height, area.top_left.x, area.top_left.y
            ),
            Error::Config => f.write_str("the panel driver refused its settings"),
            Error::Lost => f.write_str("a transfer was dropped and the bus with it"),
        }
    }
}

impl core::error::Error for Error {}

impl From<esp_hal::spi::Error> for Error {
    fn from(error: esp_hal::spi::Error) -> Self {
        Error::Spi(error)
    }
}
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
/// What the screen shows: only the latest matters, so a display that falls behind
/// skips values instead of queueing them.
static SHOWN: Watch<CriticalSectionRawMutex, Values, 1> = Watch::new();
type ValuesSender = watch::Sender<'static, CriticalSectionRawMutex, Values, 1>;
```

A queue would be wrong here. If the display falls behind, a queue makes it draw every
stale value in turn; a watch keeps only the latest, and a slow display skips straight
to it. The screen shows the newest reading, never a backlog.

```rust
/// Samples, smooths and checks ten times a second, and publishes what the screen
/// should show.
#[embassy_executor::task]
async fn sampler(
    mut sensor: SimulatedSensor,
    mut threshold: Threshold,
    shown: ValuesSender,
) {
    let mut average = MovingAverage::<4>::new();
    let mut highest = Temperature::from_centi(i32::MIN);
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
    let mut at_ms = 0;
    loop {
        ticker.next().await;
        at_ms += PERIOD_MS;
        let value = average.push(sensor.read(at_ms));
        let reading = Reading { at_ms, value };
        if let Some(transition) = threshold.update(value) {
            println!(
                "sampler: {}",
                Alarm {
                    transition,
                    reading
                }
            );
        }
        highest = highest.max(value);
        shown.send(Values {
            reading,
            highest,
            alarm: threshold.is_raised(),
        });
    }
}
```

The sampler is Chapter 6's pipeline folded into one task, since nothing else needs its
intermediate steps, plus the highest value so far. It prints only the alarm's
transitions. Its readings go to the screen.

The board-support part is the only `cfg` in the program, the parts each chip's panel
takes:

```rust
#[cfg(feature = "s3")]
let parts = PanelParts {
    spi: peripherals.SPI2,
    dma: peripherals.DMA_CH0,
    sclk: peripherals.GPIO12,
    mosi: peripherals.GPIO11,
    cs: peripherals.GPIO10,
    dc: peripherals.GPIO9,
};
#[cfg(feature = "s31")]
let parts = PanelParts {
    spi: peripherals.SPI2,
    dma: peripherals.DMA_AXI_CH0,
    sclk: peripherals.GPIO42,
    cs: peripherals.GPIO50,
    sio0: peripherals.GPIO36,
    sio1: peripherals.GPIO51,
    sio2: peripherals.GPIO35,
    sio3: peripherals.GPIO9,
    reset: peripherals.GPIO44,
    power: peripherals.GPIO60,
};
let mut panel = Panel::new(parts).await.expect("the panel starts");
```

After clearing the panel and drawing the title, the main task waits for new values
and redraws what changed, until its deadline:

```rust
let deadline = Instant::now() + RUN_TIME;
let mut last: Option<Values> = None;
let mut redraws = [0_u32; Tile::ALL.len()];
while let Ok(values) = with_deadline(deadline, shown.changed()).await {
    for tile in changed_tiles(last.as_ref(), &values) {
        let drawn = panel
            .draw(layout.tile(tile), &TileView { tile, values })
            .await;
        match drawn {
            Ok(()) => redraws[tile.row()] += 1,
            Err(error) => println!("display: {tile:?} not drawn: {error}"),
        }
    }
    last = Some(values);
}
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
ch11_first_screen: on the esp32s3, a 240 × 320 panel
display: cleared, title drawn, 71 transactions, 171233 bytes
sampler: alarm raised at 28.11 °C (sampled at 3400 ms)
display: redrawn temperature 44, highest 37, alarm 2: 1162 transactions, 2557313 bytes
display: showing 29.97 °C (sampled at 4400 ms), alarm true
ch11_first_screen: done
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
ch11_first_screen: on the esp32s31, a 480 × 480 panel
display: cleared, title drawn, 24 transactions, 478514 bytes
sampler: alarm raised at 28.11 °C (sampled at 3400 ms)
display: redrawn temperature 44, highest 37, alarm 2: 249 transactions, 2558060 bytes
display: showing 29.97 °C (sampled at 4400 ms), alarm true
ch11_first_screen: done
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
