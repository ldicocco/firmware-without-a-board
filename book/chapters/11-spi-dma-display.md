# Chapter 11 · SPI, DMA and a First Display

> [!NOTE]
> **Sketch, 7 December 2026.** Part II, fourth chapter. Builds on Chapters 5 (Embassy),
> 6 (channels, and the shared-bus preview), 8 (DMA-capable memory) and 9 (bus traits and
> drivers), and on Chapter 10's harness for golden frames. Chips: S3 yes, on `custom`
> with an ILI9341; S31 waits for Trial T3 (the Mosaico's CO5300 over quad SPI). Boards:
> `custom --device 12:11:10:9:ili9341` (SCLK 12, MOSI 11, CS 10, D/C 9: SPI2's default
> pins) and `mosaico`. Crates: esp-hal 1.2.3 (`spi::master`, `dma`), `embedded-hal` 1.0,
> `embassy-embedded-hal` (version to pin), `mipidsi` 0.10.0, `embedded-graphics` 0.8.2.
> Trials: T2 (SPI with quad mode and DMA on the S31), T3. Plan: Sections 5.3, 8.1
> (item 1), 9 and 11.

Chapter 9's sensors send a few bytes at a time, and I²C at 400 kHz carries them with
time to spare. A display is a different kind of device. An ILI9341 has 240 × 320
pixels at two bytes each, so one full screen is 153,600 bytes. At 400 kHz, with nine
clock cycles per I²C byte, that is more than three seconds per frame. At an SPI clock of
40 MHz the same frame takes about 31 ms. Screens are why SPI exists on almost every
microcontroller, and why its drivers grow a second mode that the CPU barely touches.

That second mode is DMA. Even at 40 MHz, a CPU that feeds SPI's 64-byte FIFO by hand
spends the whole frame doing it. A DMA controller walks a list of buffer descriptors
and feeds the peripheral on its own, and the CPU learns that the transfer is done
from an interrupt. In Embassy terms, that interrupt wakes a task, so drawing a frame
becomes an `.await` that leaves the executor free for the sensor and network tasks.

This chapter takes you from the protocol to the first Lab Monitor screen. You set up
esp-hal's SPI master in its three modes, give it DMA buffers, wrap it as an
`embedded-hal` device, and hand it to `mipidsi`, which knows the ILI9341's commands.
`embedded-graphics` then draws shapes, text and images on it. The emulator decodes
every command the panel receives and saves what it shows as a PNG, so your first
screen is also your first golden image.

**In this chapter you will learn:**
- how SPI works: clock, data lines, chip select, the four modes, and the panel's D/C pin
- how to use esp-hal's SPI master in blocking, async and DMA modes, and what each costs
- what DMA descriptors and buffers are, and why DMA memory has rules
- how `SpiBus`, `SpiDevice` and a shared bus let several devices share one SPI bus
- how to drive an ILI9341 with `mipidsi` and draw with `embedded-graphics`
- the difference between drawing straight to a panel and drawing into a buffer first
- how to capture a frame with `--tft-png` and keep it as a golden file

## SPI: a clock, two data lines and a select

SPI has no addresses and no acknowledgments. The controller drives a clock (SCLK),
shifts bits out on MOSI and in on MISO on the same edges, and pulls one chip-select
line (CS) low to say which device is listening. Every clock moves one bit each way,
so a transfer is always full duplex, even when one side has nothing to say. Two
settings must match the device: the clock's idle level (CPOL) and the edge on which
data is sampled (CPHA). Together they give the four SPI modes, `Mode::_0` to
`Mode::_3` in esp-hal.

Panels add a wire that SPI does not have: D/C (data or command). The ILI9341 reads a
byte with D/C low as a command (set column range, start a memory write) and with D/C
high as a parameter or pixel. D/C is a plain GPIO that the driver toggles between
phases, which is why `mipidsi` takes it as a separate pin.

Plan:
- Half duplex and multi-line modes as a preview: command, address and data phases, and
  data on two or four lines (`DataMode::Dual`, `DataMode::Quad`), which the S31 section
  and Chapter 14 use for the CO5300.
- Clock speed in practice: what the panel's datasheet allows, and why the emulator
  accepts any speed (it models transactions, not wire timing).

## esp-hal's SPI master

Plan:
- `Spi::new(peripherals.SPI2, Config::default().with_frequency(...).with_mode(...))`,
  then `with_sck`, `with_mosi` and `with_cs`: the same ownership pattern as Chapter 3's
  pins, and why the driver consumes them.
- Blocking `write` and `transfer` first, timed in emulated time.
- `into_async`: the same calls as futures; what the interrupt does underneath.
- One illustrative fragment of the builder chain (`rust,ignore`), from the compiled
  example once it exists.

## DMA: descriptors, buffers and the rules of DMA memory

Plan:
- What a DMA descriptor is (buffer pointer, length, owner bit, next pointer) and why a
  chain of them moves a large buffer in one transfer. Link to Chapter 8's DMA-capable
  memory: internal SRAM by default, PSRAM with care (Chapter 14).
- `with_dma` on the SPI driver, `dma_buffers!` for statically allocated buffers and
  descriptors, `DmaTxBuf`/`DmaRxBuf`, and `with_buffers` for a driver that manages its
  own buffers (esp-hal notes 32,736 bytes as the most a buffer can usefully hold).
- Ownership during a transfer: the buffer is moved into the transfer and returned when
  it completes, so the borrow checker prevents writing to memory the DMA is reading.
- Cost: the buffers live in internal RAM; how big is big enough for a panel.

> [!NOTE]
> **Emulator:** esp32sim's S3 GP-SPI2 model runs command, address and data phases,
> passes transactions to the board, and completes GDMA TX descriptors (SPI2 on GDMA
> trigger 0). RX DMA is not modeled, and no panel answers on MISO, so this chapter's
> transfers are all writes. `--buslog FILE` writes each GP-SPI transaction as text,
> which shows the ILI9341's init sequence command by command.

## Devices on a bus

Plan:
- `embedded-hal` 1.0 splits the bus (`SpiBus`: clock and data) from the device
  (`SpiDevice`: a bus plus its chip select, one transaction at a time). Drivers take
  an `SpiDevice`, which is why `mipidsi` works on any HAL.
- One device: a wrapper that owns the bus and the CS pin (check which crate the book
  uses: `embedded-hal-bus` or `embassy-embedded-hal`).
- Several devices: `embassy-embedded-hal`'s shared `SpiDevice` over a mutex-guarded
  bus, as Chapter 6 previewed for I²C; a second panel or an SD card as the example.

## mipidsi and the ILI9341

Plan:
- What `mipidsi` does: the MIPI DCS command set shared by most small panels, an init
  sequence per model, orientation (MADCTL), color order and inversion. Builder and
  model names (check in 0.10.0).
- Init and orientation in the emulator: the end-of-run `tft:` line reports RAMWR count,
  pixels written and `madctl`, which catches a wrong orientation at once.
- Blocking or async: check whether `mipidsi` 0.10 offers an async interface; if not,
  how the book keeps the draw off the other tasks' way (a display task of its own).

## Drawing with embedded-graphics

Plan:
- `DrawTarget` as the one trait every display implements; `Rgb565` colors.
- Primitives with `PrimitiveStyle`, text with `MonoTextStyle` and the built-in mono
  fonts, images from `ImageRaw` (an RGB565 icon converted on the host).
- Drawing straight to the panel versus into a buffer: each primitive straight to the
  panel becomes many small windows and transfers; a buffer (an `embedded-graphics`
  `Framebuffer` of a strip or a widget, in RAM) becomes one DMA transfer. Measure both
  in emulated time.
- Why a full 240 × 320 framebuffer (150 KiB) is a decision, not a default: Chapter 8's
  costs, and Chapter 14 for panels where it is required.

## Capturing the screen

`--tft-png FILE` writes the frame the panel shows when the run stops, scaled for
viewing; `--gram-png` writes the panel's raw memory instead. A run that draws, prints a
line and ends with `--exit-on` gives a PNG that Chapter 10's harness can compare with a
golden file. Every display image in this book is made this way.

## The S31: the Mosaico's CO5300 over quad SPI

Plan:
- The Mosaico's panel: a CO5300 480 × 480 round AMOLED on GP-SPI2 in QSPI mode (CLK 42,
  CS 50, D0–D3 36/51/35/9), reset on GPIO 44, its supply enabled by GPIO 60 low, TE on
  GPIO 43. No D/C pin: the command and address travel in the transaction's phases.
- esp-hal's `half_duplex_write` with `DataMode::Quad`, a `Command` and an `Address`,
  then a window (CASET/RASET) and RAMWR. The CO5300 keeps its own frame memory, so it
  can take partial updates.
- Status: esp-hal 1.2.3 has an SPI master with DMA for the S31 (through the AXI-GDMA),
  and esp32sim models GP-SPI2 and its AXI-GDMA on the S31. Whether the two meet is
  Trial T3. This section shows a first screen only; Chapter 14 builds the full driver.

> [!NOTE]
> **S31:** `mipidsi` targets SPI panels with a D/C pin, and the CO5300's QSPI framing is
> different, so the S31 version draws through a small driver of the book's own that
> implements `DrawTarget`. Chapter 14 turns it into one crate for both chips.

## Putting it together: `ch11_first_screen`

Plan:
- S3 on `custom` with the ILI9341: the Lab Monitor's first screen. A title bar, three
  value tiles (temperature, humidity, pressure from Chapter 6's simulated pipeline), a
  status line, an icon. The draw task receives values from a channel and redraws only
  the tiles that changed.
- S31 on `mosaico`: the same tiles laid out for the round panel, per T3.
- Run: `tools/fw.py s3 run -p ch11-spi-dma-display --bin ch11_first_screen -- --board
  custom --device 12:11:10:9:ili9341 --tft-png ...`; the PNG goes into the chapter and
  the golden set.

## The Lab Monitor

The first screen: the tile layout, fonts and colors that later chapters keep, and the
rule that the display task owns the panel and other tasks send it values.

## Common pitfalls

Plan: wrong SPI mode or color order (inverted or swapped colors), a D/C pin left
floating, a CS pin claimed by both the bus and the device, DMA buffers placed in flash
or PSRAM by mistake, redrawing the whole screen for one changed number.

## On a board

Plan: an ILI9341 module on SPI2's default pins with a 3.3 V supply and its backlight
pin; a logic analyzer or a slower clock when the panel stays white; the clock limits
the emulator ignores; signal integrity on long jumper wires above 20 MHz.

> [!IMPORTANT]
> **Open questions.** T3: does esp-hal 1.2.3's SPI2 with DMA reach esp32sim's `ili9341`
> on `custom` (the `custom-ili9341-spi` example's README reports a fix for hardware SPI
> reaching the panel; confirm it at the pinned revision with esp-hal's driver, not
> Arduino's)? Check `mipidsi` 0.10.0's builder, model names and whether it has an async
> path, and the `embedded-graphics` version (0.8.1 is in the local registry, the plan
> says 0.8.2). Choose between `embedded-hal-bus` and `embassy-embedded-hal` for the
> device wrapper, and pin the latter (0.6.0 is local). T2/T3 on the S31: half-duplex
> quad writes with DMA to the Mosaico's CO5300. Risk: if T3 fails on the S31, the S31
> part moves to Chapter 14 with the full driver.
