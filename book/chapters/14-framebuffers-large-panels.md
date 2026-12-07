# Chapter 14 · Framebuffers, PSRAM and Large Panels

> [!NOTE]
> **Sketch, 7 December 2026.** Part III, first chapter. Builds on Chapters 8 (PSRAM and
> DMA-capable memory), 9 (I²C, for the I/O expander), 11 (SPI, DMA, `embedded-graphics`)
> and 12 (LEDC for backlights). Chips: S3 per Trial T3; S31 per Trial T3. Boards:
> `waveshare-lcd4b` (ST7701S 480 × 480 on LCD_CAM RGB, TCA9554 at 0x20), and the CO5300
> QSPI AMOLEDs on `waveshare-amoled18-v2` (368 × 448, S3) and `mosaico` (480 × 480
> round, S31). Crates: esp-hal 1.2.3 (`lcd_cam::lcd::dpi`, `spi::master`, `dma`,
> `psram`), `esp-alloc` 0.11.0, `embedded-graphics`. Trials: T2 (PSRAM on the S31), T3.
> Plan: Sections 7, 8.1 (item 2), 9 and 11.

Chapter 11's panel had 76,800 pixels and memory of its own: you sent it a rectangle and
it kept the picture. The panels on the Lab Monitor's real boards are larger, and one of
them has no memory at all. The Waveshare ESP32-S3-Touch-LCD-4B carries a 480 × 480
ST7701S on a parallel RGB bus. Such a panel shows only what arrives on its sixteen data
lines, line by line, sixty times a second, so the chip must stream every pixel of every
frame for as long as the screen is on. The picture has to live somewhere on the chip
side, and at two bytes per pixel it needs 460,800 bytes: more than the S3 can spare
from its internal SRAM. That memory is PSRAM, and this chapter is where Chapter 8's
PSRAM stops being an exercise.

The round AMOLEDs work the other way. The CO5300 on the Waveshare AMOLED board and on
the Mosaico keeps its own frame memory and takes updates over quad SPI, a window at a
time. It needs no framebuffer on the chip, but it raises a different problem: if you
write a region while the panel is scanning it out, the top half shows the new frame and
the bottom half the old one. The panel's tearing-effect (TE) signal says when it is
safe to write, and a driver that waits for it never tears.

Both paths end in the same place: a `DrawTarget` you can hand to `embedded-graphics` or,
from Chapter 16 on, to LVGL. The CO5300 path also ends in one driver crate that runs on
both chips, which is the first time the book's chip-independent design is tested by a
device with real bandwidth.

**In this chapter you will learn:**
- how RGB565 pixels, stride and framebuffers are laid out, and what they cost
- what single and double buffering are, and what tearing looks like and why it happens
- how the S3's LCD_CAM drives an RGB panel from a PSRAM framebuffer, with bounce buffers
- how to bring up a panel whose init commands go through an I/O expander
- how QSPI AMOLEDs take windows of pixels, and how to flush in step with TE
- how to write one panel driver for two chips, with board details kept outside it
- how to measure frame rate in emulated time, and what that number means

## Pixels, stride and buffers

Plan:
- RGB565: five bits red, six green, five blue in a `u16`; byte order on the wire
  (big-endian on SPI panels, native on the RGB bus) and the bugs a swap causes.
- Stride: bytes per row, equal to width times two here, but not always (the CO5300 model
  on a round panel may use a wider RAM window than the glass).
- Single buffering, double buffering and partial updates; tearing as a race between
  the writer and the scan. A table of sizes for the book's panels:

| Panel | Pixels | One RGB565 frame | Where it lives |
| --- | --- | --- | --- |
| ILI9341 (Ch. 11) | 240 × 320 | 150 KiB | the panel's memory |
| ST7701S (`waveshare-lcd4b`) | 480 × 480 | 450 KiB | PSRAM, streamed by LCD_CAM |
| CO5300 (`waveshare-amoled18-v2`) | 368 × 448 | 322 KiB | the panel's memory |
| CO5300 (`mosaico`) | 480 × 480 | 450 KiB | the panel's memory |

## The S3's RGB interface on `waveshare-lcd4b`

Plan:
- An RGB (DPI) panel's signals: PCLK, HSYNC, VSYNC, DE and sixteen data lines; the
  board's pins (DE 17, VSYNC 3, HSYNC 46, PCLK 9; D0–D15 from Waveshare's pinout, check).
- Timing parameters: active area, porches and sync widths, and the pixel clock; esp-hal's
  `Dpi::new` with a `Config` (frequency, clock mode, format, `FrameTiming`), then
  `send` of a DMA buffer per frame, `is_done` and `wait`.
- A PSRAM framebuffer: `Psram::new` and `raw_parts` (or a PSRAM heap region with
  `psram_allocator!`), DMA from PSRAM, and the cache: CPU writes go through the data
  cache, so what the DMA reads must have been written back.
- Bounce buffers: the DMA streams from two small blocks in internal SRAM, and a task
  refills each block from the PSRAM framebuffer just after the DMA has finished with it.
  esp-hal 1.2.3's DPI driver does not do this for you; the book writes it, following
  ESP-IDF's RGB driver and the author's own S3 display project.
- The emulator needs `--flash-mb 16 --psram-mb 8` for this board.

> [!NOTE]
> **On a board:** on the S3, flash and PSRAM share one SPI memory controller. Any burst
> of CPU traffic, even code fetched from flash while LVGL renders, can starve a scanout
> that reads PSRAM directly, and the panel blinks or shifts. The author's 1024 × 600 S3
> project found this the hard way and fixed it with bounce buffers in internal SRAM, as
> ESP-IDF does. The same project found that atomics placed in PSRAM do not work on the
> S3, so its PSRAM holds pixels only.

> [!NOTE]
> **Emulator:** the `waveshare-lcd4b` model assembles frames from the GDMA out-channel
> at the programmed pixel clock, from bounce buffers or straight from a framebuffer, and
> raises `LCD_VSYNC` per frame. It does not model memory-bus contention or cache timing,
> so a design that starves on silicon can look perfect here. Bounce buffers are in this
> chapter because of the board, not because of the emulator.

## A panel behind an I/O expander

The ST7701S needs an init sequence before it shows anything, and on this board that
sequence does not travel over the RGB bus. It goes over a 3-wire SPI whose clock, data
and chip select are pins of a TCA9554 I/O expander at I²C address 0x20 (I2C0, SDA 47,
SCL 48), on its outputs EXIO0 to EXIO2. Each SPI bit is therefore an I²C write that sets
the expander's output register, and each 9-bit word (a D/C bit, then eight bits of
command or parameter) takes a few dozen of them. It is slow, it runs once at boot, and
it teaches a skill no datasheet does: reading the board's schematic to find out which
chip a signal really comes from.

Plan:
- A TCA9554 driver on Chapter 9's async I²C (four registers), a bit-banged 9-bit SPI
  over it (which EXIO is clock, data and select: check Waveshare's schematic), and the
  vendor's init table as data in the board crate.
- The emulator decodes the bit-banged stream back into ST7701S commands; `--buslog`
  shows them as text, so a typo in the init table is visible without a panel.
- The backlight on GPIO 4 through LEDC (Chapter 12); esp32sim does not model it, which
  is harmless.

## QSPI AMOLEDs: windows, RAMWR and TE

Plan:
- The CO5300's framing over quad SPI: a command byte and a 24-bit address on one line,
  pixels on four (`half_duplex_write` with `DataMode::Quad`, `Command`, `Address`, check
  the exact phase widths against the CO5300 datasheet and the BSP).
- Windows: CASET and RASET set the region, RAMWR starts the pixels and RAMWRC
  continues them; a partial update writes only changed rectangles.
- The boards: `waveshare-amoled18-v2` (SPI2: SIO0–3 on 4, 5, 6, 7, SCLK 11, CS 12, TE on
  GPIO 13; the model's column offset is 16) and `mosaico` (GP-SPI2: CLK 42, CS 50,
  D0–D3 36/51/35/9, reset 44, supply enable GPIO 60 low, TE on GPIO 43).
- TE: enable it (TEON), optionally choose the scan line (STE), wait for the edge as an
  async GPIO, then flush. Why waiting for TE bounds the frame rate to the panel's.

> [!NOTE]
> **Emulator:** the Mosaico's TE is a 60 Hz signal with a 1 ms pulse. The AMOLED board's
> TE on GPIO 13 is an approximate compatibility signal: a fixed oscillator that STE and
> TE commands do not change, with no timing claim. The CO5300 model keeps windows and
> RGB565 frame memory, and `--tft-png` shows it; it does not model scanout, so it
> cannot show a tear. A TE-synchronized flush is checked by its order of events, not by
> a picture.

## One driver crate, two chips

Plan:
- The crate takes a half-duplex quad SPI device, a TE input and a reset/power sequence
  through traits; geometry and offsets come from the board crate.
- What differs per chip and lives in the board crates: pins, the DMA channel type,
  the SPI frequency, the Mosaico's supply GPIO.
- A `DrawTarget` over a strip buffer in internal RAM: draw a strip, wait for TE if the
  strip crosses the scan line, flush with DMA.

## Frame rate in emulated time

Plan:
- Measure frames per second with `embassy-time`'s `Instant` in emulated time: the
  number reflects the firmware's work and the modeled bus clock, not the panel's real
  timing. Report it with that label, and compare buffer strategies by it.

## Putting it together

Plan:
- `ch14_rgb_panel` (S3, `waveshare-lcd4b`): expander init, DPI with bounce buffers, a
  PSRAM framebuffer, a test pattern then the Lab Monitor's tiles at 480 × 480; frame
  rate printed; `--tft-png` for the golden image.
- `ch14_amoled` (S3 `waveshare-amoled18-v2`, S31 `mosaico`): the same crate, a round
  gauge redrawn in strips in step with TE; the golden image per board.

## The Lab Monitor

The display layer the capstone uses: the RGB panel for `bsp-lcd4b` and the CO5300 crate
for `bsp-mosaico`, both behind the same `DrawTarget`.

## Common pitfalls

Plan: byte order, a framebuffer not aligned for DMA, cache lines not written back,
porches copied from a different panel, an expander output that resets the panel at the
wrong moment, a CO5300 column offset forgotten, flushing without TE.

## On a board

Plan: PSRAM speed settings and their effect on scanout, a late-refill counter for the
bounce buffers (the author's S3 project shows one in its UI), panels that blank when the
pixel clock stops between frames, AMOLED power sequencing, and watching for tears with
a phone camera at a high frame rate.

> [!IMPORTANT]
> **Open questions.** T3: esp-hal's DPI driver against the `waveshare-lcd4b` model,
> including the frame-by-frame `send` loop with bounce buffers; the CO5300 over QSPI with
> DMA on both boards. Get the ST7701S data pins and the EXIO assignment of the 9-bit SPI
> from Waveshare's schematic or esp32sim's board source. Check the CO5300's command and
> address phase widths. T2: PSRAM through esp-hal on the S31 (the Mosaico's in-package
> 16 MiB) and DMA from PSRAM there. Check how the S3 emulator treats atomics in PSRAM.
> Risk: if the DPI path fails in the emulator, `ch14_rgb_panel` moves to "On a board"
> and Chapters 16–17 start on the AMOLED board.
