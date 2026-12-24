# Chapter 14 · Framebuffers, PSRAM and Large Panels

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
/// Which byte of a pixel comes first in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteOrder {
    /// Low byte first. The S3's LCD_CAM reads a framebuffer as little-endian 16-bit
    /// words and puts each on its sixteen data lines as it is.
    Little,
    /// High byte first: the order an SPI panel takes a pixel's two bytes on the wire.
    Big,
}

impl ByteOrder {
    /// The two bytes of `color` in this order.
    pub fn encode(self, color: Rgb565) -> [u8; 2] {
        let raw = color.into_storage();
        match self {
            ByteOrder::Little => raw.to_le_bytes(),
            ByteOrder::Big => raw.to_be_bytes(),
        }
    }

    /// The color two bytes in this order stand for.
    pub fn decode(self, pair: [u8; 2]) -> Rgb565 {
        let raw = match self {
            ByteOrder::Little => u16::from_le_bytes(pair),
            ByteOrder::Big => u16::from_be_bytes(pair),
        };
        Rgb565::from(RawU16::new(raw))
    }
}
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
/// `size` pixels in a byte buffer: row `y` starts `y × stride` bytes in, and each
/// pixel takes two bytes in `order`. The bytes past a row's last pixel, up to the
/// stride, belong to no pixel and are never written.
pub struct Framebuffer<'a> {
    size: Size,
    stride: usize,
    order: ByteOrder,
    bytes: &'a mut [u8],
}

impl<'a> Framebuffer<'a> {
    /// A framebuffer whose rows follow each other with no gap: the stride is the
    /// width times two.
    pub fn packed(
        size: Size,
        order: ByteOrder,
        bytes: &'a mut [u8],
    ) -> Result<Self, ShapeError> {
        let row = Self::row_bytes(size);
        Self::new(size, row, order, bytes)
    }

    /// A framebuffer with rows `stride` bytes apart.
    pub fn new(
        size: Size,
        stride: usize,
        order: ByteOrder,
        bytes: &'a mut [u8],
    ) -> Result<Self, ShapeError> {
        let row = Self::row_bytes(size);
        if stride < row {
            return Err(ShapeError::StrideTooShort { stride, row });
        }
        let needed = Self::bytes_for(size, stride);
        let given = bytes.len();
        let bytes = bytes
            .get_mut(..needed)
            .ok_or(ShapeError::TooSmall { needed, given })?;
        Ok(Self {
            size,
            stride,
            order,
            bytes,
        })
    }

    // Both are `const fn`s, for buffer sizes in constants, where `usize::try_from`
    // cannot be called: `as` it is, and it loses nothing, since `usize` has at least
    // 32 bits on both chips and on the host.

    /// The bytes a frame of `size` takes with rows `stride` bytes apart.
    pub const fn bytes_for(size: Size, stride: usize) -> usize {
        stride * size.height as usize
    }

    /// The bytes one row of `size` pixels takes.
    pub const fn row_bytes(size: Size) -> usize {
        size.width as usize * 2
    }
```

`Framebuffer` borrows its bytes rather than owning them: the same type wraps a static
array, a `DmaTxBuf`'s memory or a vector in PSRAM. `new` checks the shape once, so the
drawing code can rely on it. The checks return a `ShapeError` with `Display` and
`core::error::Error`, the book's usual driver error shape.

Where a pixel starts follows from the stride:

```rust
/// Where the pixel at `point` starts, if it is on the frame.
fn offset(&self, point: Point) -> Option<usize> {
    let x = u32::try_from(point.x)
        .ok()
        .filter(|&x| x < self.size.width)?;
    let y = u32::try_from(point.y)
        .ok()
        .filter(|&y| y < self.size.height)?;
    let x = usize::try_from(x).ok()?;
    let y = usize::try_from(y).ok()?;
    Some(y * self.stride + x * 2)
}
```

The conversions go through `try_from`, so a negative coordinate is `None`, not an
enormous index. That makes clipping free: a pixel off the frame has no offset.

The `DrawTarget` implementation is Chapter 11's canvas with a stride:

```rust
impl DrawTarget for Framebuffer<'_> {
    type Color = Rgb565;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            if let Some(at) = self.offset(point) {
                self.bytes[at..at + 2].copy_from_slice(&self.order.encode(color));
            }
        }
        Ok(())
    }

    /// A rectangle is a run of bytes in each row it covers: fill the runs, not the
    /// pixels one by one.
    fn fill_solid(
        &mut self,
        area: &Rectangle,
        color: Self::Color,
    ) -> Result<(), Self::Error> {
        let area = area.intersection(&self.bounding_box());
        let (Some(start), Some(end)) = (
            self.offset(area.top_left),
            area.bottom_right().and_then(|corner| self.offset(corner)),
        ) else {
            return Ok(());
        };
        let pair = self.order.encode(color);
        let run = end % self.stride + 2 - start % self.stride;
        for row in self.bytes[start..end + 2].chunks_mut(self.stride) {
            if let Some(pixels) = row.get_mut(..run) {
                pixels.as_chunks_mut::<2>().0.fill(pair);
            }
        }
        Ok(())
    }
}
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
/// One direction of the scan, in a panel datasheet's terms: in pixel clocks for a
/// line, in lines for a frame. The sync pulse comes first, then the back porch, the
/// active pixels and the front porch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axis {
    pub sync: u16,
    pub back_porch: u16,
    pub active: u16,
    pub front_porch: u16,
}

impl Axis {
    /// Everything in one line, or one frame: what the panel scans, visible or not.
    pub fn total(&self) -> u32 {
        u32::from(self.sync)
            + u32::from(self.back_porch)
            + u32::from(self.active)
            + u32::from(self.front_porch)
    }

    /// The blank part before the first active pixel or line: the sync pulse and the
    /// back porch. esp-hal's `FrameTiming` calls this the "front porch".
    pub fn before_active(&self) -> u32 {
        u32::from(self.sync) + u32::from(self.back_porch)
    }
}
```

```rust
/// The timing an RGB panel needs: a pixel clock, and the shape of a line and a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RgbTiming {
    pub pixel_clock_hz: u32,
    pub horizontal: Axis,
    pub vertical: Axis,
}

impl RgbTiming {
    /// The Waveshare ESP32-S3-Touch-LCD-4B's ST7701S at 16 MHz, as a firmware for
    /// the board programs LCD_CAM (read from its registers in esp32sim).
    pub const WAVESHARE_LCD4B: Self = Self {
        pixel_clock_hz: 16_000_000,
        horizontal: Axis {
            sync: 10,
            back_porch: 10,
            active: 480,
            front_porch: 20,
        },
        vertical: Axis {
            sync: 10,
            back_porch: 10,
            active: 480,
            front_porch: 10,
        },
    };

    /// Pixel clocks in one frame, blanking included.
    pub fn clocks_per_frame(&self) -> u64 {
        u64::from(self.horizontal.total()) * u64::from(self.vertical.total())
    }

    /// How long one line takes, in nanoseconds.
    pub fn line_ns(&self) -> u64 {
        u64::from(self.horizontal.total()) * 1_000_000_000
            / u64::from(self.pixel_clock_hz)
    }

    /// How long one frame takes, in microseconds.
    pub fn frame_us(&self) -> u64 {
        self.clocks_per_frame() * 1_000_000 / u64::from(self.pixel_clock_hz)
    }

    /// Frames a second.
    pub fn refresh(&self) -> Millihertz {
        let millihertz =
            u64::from(self.pixel_clock_hz) * 1000 / self.clocks_per_frame();
        Millihertz(u32::try_from(millihertz).unwrap_or(u32::MAX))
    }

    /// How fast the pixels leave memory while a line's active part is on the wire,
    /// in bytes a second, at two bytes a pixel.
    pub fn active_bytes_per_second(&self) -> u64 {
        u64::from(self.pixel_clock_hz) * 2
    }
}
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
/// The Waveshare ESP32-S3-Touch-LCD-4B's RGB panel: the I²C bus to its TCA9554, and
/// LCD_CAM's sixteen data lines and four control lines. Data line `n` carries bit
/// `n` of each 16-bit pixel: blue on 0 to 4, green on 5 to 10, red on 11 to 15.
/// The pins come from the GPIO matrix of a firmware that runs on the board.
#[cfg(feature = "s3")]
pub struct Lcd4bParts {
    pub i2c: esp_hal::peripherals::I2C0<'static>,
    pub sda: esp_hal::peripherals::GPIO47<'static>,
    pub scl: esp_hal::peripherals::GPIO48<'static>,
    pub lcd_cam: esp_hal::peripherals::LCD_CAM<'static>,
    pub dma: esp_hal::peripherals::DMA_CH0<'static>,
    pub pclk: esp_hal::peripherals::GPIO9<'static>,
    pub hsync: esp_hal::peripherals::GPIO46<'static>,
    pub vsync: esp_hal::peripherals::GPIO3<'static>,
    pub de: esp_hal::peripherals::GPIO17<'static>,
    pub blue: (
        esp_hal::peripherals::GPIO40<'static>,
        esp_hal::peripherals::GPIO41<'static>,
        esp_hal::peripherals::GPIO42<'static>,
        esp_hal::peripherals::GPIO2<'static>,
        esp_hal::peripherals::GPIO1<'static>,
    ),
    pub green: (
        esp_hal::peripherals::GPIO21<'static>,
        esp_hal::peripherals::GPIO8<'static>,
        esp_hal::peripherals::GPIO18<'static>,
        esp_hal::peripherals::GPIO45<'static>,
        esp_hal::peripherals::GPIO38<'static>,
        esp_hal::peripherals::GPIO39<'static>,
    ),
    pub red: (
        esp_hal::peripherals::GPIO10<'static>,
        esp_hal::peripherals::GPIO11<'static>,
        esp_hal::peripherals::GPIO12<'static>,
        esp_hal::peripherals::GPIO13<'static>,
        esp_hal::peripherals::GPIO14<'static>,
    ),
}
```

Data line `n` carries bit `n` of the pixel: blue on lines 0 to 4, green on 5 to 10,
red on 11 to 15. The board routes red to GPIOs 10 to 14 and blue to 40, 41, 42, 2 and
1, the opposite of the example in esp-hal's documentation, which is for Espressif's own
development board. Copy a pin list from a different board and red and blue swap
places, a mistake the test pattern below makes obvious at a glance.

Moving twenty-five fields out of `Peripherals` by hand in every program is noise, and
a function cannot do it without taking the whole struct. A macro can:

```rust
/// Moves the Waveshare ESP32-S3-Touch-LCD-4B's display pins out of esp-hal's
/// `Peripherals` into an [`Lcd4bParts`]: a macro, so that the program's other
/// peripherals stay where they are.
#[cfg(feature = "s3")]
#[macro_export]
macro_rules! lcd4b_parts {
    ($peripherals:ident) => {
        $crate::board::Lcd4bParts {
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO47,
            scl: $peripherals.GPIO48,
            lcd_cam: $peripherals.LCD_CAM,
            dma: $peripherals.DMA_CH0,
            pclk: $peripherals.GPIO9,
            hsync: $peripherals.GPIO46,
            vsync: $peripherals.GPIO3,
            de: $peripherals.GPIO17,
            blue: (
                $peripherals.GPIO40,
                $peripherals.GPIO41,
                $peripherals.GPIO42,
                $peripherals.GPIO2,
                $peripherals.GPIO1,
            ),
            green: (
                $peripherals.GPIO21,
                $peripherals.GPIO8,
                $peripherals.GPIO18,
                $peripherals.GPIO45,
                $peripherals.GPIO38,
                $peripherals.GPIO39,
            ),
            red: (
                $peripherals.GPIO10,
                $peripherals.GPIO11,
                $peripherals.GPIO12,
                $peripherals.GPIO13,
                $peripherals.GPIO14,
            ),
        }
    };
}
```

`lcd4b_parts!(peripherals)` expands to the struct literal, which moves those fields
and leaves the others in `peripherals` for the rest of the program.

### esp-hal's DPI driver

LCD_CAM in DPI mode is esp-hal's `lcd_cam::lcd::dpi::Dpi`. Its `Config` holds the clock
and the frame's shape:

```rust
/// LCD_CAM's DPI settings for `timing`: sixteen data lines, pixels as they are in
/// memory, the sync lines idle high and data enable idle low.
fn dpi_config(timing: &RgbTiming) -> Config {
    let to_usize = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
    let (h, v) = (timing.horizontal, timing.vertical);
    Config::default()
        .with_frequency(Rate::from_hz(timing.pixel_clock_hz))
        .with_clock_mode(ClockMode {
            polarity: Polarity::IdleLow,
            phase: Phase::ShiftLow,
        })
        .with_format(Format {
            enable_2byte_mode: true,
            ..Format::default()
        })
        .with_timing(FrameTiming {
            horizontal_active_width: usize::from(h.active),
            horizontal_total_width: to_usize(h.total()),
            horizontal_blank_front_porch: to_usize(h.before_active()),
            vertical_active_height: usize::from(v.active),
            vertical_total_height: to_usize(v.total()),
            vertical_blank_front_porch: to_usize(v.before_active()),
            hsync_width: usize::from(h.sync),
            vsync_width: usize::from(v.sync),
            hsync_position: 0,
        })
        .with_vsync_idle_level(Level::High)
        .with_hsync_idle_level(Level::High)
        .with_de_idle_level(Level::Low)
        .with_disable_black_region(false)
}
```

Two details need care. esp-hal's `FrameTiming` calls the blank part before the active
area the "front porch", where a datasheet calls it sync plus back porch, so
`before_active` does that sum in one place. And `enable_2byte_mode` sends each pixel as
one 16-bit word on all sixteen lines, rather than as two bytes on eight.

The driver itself is built with one `with_` call per pin:

```rust
/// Sets up the board's I²C bus and LCD_CAM in DPI mode on the board's pins.
pub fn lcd4b(parts: Lcd4bParts) -> Result<Lcd4b, Error> {
    let i2c = I2c::new(
        parts.i2c,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .map_err(|_| Error::Config)?
    .with_sda(parts.sda)
    .with_scl(parts.scl)
    .into_async();
    let lcd_cam = LcdCam::new(parts.lcd_cam);
    let (b0, b1, b2, b3, b4) = parts.blue;
    let (g0, g1, g2, g3, g4, g5) = parts.green;
    let (r0, r1, r2, r3, r4) = parts.red;
    let dpi = Dpi::new(lcd_cam.lcd, parts.dma, dpi_config(&TIMING))
        .map_err(|_| Error::Config)?
        .with_pclk(parts.pclk)
        .with_hsync(parts.hsync)
        .with_vsync(parts.vsync)
        .with_de(parts.de)
        .with_data0(b0)
        .with_data1(b1)
        .with_data2(b2)
        .with_data3(b3)
        .with_data4(b4)
        .with_data5(g0)
        .with_data6(g1)
        .with_data7(g2)
        .with_data8(g3)
        .with_data9(g4)
        .with_data10(g5)
        .with_data11(r0)
        .with_data12(r1)
        .with_data13(r2)
        .with_data14(r3)
        .with_data15(r4);
    Ok(Lcd4b { i2c, dpi })
}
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
/// A ring of DMA descriptors: the last points back to the first, so the DMA never
/// runs out of pixels and LCD_CAM, told to go on to the next frame, never stops.
pub struct Circular {
    descriptors: &'static mut [DmaDescriptor],
    in_psram: bool,
    /// The largest burst every piece's start is aligned to.
    burst_align: Option<BurstSize>,
}

impl Circular {
    /// Links the descriptors over `pieces`, in order and round to the first. Each
    /// piece is a pointer, a length and whether it ends with an EOF, which raises
    /// the DMA's EOF interrupt once the piece has gone out. The pieces must stay put
    /// for as long as the DMA runs.
    fn new(
        descriptors: &'static mut [DmaDescriptor],
        pieces: impl Iterator<Item = (*mut u8, usize, bool)>,
        in_psram: bool,
    ) -> Result<Self, Error> {
        let mut used = 0;
        let mut align = u32::MAX;
        for (descriptor, (buffer, len, eof)) in descriptors.iter_mut().zip(pieces) {
            align = align.min(buffer.addr().trailing_zeros());
            descriptor.buffer = buffer;
            descriptor.set_size(len);
            descriptor.set_length(len);
            descriptor.set_suc_eof(eof);
            descriptor.set_owner(Owner::Dma);
            used += 1;
        }
        let ring = descriptors.get_mut(..used).ok_or(Error::Config)?;
        let first: *mut DmaDescriptor = ring.as_mut_ptr();
        for (index, descriptor) in ring.iter_mut().enumerate() {
            let next = (index + 1) % used;
            // SAFETY: `next` is an index into `ring`, which `first` starts.
            descriptor.next = unsafe { first.add(next) };
        }
        Ok(Self {
            descriptors: ring,
            in_psram,
            burst_align: burst_for(align),
        })
    }

    /// The addresses of the descriptors that end with an EOF, in order: what the
    /// DMA's `OUT_EOF_DES_ADDR` register holds after each.
    fn eof_addresses(&self) -> impl Iterator<Item = u32> + '_ {
        self.descriptors
            .iter()
            .filter(|descriptor| descriptor.flags.suc_eof())
            .map(|descriptor| core::ptr::from_ref(descriptor).addr())
            .filter_map(|address| u32::try_from(address).ok())
    }
}

/// The largest burst that an address with `zeros` trailing zero bits is aligned to.
fn burst_for(zeros: u32) -> Option<BurstSize> {
    match zeros {
        6.. => Some(BurstSize::Size64),
        5 => Some(BurstSize::Size32),
        4 => Some(BurstSize::Size16),
        3 => Some(BurstSize::Size8),
        2 => Some(BurstSize::Size4),
        _ => None,
    }
}

// SAFETY: the descriptors form a ring over memory that lives for the whole program,
// in internal RAM or (with `in_psram`) in PSRAM, in pieces the burst size divides.
// The DMA never writes them back (`auto_write_back` is off) and never checks their
// owner bits, so `prepare` can hand out the same ring again.
unsafe impl DmaTxBuffer for Circular {
    type View = Self;
    type Final = Self;

    fn prepare(&mut self) -> Preparation {
        Preparation {
            start: self.descriptors.as_mut_ptr(),
            accesses_psram: self.in_psram,
            burst_align: self.burst_align,
            check_owner: Some(false),
            auto_write_back: false,
        }
    }

    fn into_view(self) -> Self {
        self
    }

    fn from_view(view: Self) -> Self {
        view
    }
}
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
// The framebuffer is 450 KiB: PSRAM, from esp-alloc's DMA-compatible
// allocator, which aligns it for the DMA's bursts. It lives for the whole
// program, so the vector is leaked into a `&'static mut [u8]`.
let psram = Psram::new(peripherals.PSRAM, PsramConfig::default());
esp_alloc::psram_allocator!(&psram);
let mut frame: Vec<u8, _> =
    Vec::with_capacity_in(FRAME_BYTES, DmaCompatibleExternalMemory);
frame.resize(FRAME_BYTES, 0);
let frame = frame.leak();
println!("framebuffer: {} bytes at {:p}", frame.len(), frame.as_ptr());

let size = Size::new(u32::from(rgb::WIDTH), u32::from(rgb::HEIGHT));
let mut target = Framebuffer::packed(size, ByteOrder::Little, &mut *frame)
    .expect("the frame fits the buffer");
let Ok(()) = TestPattern.draw(&mut target);
```

Chapter 8 introduced `psram_allocator!` and the allocators of `allocator-api2`;
`DmaCompatibleExternalMemory` aligns the frame to 64 bytes, the cache line, as the DMA
needs. `Vec::leak` turns the vector into a `&'static mut [u8]`, since the frame lives
as long as the program. The frame is then wrapped in a `Framebuffer`, little-endian for
LCD_CAM, and a test pattern is drawn into it:

```rust
/// Eight color bars over the top two thirds, a gray ramp under them, and a one-pixel
/// white frame round the edge. Swapped bytes turn the bars into other colors, a wrong
/// stride slants them, and a missing edge of the frame shows lines lost at a border.
pub struct TestPattern;

impl TestPattern {
    pub const BARS: [Rgb565; 8] = [
        Rgb565::WHITE,
        Rgb565::YELLOW,
        Rgb565::CYAN,
        Rgb565::GREEN,
        Rgb565::MAGENTA,
        Rgb565::RED,
        Rgb565::BLUE,
        Rgb565::BLACK,
    ];

    /// The gray `step` of 32 steps from black to white.
    pub fn gray(step: u8) -> Rgb565 {
        let step = step.min(31);
        Rgb565::new(step, step * 2 + step / 16, step)
    }
}

impl Drawable for TestPattern {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let size = target.bounding_box().size;
        let bars_height = size.height * 2 / 3;
        let bar_width = size.width.div_ceil(8);
        for (index, color) in (0_u32..).zip(Self::BARS) {
            let x = i32::try_from(index * bar_width).unwrap_or(i32::MAX);
            let bar =
                Rectangle::new(Point::new(x, 0), Size::new(bar_width, bars_height));
            target.fill_solid(&bar, color)?;
        }
        let step_width = size.width.div_ceil(32);
        let ramp_top = i32::try_from(bars_height).unwrap_or(i32::MAX);
        for step in 0_u8..32 {
            let x = i32::try_from(u32::from(step) * step_width).unwrap_or(i32::MAX);
            let area = Rectangle::new(
                Point::new(x, ramp_top),
                Size::new(step_width, size.height - bars_height),
            );
            target.fill_solid(&area, Self::gray(step))?;
        }
        Rectangle::new(Point::zero(), size)
            .into_styled(PrimitiveStyle::with_stroke(Rgb565::WHITE, 1))
            .draw(target)
    }
}
```

The pattern is built to fail visibly. Swapped bytes turn the bars into other colors,
swapped red and blue data lines exchange the red and blue bars, a wrong stride slants
every edge, and a missing row at the top or the bottom takes the white edge with it.

Starting the scanout is where the cache comes in:

```rust
/// Frames counted by the direct scanout's interrupt.
static DIRECT_FRAMES: Mutex<RefCell<FrameClock>> =
    Mutex::new(RefCell::new(FrameClock::new()));

/// The DMA has sent a whole frame: count it.
#[esp_hal::handler(priority = Priority::Priority2)]
fn frame_sent() {
    take_eof();
    let now = Instant::now().as_micros();
    critical_section::with(|cs| DIRECT_FRAMES.borrow_ref_mut(cs).tick(now));
}

/// The panel scanning a framebuffer in PSRAM, with no work for the CPU.
pub struct Direct {
    _running: Running,
}

impl Direct {
    /// Starts LCD_CAM on a ring over `frame`. The CPU wrote the frame through its
    /// data cache, and the DMA reads PSRAM itself: the frame's cache lines go back
    /// to PSRAM first, or the panel shows what PSRAM held before.
    pub fn start(
        mut dpi: Dpi<'static, Blocking>,
        descriptors: &'static mut [DmaDescriptor; FRAME_DESCRIPTORS],
        frame: &'static mut [u8],
    ) -> Result<Self, Error> {
        let frame = frame.get_mut(..FRAME_BYTES).ok_or(Error::Config)?;
        // Checks that the frame is where and how the DMA can read it, too.
        let mut aligned = DmaAlignedMut::new(frame)?;
        aligned.writeback();
        let base = aligned.into_inner().as_mut_ptr();
        let pieces = (0..FRAME_BYTES).step_by(PSRAM_PIECE).map(|offset| {
            let len = PSRAM_PIECE.min(FRAME_BYTES - offset);
            // SAFETY: `offset` is inside the frame, and so is `offset + len`.
            let start = unsafe { base.add(offset) };
            (start, len, offset + len == FRAME_BYTES)
        });
        let ring = Circular::new(descriptors, pieces, true)?;
        // PSRAM gives its best in 64-byte bursts, which every piece holds whole.
        dpi.apply_dma_config(
            &DmaConfig::default().with_external_burst(DmaExternalBurst::Size64),
        )
        .map_err(|_| Error::Config)?;
        listen_for_eof(frame_sent);
        let running = dpi.send(true, ring).map_err(|(error, _, _)| error)?;
        Ok(Self { _running: running })
    }

    /// The frames sent so far.
    pub fn frames(&self) -> FrameClock {
        critical_section::with(|cs| *DIRECT_FRAMES.borrow_ref(cs))
    }
}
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
/// Collects the times at which frames finished and reports how many there were, how
/// fast they came and how far apart: the shortest and the longest gap matter as much
/// as the average, since one long gap is a visible stutter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameClock {
    first_us: Option<u64>,
    last_us: Option<u64>,
    frames: u32,
    shortest_us: u64,
    longest_us: u64,
}

impl FrameClock {
    /// A clock that has seen no frame yet.
    pub const fn new() -> Self {
        Self {
            first_us: None,
            last_us: None,
            frames: 0,
            shortest_us: 0,
            longest_us: 0,
        }
    }

    /// A frame finished at `at_us` (microseconds on any clock that only goes forward).
    pub fn tick(&mut self, at_us: u64) {
        if let Some(last) = self.last_us {
            let gap = at_us.saturating_sub(last);
            self.shortest_us = if self.frames == 1 {
                gap
            } else {
                self.shortest_us.min(gap)
            };
            self.longest_us = self.longest_us.max(gap);
        } else {
            self.first_us = Some(at_us);
        }
        self.last_us = Some(at_us);
        self.frames += 1;
    }

    /// Frames seen.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Frames a second over the gaps seen, or `None` before two frames.
    pub fn rate(&self) -> Option<Millihertz> {
        let span = self.last_us?.checked_sub(self.first_us?)?;
        let gaps = u64::from(self.frames.checked_sub(1)?);
        let millihertz = gaps.checked_mul(1_000_000_000)?.checked_div(span)?;
        u32::try_from(millihertz).ok().map(Millihertz)
    }

    /// The shortest and the longest gap between two frames, in microseconds.
    pub fn gaps_us(&self) -> Option<(u64, u64)> {
        (self.frames >= 2).then_some((self.shortest_us, self.longest_us))
    }
}

impl fmt::Display for FrameClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} frames", self.frames)?;
        if let (Some(rate), Some((shortest, longest))) = (self.rate(), self.gaps_us()) {
            write!(f, ", {rate}, {shortest} to {longest} us apart")?;
        }
        Ok(())
    }
}
```

It reports the average rate and the shortest and longest gap between frames, because
one long gap is a visible stutter that an average hides. The program then waits a
second, with the CPU doing nothing at all:

```rust
let direct =
    Direct::start(display.dpi, DESCRIPTORS.take(), frame).expect("LCD_CAM starts");
println!(
    "scanout: started, {} expected",
    RgbTiming::WAVESHARE_LCD4B.refresh()
);
Timer::after(Duration::from_secs(1)).await;
println!("scanout: {}", direct.frames());
```

```text
ch14_rgb_direct: on the esp32s3
panel: 35 commands through the expander in 434 ms
framebuffer: 460800 bytes at 0x3c030000
scanout: started, 60.331 Hz expected
scanout: 60 frames, 60.243 Hz, 16588 to 16608 us apart
ch14_rgb_direct: done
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
/// How the frame is cut for the bounce blocks: `blocks` blocks of `lines` lines each.
/// The frame's segments, `lines` lines each, take turns in the blocks: segment 0 in
/// block 0, segment 1 in block 1, and so on round the circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounce {
    pub lines: u16,
    pub blocks: u8,
}

impl Bounce {
    /// The most blocks a plan keeps track of.
    pub const MAX_BLOCKS: u8 = 4;

    /// The bytes one block takes, for rows of `line_bytes` bytes. A `const fn`, to
    /// size the static blocks, where `usize::from` cannot be called: `as` widens the
    /// `u16` instead, and loses nothing.
    pub const fn block_bytes(&self, line_bytes: usize) -> usize {
        self.lines as usize * line_bytes
    }

    /// How many segments a frame of `height` lines has, if the blocks divide it
    /// evenly: the circle of blocks must start again exactly where a frame starts.
    pub fn segments(&self, height: u16) -> Option<u16> {
        let segments = height.checked_div(self.lines)?;
        let fits = (1..=Self::MAX_BLOCKS).contains(&self.blocks)
            && height.is_multiple_of(self.lines)
            && segments.is_multiple_of(u16::from(self.blocks));
        fits.then_some(segments)
    }

    /// How long a refill may take: from the moment the DMA finishes a block until it
    /// comes back to it, it reads every other block, one line per line time.
    pub fn deadline_ns(&self, timing: &RgbTiming) -> u64 {
        let others = u64::from(self.blocks).saturating_sub(1);
        u64::from(self.lines) * others * timing.line_ns()
    }
}
```

`segments` refuses a layout whose blocks do not divide the frame evenly, because the
ring of blocks must start again exactly where a frame starts. `deadline_ns` is the
budget: from the moment the DMA finishes a block until it comes back to it, it reads
every other block, so with two blocks of sixteen lines the CPU has sixteen line times,
520 µs, to refill one. More blocks or more lines give more time and take more RAM.

The bookkeeping, which segment goes into which block next, is easy to get wrong and
easy to test on the host, so it is a type of its own:

```rust
/// What to do now that the DMA has finished with a block: copy `segment` into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refill {
    pub block: u8,
    pub segment: u16,
    /// `segment` is the first of a frame: the moment to switch framebuffers.
    pub frame_start: bool,
    /// Blocks finished since the last call that this one never heard of: each
    /// shows its old lines once more, a tear `lines` lines high.
    pub missed: u8,
}

/// Keeps track of which segment each block holds, so the blocks stay in step with
/// the frame the panel scans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefillPlan {
    blocks: u8,
    segments: u16,
    holding: [u16; Bounce::MAX_BLOCKS as usize],
    next_done: u8,
}

impl RefillPlan {
    /// A plan for a frame of `height` lines, or `None` if `bounce` does not divide
    /// it evenly.
    pub fn new(bounce: Bounce, height: u16) -> Option<Self> {
        let segments = bounce.segments(height)?;
        Some(Self {
            blocks: bounce.blocks,
            segments,
            holding: [0, 1, 2, 3],
            next_done: 0,
        })
    }

    /// The segments the blocks must hold before the first frame: block `b` holds
    /// segment `b`.
    pub fn first_fill(&self) -> impl Iterator<Item = (u8, u16)> {
        (0..self.blocks).map(|block| (block, u16::from(block)))
    }

    /// The DMA has finished with `block`: the segment to copy into it, or `None` for a
    /// block the plan does not have.
    pub fn done(&mut self, block: u8) -> Option<Refill> {
        if block >= self.blocks {
            return None;
        }
        // Blocks that finished before this one without a call are past saving: the
        // DMA is reading them again. Move them on, so the plan stays in step.
        let mut missed = 0;
        while self.next_done != block {
            self.advance(self.next_done);
            self.next_done = (self.next_done + 1) % self.blocks;
            missed += 1;
        }
        let segment = self.advance(block);
        self.next_done = (block + 1) % self.blocks;
        Some(Refill {
            block,
            segment,
            frame_start: segment == 0,
            missed,
        })
    }

    /// The segment `block` holds next: the one `blocks` places further on.
    fn advance(&mut self, block: u8) -> u16 {
        let slot = &mut self.holding[usize::from(block)];
        *slot = (*slot + u16::from(self.blocks)) % self.segments;
        *slot
    }
}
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
/// Two blocks of sixteen lines: 30 KiB of internal RAM, one refilled every 520 µs.
pub const BOUNCE: Bounce = Bounce {
    lines: 16,
    blocks: 2,
};
pub const BLOCK_BYTES: usize = BOUNCE.block_bytes(LINE_BYTES);
/// Each block in four descriptors of four lines.
const PIECES_PER_BLOCK: usize = 4;
pub const BOUNCE_DESCRIPTORS: usize = 2 * PIECES_PER_BLOCK;

/// A bounce block, word-aligned as the DMA needs in internal RAM.
#[repr(C, align(4))]
pub struct Block(pub [u8; BLOCK_BYTES]);
```

```rust
/// Eight descriptors, four a block, and the two blocks: 30 KiB of internal RAM.
static DESCRIPTORS: ConstStaticCell<[DmaDescriptor; BOUNCE_DESCRIPTORS]> =
    ConstStaticCell::new([DmaDescriptor::EMPTY; BOUNCE_DESCRIPTORS]);
static BLOCKS: ConstStaticCell<[Block; 2]> =
    ConstStaticCell::new([Block([0; BLOCK_BYTES]), Block([0; BLOCK_BYTES])]);
```

`#[repr(C, align(4))]` gives each block the word alignment the DMA needs in internal
RAM. Chapter 8's `ConstStaticCell` hands out `&'static mut` references to them, once.

### The refill interrupt

Everything the interrupt needs sits in one struct, in a `Mutex<RefCell<Option<…>>>`:

```rust
/// Everything the EOF interrupt works with. It lives in a `Mutex<RefCell<..>>`, as
/// in Chapter 4: the interrupt and the program each take it inside a critical
/// section.
struct Shared {
    plan: RefillPlan,
    /// The blocks the DMA reads, as the CPU sees them.
    blocks: [&'static mut [u8]; 2],
    /// The address of each block's last descriptor.
    eof: [u32; 2],
    /// The framebuffer on the panel, the one waiting to go on it, and the one it
    /// replaced, waiting to be taken back.
    front: &'static mut [u8],
    pending: Option<&'static mut [u8]>,
    retired: Option<&'static mut [u8]>,
    stats: ScanoutStats,
}

static SHARED: Mutex<RefCell<Option<Shared>>> = Mutex::new(RefCell::new(None));
/// Raised when a pending framebuffer has gone on the panel.
static SWAPPED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
```

`front` is the framebuffer on the panel. `pending` is one the program wants on the
panel next, and `retired` the one it replaced. Those three fields are double
buffering. The interrupt does the rest:

```rust
/// The DMA has finished with a block: copy the next lines into it.
#[esp_hal::handler(priority = Priority::Priority3)]
fn block_sent() {
    let finished = take_eof();
    critical_section::with(|cs| {
        if let Some(shared) = SHARED.borrow_ref_mut(cs).as_mut() {
            shared.block_sent(finished);
        }
    });
}

impl Shared {
    fn block_sent(&mut self, finished: u32) {
        let Some(block) = self.eof.iter().position(|&address| address == finished)
        else {
            return;
        };
        let Some(refill) = u8::try_from(block).ok().and_then(|b| self.plan.done(b))
        else {
            return;
        };
        if refill.frame_start {
            self.stats.frames.tick(Instant::now().as_micros());
            if let Some(next) = self.pending.take() {
                self.retired = Some(core::mem::replace(&mut self.front, next));
                self.stats.swaps += 1;
                SWAPPED.signal(());
            }
        }
        self.stats.missed += u32::from(refill.missed);
        let start = usize::from(refill.segment) * BLOCK_BYTES;
        let lines = self.front.get(start..start + BLOCK_BYTES);
        if let (Some(lines), Some(target)) = (lines, self.blocks.get_mut(block)) {
            target.copy_from_slice(lines);
            self.stats.refills += 1;
        }
    }
}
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
/// The panel scanning through bounce blocks, from a framebuffer that
/// [`Scanout::present`] can swap for another at a frame's start.
pub struct Scanout {
    _running: Running,
}

impl Scanout {
    /// Fills the blocks with the frame's first lines, links them into a ring and
    /// starts LCD_CAM on it, with the EOF interrupt refilling the blocks.
    pub fn start(
        dpi: Dpi<'static, Blocking>,
        descriptors: &'static mut [DmaDescriptor; BOUNCE_DESCRIPTORS],
        blocks: &'static mut [Block; 2],
        front: &'static mut [u8],
    ) -> Result<Self, Error> {
        let plan = RefillPlan::new(BOUNCE, HEIGHT).ok_or(Error::Config)?;
        let [first, second] = blocks;
        let mut blocks = [first.0.as_mut_slice(), second.0.as_mut_slice()];
        for (block, segment) in plan.first_fill() {
            let start = usize::from(segment) * BLOCK_BYTES;
            let lines = front.get(start..start + BLOCK_BYTES).ok_or(Error::Config)?;
            blocks[usize::from(block)].copy_from_slice(lines);
        }
        let piece = BLOCK_BYTES / PIECES_PER_BLOCK;
        let starts = blocks.each_mut().map(|block| block.as_mut_ptr());
        let pieces = (0..BOUNCE_DESCRIPTORS).map(|index| {
            let (block, part) = (index / PIECES_PER_BLOCK, index % PIECES_PER_BLOCK);
            // SAFETY: `part * piece` is inside the block.
            let start = unsafe { starts[block].add(part * piece) };
            (start, piece, part == PIECES_PER_BLOCK - 1)
        });
        let ring = Circular::new(descriptors, pieces, false)?;
        let mut eof = [0; 2];
        for (slot, address) in eof.iter_mut().zip(ring.eof_addresses()) {
            *slot = address;
        }
        critical_section::with(|cs| {
            SHARED.replace(
                cs,
                Some(Shared {
                    plan,
                    blocks,
                    eof,
                    front,
                    pending: None,
                    retired: None,
                    stats: ScanoutStats::default(),
                }),
            )
        });
        listen_for_eof(block_sent);
        let running = dpi.send(true, ring).map_err(|(error, _, _)| error)?;
        Ok(Self { _running: running })
    }

    /// Puts `frame` on the panel at the next frame's start, and gives back the
    /// framebuffer it replaced, which nothing reads any more.
    pub async fn present(&self, frame: &'static mut [u8]) -> &'static mut [u8] {
        SWAPPED.reset();
        // `SHARED` is never `None` here: `start` fills it before a `Scanout` exists,
        // and nothing empties it.
        critical_section::with(|cs| {
            if let Some(shared) = SHARED.borrow_ref_mut(cs).as_mut() {
                shared.pending = Some(frame);
            }
        });
        loop {
            SWAPPED.wait().await;
            let retired = critical_section::with(|cs| {
                SHARED
                    .borrow_ref_mut(cs)
                    .as_mut()
                    .and_then(|shared| shared.retired.take())
            });
            if let Some(retired) = retired {
                return retired;
            }
        }
    }

    /// What the scanout has counted so far.
    pub fn stats(&self) -> ScanoutStats {
        critical_section::with(|cs| {
            SHARED
                .borrow_ref(cs)
                .as_ref()
                .map(|shared| shared.stats)
                .unwrap_or_default()
        })
    }
}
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
/// Chapter 11's title and tiles in the middle of a whole panel, drawn from scratch:
/// what a double-buffered display draws into its back buffer each time.
pub struct LabScreen {
    pub values: Values,
}

impl Drawable for LabScreen {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        target.clear(palette::BACKGROUND)?;
        let Some(layout) = Layout::new(target.bounding_box().size) else {
            return Ok(());
        };
        Title.draw(&mut target.translated(layout.title().top_left))?;
        for tile in Tile::ALL {
            let view = TileView {
                tile,
                values: self.values,
            };
            view.draw(&mut target.translated(layout.tile(tile).top_left))?;
        }
        Ok(())
    }
}
```

The program wakes the panel (the next section), allocates two framebuffers in PSRAM,
and starts the scanout on the first:

```rust
let mut sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
let mut average = MovingAverage::<4>::new();
let mut threshold =
    Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
let mut values = Values {
    reading: Reading {
        at_ms: 0,
        value: sensor.read(0),
    },
    highest: Temperature::from_centi(i32::MIN),
    alarm: false,
};

let front = framebuffer();
draw(front, values);
let scanout = Scanout::start(display.dpi, DESCRIPTORS.take(), BLOCKS.take(), front)
    .expect("LCD_CAM starts");
let deadline_us = BOUNCE.deadline_ns(&RgbTiming::WAVESHARE_LCD4B) / 1000;
println!(
    "scanout: {} blocks of {} lines, {deadline_us} us to refill each",
    BOUNCE.blocks, BOUNCE.lines
);
```

These framebuffers come from `ExternalMemory`, not the DMA-compatible allocator: the
DMA never reads them, so any PSRAM will do. Then, ten times a second, it samples
Chapter 6's simulated heater, draws the whole screen into the back buffer, and presents
it:

```rust
let mut back = framebuffer();
let mut longest_draw_us = 0;
let mut presented = 0_u32;
let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
let deadline = Instant::now() + RUN_TIME;
while Instant::now() < deadline {
    ticker.next().await;
    let at_ms = values.reading.at_ms + PERIOD_MS;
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
    values = Values {
        reading,
        highest: values.highest.max(value),
        alarm: threshold.is_raised(),
    };

    // The back buffer holds the screen from two presents ago: draw all of it.
    let started = Instant::now();
    draw(back, values);
    longest_draw_us = longest_draw_us.max(started.elapsed().as_micros());
    back = scanout.present(back).await;
    presented += 1;
}
```

```text
ch14_rgb_panel: on the esp32s3
panel: 35 commands through the expander
scanout: 2 blocks of 16 lines, 520 us to refill each
sampler: alarm raised at 28.12 °C (sampled at 3400 ms)
scanout: 272 frames, 60.245 Hz, 16581 to 16603 us apart
scanout: 8159 refills, 0 blocks missed, 45 swaps
display: 45 screens drawn, the longest in 8578 us
display: showing 29.86 °C (sampled at 4500 ms), alarm true
ch14_rgb_panel: done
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
/// A TCA9554: eight I/O pins behind four registers on I²C. It remembers what it last
/// wrote to the output register, so one pin can change without touching the others.
pub struct Tca9554<I> {
    i2c: I,
    address: u8,
    outputs: u8,
}

impl<I: I2c> Tca9554<I> {
    const OUTPUT: u8 = 1;
    const CONFIG: u8 = 3;

    /// Sets the output register to `outputs`, then makes the pins in `output_pins`
    /// outputs (a 0 bit in the configuration register) and leaves the rest inputs.
    /// The order matters: a pin becomes an output already at its first level.
    pub async fn new(
        mut i2c: I,
        address: u8,
        output_pins: u8,
        outputs: u8,
    ) -> Result<Self, I::Error> {
        i2c.write(address, &[Self::OUTPUT, outputs]).await?;
        i2c.write(address, &[Self::CONFIG, !output_pins]).await?;
        Ok(Self {
            i2c,
            address,
            outputs,
        })
    }

    /// Drives the output pins to `outputs`, one I²C write.
    pub async fn set(&mut self, outputs: u8) -> Result<(), I::Error> {
        self.i2c
            .write(self.address, &[Self::OUTPUT, outputs])
            .await?;
        self.outputs = outputs;
        Ok(())
    }

    /// What the output register holds.
    pub fn outputs(&self) -> u8 {
        self.outputs
    }

    /// Gives the bus back.
    pub fn release(self) -> I {
        self.i2c
    }
}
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
/// One command for a panel controller: an opcode, its parameters, and how long the
/// controller needs before the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub op: u8,
    pub params: &'static [u8],
    pub delay_ms: u16,
}

impl Command {
    const fn new(op: u8, params: &'static [u8]) -> Self {
        Self {
            op,
            params,
            delay_ms: 0,
        }
    }

    const fn then_wait(self, delay_ms: u16) -> Self {
        Self { delay_ms, ..self }
    }

    /// The command as 9-bit words: a first bit that is 0 for the opcode and 1 for
    /// each parameter, then the byte.
    pub fn words(&self) -> impl Iterator<Item = u16> + '_ {
        let op = core::iter::once(u16::from(self.op));
        op.chain(self.params.iter().map(|&byte| 0x100 | u16::from(byte)))
    }
}
```

Sending one over the expander is a loop over the words' bits:

```rust
/// A 9-bit SPI bit-banged on three expander pins, as masks of the output register:
/// chip select (active low), clock (the panel samples on its rising edge) and data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreeWire {
    pub cs: u8,
    pub clk: u8,
    pub mosi: u8,
}

impl ThreeWire {
    /// EXIO0 is CS, EXIO1 is MOSI and EXIO2 is CLK on the ESP32-S3-Touch-LCD-4B.
    pub const LCD4B: Self = Self {
        cs: 1 << 0,
        mosi: 1 << 1,
        clk: 1 << 2,
    };

    /// All three pins: the expander pins to make outputs.
    pub const fn pins(&self) -> u8 {
        self.cs | self.clk | self.mosi
    }

    /// Sends `command`: chip select low, each word's nine bits most significant first,
    /// each bit set up with the clock low and taken on the clock's rise, then chip
    /// select high. Two I²C writes a bit: 307 writes for one of the 17-word gamma
    /// commands, chip select included.
    pub async fn send<I: I2c>(
        &self,
        expander: &mut Tca9554<I>,
        command: &Command,
    ) -> Result<(), I::Error> {
        let idle = expander.outputs() & !self.pins();
        for word in command.words() {
            for bit in (0..9).rev() {
                let data = if word >> bit & 1 == 1 { self.mosi } else { 0 };
                expander.set(idle | data).await?;
                expander.set(idle | data | self.clk).await?;
            }
        }
        expander.set(idle | self.cs).await
    }
}
```

Each bit is two writes: data with the clock low, then the same with the clock high,
which is when the panel samples it. Chip select stays low through the command and goes
high after it. The firmware the book read on this board used three writes a bit; two
are enough, since the panel only needs the data stable at the rising edge.

The sequence itself is data, a slice of `Command`s:

```rust
/// The ST7701S's init sequence on this board, as a firmware that runs on it sends it
/// (read back from its run in esp32sim). Most of it is the panel maker's tuning:
/// voltages, gamma curves and gate timing, in register banks that 0xFF selects.
/// The commands a datasheet explains are sleep out (0x11), memory access (0x36),
/// pixel format (0x3A), inversion on (0x21) and display on (0x29).
pub const ST7701S_INIT: &[Command] = &[
    Command::new(0x11, &[]).then_wait(120),
    Command::new(0xff, &[0x77, 0x01, 0x00, 0x00, 0x10]),
    Command::new(0xc0, &[0x3b, 0x00]),
    Command::new(0xc1, &[0x0d, 0x02]),
    Command::new(0xc2, &[0x21, 0x08]),
    Command::new(0xcd, &[0x08]),
    Command::new(
        0xb0,
        &[
            0x00, 0x11, 0x18, 0x0e, 0x11, 0x06, 0x07, 0x08, 0x07, 0x22, 0x04, 0x12,
            0x0f, 0xaa, 0x31, 0x18,
        ],
    ),
    Command::new(
        0xb1,
        &[
            0x00, 0x11, 0x19, 0x0e, 0x12, 0x07, 0x08, 0x08, 0x08, 0x22, 0x04, 0x11,
            0x11, 0xa9, 0x32, 0x18,
        ],
    ),
    Command::new(0xff, &[0x77, 0x01, 0x00, 0x00, 0x11]),
    Command::new(0xb0, &[0x60]),
    Command::new(0xb1, &[0x30]),
    Command::new(0xb2, &[0x87]),
    Command::new(0xb3, &[0x80]),
    Command::new(0xb5, &[0x49]),
    Command::new(0xb7, &[0x85]),
    Command::new(0xb8, &[0x21]),
    Command::new(0xc1, &[0x78]),
    Command::new(0xc2, &[0x78]),
    Command::new(0xe0, &[0x00, 0x1b, 0x02]),
    Command::new(
        0xe1,
        &[
            0x08, 0xa0, 0x00, 0x00, 0x07, 0xa0, 0x00, 0x00, 0x00, 0x44, 0x44,
        ],
    ),
    Command::new(
        0xe2,
        &[
            0x11, 0x11, 0x44, 0x44, 0xed, 0xa0, 0x00, 0x00, 0xec, 0xa0, 0x00, 0x00,
        ],
    ),
    Command::new(0xe3, &[0x00, 0x00, 0x11, 0x11]),
    Command::new(0xe4, &[0x44, 0x44]),
    Command::new(
        0xe5,
        &[
            0x0a, 0xe9, 0xd8, 0xa0, 0x0c, 0xeb, 0xd8, 0xa0, 0x0e, 0xed, 0xd8, 0xa0,
            0x10, 0xef, 0xd8, 0xa0,
        ],
    ),
    Command::new(0xe6, &[0x00, 0x00, 0x11, 0x11]),
    Command::new(0xe7, &[0x44, 0x44]),
    Command::new(
        0xe8,
        &[
            0x09, 0xe8, 0xd8, 0xa0, 0x0b, 0xea, 0xd8, 0xa0, 0x0d, 0xec, 0xd8, 0xa0,
            0x0f, 0xee, 0xd8, 0xa0,
        ],
    ),
    Command::new(0xeb, &[0x02, 0x00, 0xe4, 0xe4, 0x88, 0x00, 0x40]),
    Command::new(0xec, &[0x3c, 0x00]),
    Command::new(
        0xed,
        &[
            0xab, 0x89, 0x76, 0x54, 0x02, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x20,
            0x45, 0x67, 0x98, 0xba,
        ],
    ),
    Command::new(0xff, &[0x77, 0x01, 0x00, 0x00, 0x00]),
    Command::new(0x36, &[0x00]),
    Command::new(0x3a, &[0x66]),
    Command::new(0x21, &[]),
    Command::new(0x29, &[]).then_wait(20),
];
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
/// Sends the ST7701S its init sequence over the 9-bit SPI on the TCA9554's EXIO0 to
/// EXIO2, and gives the I²C bus back (the touch controller is on it too). Returns
/// how many commands went out.
pub async fn panel_on(
    i2c: I2c<'static, Async>,
) -> Result<(I2c<'static, Async>, usize), Error> {
    let wires = ThreeWire::LCD4B;
    // Every expander pin high: chip select inactive; then the three made outputs.
    let mut expander = Tca9554::new(i2c, EXPANDER, wires.pins(), 0xff).await?;
    for command in ST7701S_INIT {
        wires.send(&mut expander, command).await?;
        if command.delay_ms > 0 {
            Timer::after(Duration::from_millis(u64::from(command.delay_ms))).await;
        }
    }
    Ok((expander.release(), ST7701S_INIT.len()))
}
```

```rust
let display = rgb::lcd4b(lcd4b_parts!(peripherals)).expect("the board's display");
let started = Instant::now();
let (_i2c, commands) = rgb::panel_on(display.i2c).await.expect("the panel wakes");
println!(
    "panel: {commands} commands through the expander in {} ms",
    started.elapsed().as_millis()
);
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
/// The first byte of every transaction: a register access on one line, or pixels
/// on four.
const WRITE_REGISTER: u8 = 0x02;
const WRITE_PIXELS: u8 = 0x32;

/// MIPI DCS commands.
const SLEEP_OUT: u8 = 0x11;
const TEARING_ON: u8 = 0x35;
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

### Geometry and windows

The two boards use the same controller with different glass. The Mosaico's round panel
is 480 × 480 from the controller's column 0. The 1.8-inch board's is 368 × 448, and its
first visible column is column 16 of the controller's memory. Forget the offset and the
picture lands 16 pixels left, its first columns off the glass. The offset belongs to
the board, not to the driver:

```rust
/// The visible part of the panel's frame memory: `size` pixels, starting
/// `column_offset` columns into the controller's RAM. The CO5300 on Waveshare's
/// 1.8-inch board drives 368 columns of glass from column 16; the Mosaico's from
/// column 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelGeometry {
    pub size: Size,
    pub column_offset: u16,
}

impl PanelGeometry {
    /// The parameters of CASET (columns) and RASET (rows) for `area`: first and last
    /// column, then first and last row, each a big-endian `u16`, with the column
    /// offset added. `None` if `area` is empty or not all on the panel.
    pub fn window(&self, area: &Rectangle) -> Option<([u8; 4], [u8; 4])> {
        if area.intersection(&Rectangle::new(Point::zero(), self.size)) != *area {
            return None;
        }
        let end = area.bottom_right()?;
        let column = |x: i32| u16::try_from(x).ok()?.checked_add(self.column_offset);
        let row = |y: i32| u16::try_from(y).ok();
        let span = |first: u16, last: u16| {
            let [a, b] = first.to_be_bytes();
            let [c, d] = last.to_be_bytes();
            [a, b, c, d]
        };
        Some((
            span(column(area.top_left.x)?, column(end.x)?),
            span(row(area.top_left.y)?, row(end.y)?),
        ))
    }
}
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
/// When a flush may start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Right away: the panel may be scanning the area while it changes.
    Free,
    /// At the tearing signal's next rising edge: the start of the panel's
    /// blanking, when the scan is not in the frame memory.
    Te,
}
```

Waiting for TE has a cost you can predict. If one frame takes a little longer than the
panel's period, drawing and sending included, the next TE pulse has just passed when
the driver is ready, and it waits almost a whole period for the one after. The frame
rate drops from 60 Hz to 30, not to 55. The measurements below show exactly that.

## One driver crate, two chips

Chapter 11 had two drivers and a type alias. This chapter's `Co5300` runs on both
chips, and knows neither a pin nor a chip:

```rust
/// A CO5300 on a quad SPI bus with DMA. The bus and the strip buffer each live in an
/// `Option`: a DMA transfer takes both and gives them back when it ends.
pub struct Co5300 {
    spi: Option<SpiDma<'static, Async>>,
    strip: Option<DmaTxBuf>,
    te: Input<'static>,
    geometry: PanelGeometry,
    pixel_bytes: u64,
}
```

`SpiDma<'static, Async>` is the same type on both chips; only the DMA channel inside it
differs, and esp-hal hides that once the bus is built. The bus and the strip buffer are
`Option`s because a DMA transfer takes both by value and gives them back when it ends,
Chapter 11's buffer-moving pattern. If a transfer were dropped half-way, they would not
come back, and every later call returns `Error::Lost` rather than panicking.

```rust
/// Wakes the panel: sleep out, 16-bit pixels, the tearing signal on, display on,
/// full brightness.
/// The panel must be powered and out of reset; that is the board's business.
pub async fn new(
    spi: SpiDma<'static, Async>,
    te: Input<'static>,
    geometry: PanelGeometry,
    strip: DmaTxBuf,
) -> Result<Self, Error> {
    let mut panel = Self {
        spi: Some(spi),
        strip: Some(strip),
        te,
        geometry,
        pixel_bytes: 0,
    };
    panel.command(SLEEP_OUT, &[]).await?;
    Timer::after(Duration::from_millis(120)).await;
    panel.command(PIXEL_FORMAT, &[0x55]).await?; // 16 bits a pixel
    panel.command(TEARING_ON, &[0x00]).await?; // TE in the vertical blanking
    panel.command(DISPLAY_ON, &[]).await?;
    panel.command(BRIGHTNESS, &[0xff]).await?; // 0 at power-on: dark
    Ok(panel)
}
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
#[cfg(feature = "s3")]
mod amoled_board {
    use super::*;
    use esp_hal::peripherals::{
        DMA_CH0, GPIO4, GPIO5, GPIO6, GPIO7, GPIO11, GPIO12, GPIO13, SPI2,
    };

    /// The Waveshare ESP32-S3-Touch-AMOLED-1.8 V2: 368 × 448 pixels of glass from
    /// column 16 of the CO5300's memory.
    pub const GEOMETRY: PanelGeometry = PanelGeometry {
        size: Size::new(368, 448),
        column_offset: 16,
    };

    /// The pins and peripherals the panel takes on this board. Its reset and supply
    /// come from the board's TCA9554 and AXP2101, which esp32sim does not model.
    pub struct AmoledParts {
        pub spi: SPI2<'static>,
        pub dma: DMA_CH0<'static>,
        pub sclk: GPIO11<'static>,
        pub cs: GPIO12<'static>,
        pub sio0: GPIO4<'static>,
        pub sio1: GPIO5<'static>,
        pub sio2: GPIO6<'static>,
        pub sio3: GPIO7<'static>,
        pub te: GPIO13<'static>,
    }

    /// The panel, ready to draw on.
    pub struct Amoled {
        pub panel: Co5300,
    }

    /// Sets up SPI2 in quad mode with DMA and wakes the panel. Call it once: its
    /// buffers are static.
    pub async fn amoled(parts: AmoledParts) -> Result<Amoled, Error> {
        let spi = Spi::new(parts.spi, spi_config())
            .map_err(|_| Error::Config)?
            .with_sck(parts.sclk)
            .with_cs(parts.cs)
            .with_sio0(parts.sio0)
            .with_sio1(parts.sio1)
            .with_sio2(parts.sio2)
            .with_sio3(parts.sio3)
            .with_dma(parts.dma)
            .with_buffers(
                esp_hal::dma_rx_buffer!(64).map_err(|_| Error::Config)?,
                esp_hal::dma_tx_buffer!(64).map_err(|_| Error::Config)?,
            )
            .into_async();
        let strip = esp_hal::dma_tx_buffer!(STRIP_BYTES).map_err(|_| Error::Config)?;
        let te = Input::new(parts.te, InputConfig::default());
        let panel = Co5300::new(spi, te, GEOMETRY, strip).await?;
        Ok(Amoled { panel })
    }
}
```

On the S31, with the supply and the reset:

```rust
#[cfg(feature = "s31")]
mod amoled_board {
    use super::*;
    use embassy_time::{Duration, Timer};
    use esp_hal::gpio::{Level, Output, OutputConfig};
    use esp_hal::peripherals::{
        DMA_AXI_CH0, GPIO9, GPIO35, GPIO36, GPIO42, GPIO43, GPIO44, GPIO50, GPIO51,
        GPIO60, SPI2,
    };

    /// The ESP-Mosaico: a round 480 × 480 panel, from column 0.
    pub const GEOMETRY: PanelGeometry = PanelGeometry {
        size: Size::new(480, 480),
        column_offset: 0,
    };

    /// The pins and peripherals the panel takes on this board.
    pub struct AmoledParts {
        pub spi: SPI2<'static>,
        pub dma: DMA_AXI_CH0<'static>,
        pub sclk: GPIO42<'static>,
        pub cs: GPIO50<'static>,
        pub sio0: GPIO36<'static>,
        pub sio1: GPIO51<'static>,
        pub sio2: GPIO35<'static>,
        pub sio3: GPIO9<'static>,
        pub te: GPIO43<'static>,
        pub reset: GPIO44<'static>,
        /// The panel's supply, on while the pin is low.
        pub power: GPIO60<'static>,
    }

    /// The panel, ready to draw on, and the two pins that keep it powered and out
    /// of reset for as long as this lives.
    pub struct Amoled {
        pub panel: Co5300,
        _power: Output<'static>,
        _reset: Output<'static>,
    }

    /// Powers the panel, resets it, sets up SPI2 in quad mode with DMA and wakes
    /// the panel. Call it once: its buffers are static.
    pub async fn amoled(parts: AmoledParts) -> Result<Amoled, Error> {
        let power = Output::new(parts.power, Level::Low, OutputConfig::default());
        let mut reset = Output::new(parts.reset, Level::Low, OutputConfig::default());
        Timer::after(Duration::from_millis(10)).await;
        reset.set_high();
        Timer::after(Duration::from_millis(120)).await;

        let spi = Spi::new(parts.spi, spi_config())
            .map_err(|_| Error::Config)?
            .with_sck(parts.sclk)
            .with_cs(parts.cs)
            .with_sio0(parts.sio0)
            .with_sio1(parts.sio1)
            .with_sio2(parts.sio2)
            .with_sio3(parts.sio3)
            .with_dma(parts.dma)
            .with_buffers(
                esp_hal::dma_rx_buffer!(64).map_err(|_| Error::Config)?,
                esp_hal::dma_tx_buffer!(64).map_err(|_| Error::Config)?,
            )
            .into_async();
        let strip = esp_hal::dma_tx_buffer!(STRIP_BYTES).map_err(|_| Error::Config)?;
        let te = Input::new(parts.te, InputConfig::default());
        let panel = Co5300::new(spi, te, GEOMETRY, strip).await?;
        Ok(Amoled {
            panel,
            _power: power,
            _reset: reset,
        })
    }
}
```

The S31's `Amoled` keeps the two `Output`s in private fields. That says what the code
means: these pins hold the panel powered and out of reset for as long as the panel
lives, and nothing else may take them.

The program's only `cfg`s are the two parts literals, since each names its board's pins:

```rust
#[cfg(feature = "s3")]
let parts = AmoledParts {
    spi: peripherals.SPI2,
    dma: peripherals.DMA_CH0,
    sclk: peripherals.GPIO11,
    cs: peripherals.GPIO12,
    sio0: peripherals.GPIO4,
    sio1: peripherals.GPIO5,
    sio2: peripherals.GPIO6,
    sio3: peripherals.GPIO7,
    te: peripherals.GPIO13,
};
#[cfg(feature = "s31")]
let parts = AmoledParts {
    spi: peripherals.SPI2,
    dma: peripherals.DMA_AXI_CH0,
    sclk: peripherals.GPIO42,
    cs: peripherals.GPIO50,
    sio0: peripherals.GPIO36,
    sio1: peripherals.GPIO51,
    sio2: peripherals.GPIO35,
    sio3: peripherals.GPIO9,
    te: peripherals.GPIO43,
    reset: peripherals.GPIO44,
    power: peripherals.GPIO60,
};
let mut amoled = amoled(parts).await.expect("the panel starts");
let panel = &mut amoled.panel;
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
/// Opens a window on `area`, waits for TE if asked, then sends the area strip by
/// strip: `fill` writes each strip's pixels into the DMA buffer and returns how
/// many bytes it wrote. A strip is as many whole rows as fit in the buffer.
async fn write_area<F>(
    &mut self,
    area: Rectangle,
    pace: Pace,
    mut fill: F,
) -> Result<(), Error>
where
    F: FnMut(Rectangle, &mut [u8]) -> Result<usize, Error>,
{
    let (columns, rows) = self.geometry.window(&area).ok_or(Error::Area(area))?;
    let capacity = self.strip.as_ref().ok_or(Error::Lost)?.capacity();
    let row = Framebuffer::row_bytes(area.size);
    let lines = u32::try_from(capacity / row.max(1)).unwrap_or(u32::MAX);
    if lines == 0 {
        return Err(Error::Area(area));
    }
    self.command(COLUMNS, &columns).await?;
    self.command(ROWS, &rows).await?;
    if pace == Pace::Te {
        self.wait_for_te().await;
    }
    for (index, strip) in strips(area, lines).enumerate() {
        let buffer = self.strip.as_mut().ok_or(Error::Lost)?;
        let len = fill(strip, buffer.as_mut_slice())?;
        buffer.set_length(len);
        let command = if index == 0 {
            MEMORY_WRITE
        } else {
            MEMORY_WRITE_CONTINUE
        };
        self.send_strip(command).await?;
    }
    Ok(())
}
```

The strip buffer holds 15,360 bytes, sixteen rows of the widest panel, and a strip is
as many whole rows of the area as fit: 24 rows of a 320-pixel area. `strips` cuts the
area:

```rust
/// `area` cut into strips of at most `lines` rows, top to bottom: each fits a buffer
/// of `lines` rows of the area's width, and they all go into one window.
pub fn strips(area: Rectangle, lines: u32) -> impl Iterator<Item = Rectangle> {
    let lines = lines.max(1);
    let height = area.size.height;
    (0..height.div_ceil(lines)).map(move |index| {
        let top = index * lines;
        let rows = lines.min(height - top);
        Rectangle::new(
            area.top_left + Point::new(0, i32::try_from(top).unwrap_or(i32::MAX)),
            Size::new(area.size.width, rows),
        )
    })
}
```

The first strip goes with RAMWR, the rest with RAMWRC, so all of them land in the
window one after another. `fill` is the part that differs, and there are two.

`flush` draws without a framebuffer. Each strip of the buffer becomes a small
`Framebuffer`, and the scene is drawn into it, translated so that the strip's top row is
row 0:

```rust
/// Draws `scene` over `area` of the panel, with no framebuffer: each strip of
/// the area is drawn into the DMA buffer and sent while the CPU waits for it.
/// `scene` draws in panel coordinates; each strip keeps only its own rows, so
/// the whole scene is drawn once per strip.
pub async fn flush<S>(
    &mut self,
    area: Rectangle,
    scene: &S,
    pace: Pace,
) -> Result<(), Error>
where
    S: Drawable<Color = Rgb565>,
{
    self.write_area(area, pace, |strip, buffer| {
        let mut frame = Framebuffer::packed(strip.size, ByteOrder::Big, buffer)
            .map_err(|_| Error::Area(strip))?;
        let Ok(_) = scene.draw(&mut frame.translated(-strip.top_left));
        Ok(frame.bytes().len())
    })
    .await
}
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
/// Sends a framebuffer that is already drawn, with its top left corner at `at`
/// on the panel: each strip's rows are copied into the DMA buffer, in the
/// panel's byte order.
pub async fn show(
    &mut self,
    at: Point,
    frame: &Framebuffer<'_>,
    pace: Pace,
) -> Result<(), Error> {
    let order = frame.order();
    self.write_area(Rectangle::new(at, frame.size()), pace, |strip, buffer| {
        let rows = frame.rows(strip.translate(-at)).ok_or(Error::Area(strip))?;
        let mut len = 0;
        for row in rows {
            let out = buffer
                .get_mut(len..len + row.len())
                .ok_or(Error::Area(strip))?;
            match order {
                ByteOrder::Big => out.copy_from_slice(row),
                ByteOrder::Little => {
                    let pairs = out.as_chunks_mut::<2>().0.iter_mut();
                    for (pair, &[low, high]) in pairs.zip(row.as_chunks::<2>().0) {
                        *pair = [high, low];
                    }
                }
            }
            len += row.len();
        }
        Ok(len)
    })
    .await
}
```

`Framebuffer::rows` gives the rows of an area as slices, so the copy is one
`copy_from_slice` per row when the framebuffer is already in the panel's byte order, and
a swap per pixel when it is not:

```rust
/// The bytes of `area`, one slice per row, top to bottom: what a partial update
/// sends. `None` if `area` is not all on the frame.
pub fn rows(&self, area: Rectangle) -> Option<impl Iterator<Item = &[u8]>> {
    if area.intersection(&self.bounding_box()) != area || area.is_zero_sized() {
        return None;
    }
    let start = self.offset(area.top_left)?;
    let run = Self::row_bytes(area.size);
    let height = usize::try_from(area.size.height).ok()?;
    Some(
        self.bytes[start..]
            .chunks(self.stride)
            .take(height)
            .map(move |row| &row[..run]),
    )
}
```

`rows` takes the area by value. In Rust 2024, an `impl Trait` return type captures every
lifetime in the signature, so with `&Rectangle` the iterator would borrow the rectangle
too, and the caller's temporary rectangle would not live long enough.

### Putting it together: `ch14_amoled`

The program's gauge is the logic crate's:

```rust
/// A round gauge: a track over 270°, an arc that fills it to `percent`, ticks every
/// tenth, a needle and the value in figures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gauge {
    pub center: Point,
    pub diameter: u16,
    pub percent: u8,
}

impl Gauge {
    const START_DEGREES: f32 = 135.0;
    const SWEEP_DEGREES: f32 = 270.0;
    const TRACK: u16 = 14;

    /// The square the gauge draws in: what a flush sends.
    pub fn area(&self) -> Rectangle {
        let side = u32::from(self.diameter);
        Rectangle::with_center(self.center, Size::new(side, side))
    }

    /// The color for a value: green, amber from 70 %, red from 90 %.
    pub fn color(percent: u8) -> Rgb565 {
        match percent {
            0..70 => palette::OK,
            70..90 => Rgb565::CSS_ORANGE,
            _ => palette::ALARM,
        }
    }

    /// The radius of the middle of the track, where the value's arc runs.
    pub fn track_radius(&self) -> f32 {
        f32::from(self.diameter.saturating_sub(2 * Self::TRACK)) / 2.0
    }

    /// The point at `radius` from the center, at `fraction` of the way round the
    /// gauge (0.0 at the lower left, 1.0 at the lower right).
    pub fn at(&self, fraction: f32, radius: f32) -> Point {
        let degrees = Self::START_DEGREES + Self::SWEEP_DEGREES * fraction;
        let radians = degrees.to_radians();
        let x = libm::roundf(radius * libm::cosf(radians));
        let y = libm::roundf(radius * libm::sinf(radians));
        // Both are within ± the radius, far inside an i32.
        self.center + Point::new(x as i32, y as i32)
    }
}

impl Drawable for Gauge {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let percent = self.percent.min(100);
        let fraction = f32::from(percent) / 100.0;
        target.fill_solid(&self.area(), palette::BACKGROUND)?;

        let track_diameter = self.diameter.saturating_sub(2 * Self::TRACK);
        let start = Self::START_DEGREES.deg();
        let (diameter, width) = (u32::from(track_diameter), u32::from(Self::TRACK));
        Arc::with_center(self.center, diameter, start, Self::SWEEP_DEGREES.deg())
            .into_styled(PrimitiveStyle::with_stroke(palette::TILE, width))
            .draw(target)?;
        if percent > 0 {
            let sweep = (Self::SWEEP_DEGREES * fraction).deg();
            Arc::with_center(self.center, diameter, start, sweep)
                .into_styled(PrimitiveStyle::with_stroke(Self::color(percent), width))
                .draw(target)?;
        }

        let outer = f32::from(track_diameter) / 2.0 - f32::from(Self::TRACK);
        let tick = PrimitiveStyle::with_stroke(palette::LABEL, 2);
        for tenth in 0_u8..=10 {
            let fraction = f32::from(tenth) / 10.0;
            Line::new(self.at(fraction, outer - 12.0), self.at(fraction, outer))
                .into_styled(tick)
                .draw(target)?;
        }
        Line::new(self.center, self.at(fraction, outer - 18.0))
            .into_styled(PrimitiveStyle::with_stroke(palette::TEXT, 5))
            .draw(target)?;
        let hub = PrimitiveStyleBuilder::new()
            .fill_color(palette::TEXT)
            .build();
        Circle::with_center(self.center, 18)
            .into_styled(hub)
            .draw(target)?;

        let mut figures = heapless::String::<8>::new();
        // Up to "100 %": five bytes, which always fit.
        let _ = write!(figures, "{percent} %");
        let below = self.center + Point::new(0, i32::from(self.diameter / 4));
        Text::with_alignment(
            &figures,
            below,
            MonoTextStyle::new(&FONT_10X20, palette::TEXT),
            Alignment::Center,
        )
        .draw(target)?;
        Ok(())
    }
}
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
let background = Rectangle::new(Point::zero(), geometry.size)
    .into_styled(PrimitiveStyle::with_fill(palette::BACKGROUND));
panel
    .flush(panel.area(), &background, Pace::Te)
    .await
    .expect("the panel is cleared");

// The gauge's square, in a framebuffer in PSRAM, in the panel's byte order.
let psram = Psram::new(peripherals.PSRAM, psram_config());
esp_alloc::psram_allocator!(&psram);
let side = geometry.size.width.min(geometry.size.height) - 48;
let square = Size::new_equal(side);
let at =
    panel.area().center() - Point::new_equal(i32::try_from(side / 2).unwrap_or(0));
let bytes = Framebuffer::bytes_for(square, Framebuffer::row_bytes(square));
let mut memory: Vec<u8, _> = Vec::with_capacity_in(bytes, ExternalMemory);
memory.resize(bytes, 0);
let mut frame = Framebuffer::packed(square, ByteOrder::Big, &mut memory)
    .expect("the square fits");
let gauge = |percent| Gauge {
    center: Rectangle::new(Point::zero(), square).center(),
    diameter: u16::try_from(side).unwrap_or(u16::MAX),
    percent,
};

for (pace, name) in [(Pace::Free, "free"), (Pace::Te, "with TE")] {
    let sent = panel.pixel_bytes();
    let mut clock = FrameClock::new();
    for percent in (0..=100).step_by(STEP) {
        let Ok(()) = gauge(percent).draw(&mut frame);
        match panel.show(at, &frame, pace).await {
            Ok(()) => clock.tick(Instant::now().as_micros()),
            Err(error) => println!("gauge: {percent} % not sent: {error}"),
        }
    }
    let bytes = (panel.pixel_bytes() - sent) / u64::from(clock.frames().max(1));
    println!("{name}: {clock}, {bytes} bytes a frame");
}
```

`psram_config` is Chapter 8's: the S3's PSRAM size is read from the chip, and the
Mosaico's 16 MiB are named, because esp32sim's S31 reports less.

```rust
/// The board's PSRAM, as Chapter 8 set it up: the S3's size is read from the chip,
/// the ESP-Mosaico's 16 MiB are named, because esp32sim's S31 reports less.
pub fn psram_config() -> esp_hal::psram::PsramConfig {
    #[cfg(feature = "s3")]
    let size = esp_hal::psram::PsramSize::AutoDetect;
    #[cfg(feature = "s31")]
    let size = esp_hal::psram::PsramSize::Size(16 * 1024 * 1024);
    esp_hal::psram::PsramConfig {
        size,
        ..esp_hal::psram::PsramConfig::default()
    }
}
```

On the S3:

```text
ch14_amoled: on the esp32s3, a 368 × 448 panel from column 16
free: 26 frames, 58.221 Hz, 16801 to 17550 us apart, 204800 bytes a frame
with TE: 26 frames, 30.000 Hz, 33333 to 33334 us apart, 204800 bytes a frame
on a board: 5120 us a frame on four lines at 80 MHz
ch14_amoled: done
```

On the S31:

```text
ch14_amoled: on the esp32s31, a 480 × 480 panel from column 0
free: 26 frames, 46.542 Hz, 21183 to 21811 us apart, 373248 bytes a frame
with TE: 26 frames, 29.999 Hz, 33333 to 33334 us apart, 373248 bytes a frame
on a board: 9332 us a frame on four lines at 80 MHz
ch14_amoled: done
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
println!(
    "on a board: {} us a frame on four lines at 80 MHz",
    wire_time_us(frame.bytes().len(), 80_000_000, 4)
);
```

```rust
/// How long `bytes` of pixels take on `lines` data lines at `clock_hz`, in
/// microseconds, rounded up: the time a real bus needs, which esp32sim's SPI model
/// does not take.
pub fn wire_time_us(bytes: usize, clock_hz: u32, lines: u8) -> u64 {
    let bits = u64::try_from(bytes).unwrap_or(u64::MAX).saturating_mul(8);
    let bits_per_second = u64::from(clock_hz) * u64::from(lines);
    (bits * 1_000_000).div_ceil(bits_per_second)
}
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
#[test]
fn the_rgb_panel_shows_the_test_pattern_in_place() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch14-large-panels", "ch14_rgb_direct")?;
    let mut sim = Sim::boot(&firmware, Board::WaveshareLcd4b)?;
    sim.run_until_console("ch14_rgb_direct: done", Duration::from_secs(5))?;

    let frame = sim.frame()?;
    assert_eq!(size(&frame), Size::new(480, 480));
    // Red where red is drawn: the bytes and the data lines are in the right order.
    for (index, color) in (0..).zip(TestPattern::BARS) {
        assert_eq!(
            pixel(&frame, Point::new(30 + 60 * index, 200)),
            Some(color),
            "bar {index}"
        );
    }
    assert_eq!(
        pixel(&frame, Point::new(7, 400)),
        Some(TestPattern::gray(0))
    );
    assert_eq!(
        pixel(&frame, Point::new(470, 400)),
        Some(TestPattern::gray(31))
    );
    // The white edge on all four sides: no line lost at the top or the bottom.
    for corner in [Point::new(0, 0), Point::new(479, 0), Point::new(0, 479)] {
        assert_eq!(pixel(&frame, corner), Some(Rgb565::WHITE), "{corner:?}");
    }
    assert_eq!(pixel(&frame, Point::new(479, 479)), Some(Rgb565::WHITE));

    golden::check(
        &golden::firmware_file("ch14-large-panels", "ch14_rgb_direct", Chip::S3),
        &sim.program_lines(),
    )?;
    Ok(())
}
```

The double-buffered screen, before and after the alarm:

```rust
#[test]
fn the_double_buffered_screen_turns_the_alarm_tile_red() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch14-large-panels", "ch14_rgb_panel")?;
    let mut sim = Sim::boot(&firmware, Board::WaveshareLcd4b)?;
    sim.run_until_console("scanout: 2 blocks", Duration::from_secs(5))?;
    sim.run_for(Duration::from_secs(1))?;

    let warming = sim.frame()?;
    let layout = Layout::new(size(&warming)).expect("the column fits the panel");
    assert_eq!(
        pixel(&warming, layout.title().top_left + Point::new(5, 5)),
        Some(palette::TITLE)
    );
    assert_eq!(tile_color(&warming, Tile::Alarm), Some(palette::OK));

    sim.run_until_console("sampler: alarm raised", Duration::from_secs(4))?;
    // Drawn into the back buffer, presented, and swapped in at a frame's start:
    // within two sampling periods.
    sim.run_for(Duration::from_millis(200))?;
    let raised = sim.frame()?;
    assert_eq!(tile_color(&raised, Tile::Alarm), Some(palette::ALARM));

    // Stopping and resuming the emulator moves the interrupts by a few
    // microseconds, so the frame gaps differ from the program's golden file: check
    // that no refill came late, and the last screen.
    sim.run_until_console("ch14_rgb_panel: done", Duration::from_secs(3))?;
    let lines = sim.program_lines();
    let refills = lines
        .iter()
        .find(|line| line.ends_with(" swaps"))
        .expect("the scanout's counts");
    assert!(refills.contains(", 0 blocks missed,"), "{refills}");
    assert!(lines.iter().any(|line| line.ends_with("alarm true")));
    Ok(())
}
```

This test cannot check the program's golden file. Stopping the emulator at
`run_until_console` and resuming it moves the interrupts by a few microseconds, so the
frame gaps print differently from an uninterrupted run. It checks the lines that must
not change instead: no block missed, and the alarm on at the end.

The gauge, on both chips, from the same `Gauge` the firmware draws:

```rust
#[test]
fn one_driver_leaves_the_gauge_at_72_percent_on_both_chips() -> Result<(), SimError> {
    for (chip, board) in [
        (Chip::S3, Board::WaveshareAmoled18V2),
        (Chip::S31, Board::Mosaico),
    ] {
        let firmware = Firmware::build(chip, "ch14-large-panels", "ch14_amoled")?;
        let mut sim = Sim::boot(&firmware, board)?;
        sim.run_until_console("ch14_amoled: done", Duration::from_secs(5))?;
        // The last frame waits for the tearing signal and is sent after the line.
        sim.run_for(Duration::from_millis(50))?;

        let frame = sim.frame()?;
        let gauge = gauge(size(&frame), 72);
        let radius = gauge.track_radius();
        let amber = Gauge::color(72);
        assert_eq!(pixel(&frame, gauge.at(0.1, radius)), Some(amber), "{chip}");
        assert_eq!(pixel(&frame, gauge.at(0.7, radius)), Some(amber), "{chip}");
        assert_eq!(
            pixel(&frame, gauge.at(0.9, radius)),
            Some(palette::TILE),
            "{chip}"
        );
        assert_eq!(pixel(&frame, gauge.center), Some(palette::TEXT), "{chip}");
        assert_eq!(
            pixel(&frame, Point::zero()),
            Some(palette::BACKGROUND),
            "{chip}"
        );

        golden::check(
            &golden::firmware_file("ch14-large-panels", "ch14_amoled", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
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
