# The ESP32-S3 and ESP32-S31 Side by Side

The book's programs are written once and built for two chips. Most of the time the HAL
hides the differences, and that is the point of a HAL. When it cannot, because an
address, a toolchain or a driver differs, the chapter says so in an **S31:** note. This
appendix collects those differences in one place: the cores and clocks, the memory
maps, the peripherals, the toolchains, what esp-hal and esp32sim support on each chip,
what runs where chapter by chapter, each chip's path to a real board, and the boards
the emulator models for each. It ends with the rest of the ESP32 family.

Everything here was checked on 7 December 2026 against esp-hal 1.2.3 (its linker
scripts, its `README.md` and the generated chip metadata of `esp-metadata-generated`
0.5.3) and esp32sim's `main` at `50efed94` (its `README.md` and `docs/`), brought up
to date on 8 December with what the chapters found as they were written, moved to
esp32sim's `f788546f` and then `dbd421ae` on 9 December and to `09d66784` on 14
December, and updated after the board runs of 15 and 16 December. On 16 December it
moved to esp-hal 1.3.0, with the chip metadata of `esp-metadata-generated` 0.7.0 and the
linker scripts of esp-bootloader-esp-idf 0.7.0, which owns the memory layout since that
release. Both projects move quickly, the S31 most of all, so treat the support columns
as a snapshot.

## At a glance

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| CPU | 2 × Xtensa LX7 | 2 × RISC-V RV32IMAFC |
| Extensions | single-precision FPU, PIE SIMD | F (single precision), Zba/Zbb/Zbs, Zcb/Zcmp, hardware loops, a PIE subset |
| CPU clock in esp-hal | 80 MHz by default; 160 or 240 | 160 MHz by default; 240 or 320 |
| Interrupts | interrupt matrix onto the cores' interrupt lines | interrupt matrix and a CLIC per core |
| Rust target | `xtensa-esp32s3-none-elf` | `riscv32imafc-unknown-none-elf` |
| Toolchain | Espressif's fork `esp-1.100`, with `-Zbuild-std=core,alloc` | stable Rust 1.100 |
| esp-hal 1.3.0 | the full driver set | most drivers; no LEDC or MCPWM (1.2.3's README called the S31 "In early stages of development.") |
| esp32sim | "mature" | "draft" |
| Modeled boards | six, plus `custom` and boards in another process | one: `mosaico` |

The S31's extension list is the one esp32sim implements for it (`docs/esp32s31.md`):
the subset that ESP-IDF v6.1 firmware uses. PIE instructions outside that subset decode
as illegal in the emulator. On the S3, esp32sim executes the PIE operations that
esp-dl and esp-dsp use.

## CPU and clocks

Both chips have two cores, and both run your program on the first one until you start
the second (Chapter 22). The architectures differ in ways a Rust programmer mostly does
not see. The compiler hides the instruction sets, and esp-hal and esp-rtos hide the
interrupt controllers and the context switch. Two places where the difference shows
are the toolchain (below) and interrupt handling: on the S3 the interrupt matrix routes
each peripheral's source to one of the core's interrupt lines, and on the S31 it routes
them to a CLIC, a RISC-V interrupt controller with levels and a threshold (Chapter 4).

esp-hal starts each chip at a conservative clock unless you ask for more. Most of the
book's programs ask for the maximum; those of Chapters 21 and 22, and Chapter 23's
watchdog and sleep programs, keep the default:

```rust,ignore
// Illustrative: the first line of most mains in the book.
let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
```

`CpuClock::max()` is 240 MHz on the S3 and 320 MHz on the S31. The defaults are
80 MHz and 160 MHz.

> [!NOTE]
> **Emulator:** esp32sim counts time in emulated CPU cycles, and the browser page
> paces the S31 against 320 MHz. Emulated time is what `embassy-time` and esp-hal's
> `Instant` see, so a program measures the same durations in every run. It is not a
> measure of how fast the code would run on silicon (Chapter 7).

## Memory maps

The two maps look unrelated, and the reason is architectural. The S3 reaches its
internal SRAM through two buses, so the same memory has an instruction address
(`0x403x_xxxx`) and a data address (`0x3FCx_xxxx`). The S31 has one address space for
code and data. On both chips, flash and PSRAM are not memory at all: they sit behind a
cache, and an MMU maps their pages into an address window, which is why code runs
straight from flash ("execute in place", XIP).

### ESP32-S3

From esp-bootloader-esp-idf 0.7.0's `ld/esp32s3/memory.x` and `build.rs` (esp-hal 1.2.3
had the same regions in its own `ld/esp32s3/memory.x`, but for the one end the table
notes):

| Region | Start | Size | What esp-hal places there |
| --- | --- | --- | --- |
| Vectors, then IRAM | `0x4037_0000` plus the instruction cache's reserve | 328 KiB in all, less that reserve | the vector table, then code that must run from RAM (`#[ram]`) |
| DRAM | `0x3FC8_8000` | up to `0x3FCD_B700` | `.data`, `.bss`, statics, the main stack |
| DRAM after the bootloader | `0x3FCD_B700` | up to `0x3FCE_B710` (`0x3FCE_D710` before esp-bootloader-esp-idf 0.7.0) | free once the second-stage bootloader is done: `heap_allocator!(#[ram(reclaimed)] size: ...)` puts a heap there |
| Reclaimed data cache | `0x3FCF_0000` | up to `0x3FD0_0000`, less the data cache | left to the heap |
| Flash, code | `0x4200_0020` | a 32 MiB window | `.text` (XIP) |
| Flash, read-only data | `0x3C00_0020` | a 32 MiB window | `.rodata` (XIP) |
| PSRAM | in the `0x3C00_0000` window, after the pages flash uses | the module's PSRAM | mapped by esp-hal's PSRAM driver (Chapter 8) |
| RTC fast memory | `0x600F_E000` | 8 KiB | data and code that survive deep sleep (core 0 only) |
| RTC slow memory | `0x5000_0000` | 8 KiB | data that survives deep sleep |

The linker script's comment draws the SRAM's two views: instruction addresses
`0x4037_0000` to `0x403E_0000` (the first 16 or 32 KiB, as configured, serve as
instruction cache) and data
addresses `0x3FC8_8000` to `0x3FD0_0000` (the last part as data cache). The 0x20 offset
of the flash windows leaves room for the image's headers, so that a segment's flash
offset and its address agree modulo the 64 KiB MMU page.

> [!NOTE]
> **On a board:** esp-alloc's documentation warns that on the ESP32-S3 (as on the
> classic ESP32 and the S2) atomic instructions do not work correctly on PSRAM. Keep
> atomics, and types that contain them, in internal RAM; Chapter 8 shows how to choose
> the region an allocation comes from.

### ESP32-S31

From esp-bootloader-esp-idf 0.7.0's `ld/esp32s31/memory.x` and `build.rs`, with the
address windows of esp32sim's `docs/esp32s31.md`:

| Region | Start | Size | What it holds |
| --- | --- | --- | --- |
| HP SRAM | `0x2F00_0000` | 512 KiB window; the linker script's `RAM` is the first `0x6_CFB0` bytes | code that runs from RAM, `.data`, `.bss`, the main stack |
| HP SRAM after the bootloader | `0x2F06_CFB0` | up to `0x2F07_CFB0`, where the ROM's stack starts | free once the second-stage bootloader is done |
| LP SRAM | `0x2E00_0000` | 32 KiB | data that survives deep sleep |
| Mask ROM | `0x2F80_0000` | up to `0x2F85_0000` | the chip's boot code and ROM functions |
| Flash (XIP) | `0x4000_0020` | the linker script: 64 MiB (4 MiB in esp-hal 1.2.3's); esp32sim's window: `0x4000_0000` to `0x4400_0000` | `.text` and `.rodata` |
| PSRAM | `0x5000_0000` | esp32sim's window: up to `0x5400_0000` | mapped by esp-hal's PSRAM driver; 16 MiB in the Mosaico's package |
| Peripherals | in the `0x20xx_xxxx` range | | registers (UART0 at `0x2038_A000`) |

Chapter 2's `ch02_memory_map` prints where a static, a local and a function land on
each chip, so you can check these tables against a real run.

> [!NOTE]
> **S31:** esp-hal's linker script lays out images for a 64 KiB flash MMU page, as on
> the S3, and an emulated S31 boot finds the MMU set to 64 KiB pages at the
> application's entry (Chapter 2 reads the register). Some tools assume 32 KiB; 64 KiB
> is a multiple of 32 KiB, so images aligned for the first suit the second as well.
> espflash 4.5.0 and newer write S31 images that boot; older versions do not know the
> chip.

## Peripherals

The table lists the blocks the book uses, with esp-hal 1.3.0's support for each chip
and what esp32sim models. "Partial" in the esp-hal columns is esp-hal's own rating:
the driver exists and is still growing. The ratings are those of esp-hal 1.2.3's
per-chip tables; 1.3.0's README rates each driver once for all chips, and every driver
new on the S31 in 1.3.0 is **unstable**. "No" means esp-hal 1.3.0 has no driver for
that chip, so the module is not compiled for it.

| Block | S3: esp-hal | S3: esp32sim | S31: esp-hal | S31: esp32sim |
| --- | --- | --- | --- | --- |
| GPIO and its interrupts | yes | full | yes | pads and IO_MUX; interrupts since #396 |
| UART | yes | partial: 128-byte RX FIFO; `Uart::new` returns since #478 (T14) | yes | UART0 only; board side not wired; `Uart::new` never returns on UART1 (T14) |
| USB-Serial-JTAG | partial | full | partial | yes |
| I²C master | yes | full | yes | yes (the Mosaico's sensors) |
| SPI master | yes | yes, MISO by DMA too (since #462) | yes | GP-SPI2 in quad mode, GP-SPI3, MISO by DMA |
| DMA | partial | GDMA, partial | partial | AHB-GDMA |
| Timer groups, SYSTIMER | partial | partial; watchdogs never fire | partial | yes (timer groups since #392); watchdogs do not count (T8) |
| RTC watchdog, RTC memory | yes | stages fire at half time; no interrupt; memory kept through resets (T8) | yes | registers only: nothing counts; a reset clears LP memory (T8) |
| LEDC | partial | partial | no | LEDC0 and LEDC1: duty and fades |
| RMT | partial | partial: TX only | partial | no |
| PCNT | partial | partial | partial (new in 1.3.0) | no |
| MCPWM | partial | partial | no | no |
| I²S | partial | partial: TX and RX | partial (new in 1.3.0) | I2S0 and I2S1 |
| ADC | partial | partial: host voltages | partial | no |
| LCD_CAM (RGB panels, camera) | partial | partial: RGB/DPI and camera | partial (new in 1.3.0) | no |
| PSRAM | partial | octal PSRAM, full | partial | serial PSRAM and its MMU window |
| SD/MMC host | partial | partial: `--sd`, `--sd-rw` | partial | not listed |
| Light and deep sleep | partial | deep sleep woken by the RTC timer (#487); light sleep never ends (T8) | partial (new in 1.3.0) | not listed |
| Wi-Fi | partial | virtual access points | see the note below | virtual access points |
| Bluetooth LE | partial | virtual controller (`--ble`) | partial (new in 1.3.0, with esp-radio 1.0.0-rc.0) | no |

Sources: esp-hal's peripheral tables and the `*_driver_supported` symbols that
`esp-metadata-generated` 0.7.0 defines per chip; esp32sim's `docs/peripherals.md` for
the S3, and `docs/esp32s31.md` and `docs/boards.md` for the S31.

> [!NOTE]
> **S31:** esp-hal 1.2.3's README marked Wi-Fi as not supported on the S31, and
> esp-radio 1.0.0-rc.0's README still has no S31 row, but the chip metadata defines the
> Wi-Fi driver for it, esp-radio has an `esp32s31` feature since 1.0.0-beta.1, and the
> author's earlier project joined esp32sim's virtual access point with it (DHCP, DNS
> and TLS 1.3 included). Chapters 18 and 19 therefore run on the S31. esp-hal 1.3.0
> added the S31 drivers whose absence shaped the book under 1.2.3: I²S, PCNT, the RGB
> panel interface, sleep and, with esp-radio 1.0.0-rc.0, BLE. LEDC and MCPWM are still
> missing. The book's S31 programs keep the scope they had: on the S31, esp32sim models
> no ADC (Chapter 13), PCNT or RMT (Chapter 12), LCD_CAM (Chapter 14 uses the S31's QSPI
> panel) or BLE (Chapter 20) and lists no sleep (Chapter 23), and Chapter 13 keeps its
> I²S programs on the S3.

> [!NOTE]
> **Emulator:** on the emulated S31, esp-hal's I²C master (the Mosaico's sensors,
> Chapter 9), GPIO and its interrupts, USB-Serial-JTAG, PSRAM (Chapter 8), quad SPI with
> DMA (Chapters 11 and 14) and flash (Chapter 21) all run. Its random number generator
> runs but returns the same word twice in a row, which matters for TLS (Chapter 19). The
> LEDC row is worth a look: esp32sim models the S31's LEDC, but esp-hal 1.3.0 does not
> compile its LEDC driver for the chip, and the reverse holds for the RMT, the PCNT, the
> ADC and LCD_CAM. The watchdog, RTC memory and sleep rows are Trial T8's results
> (Chapter 23), with the S3's deep sleep, which esp32sim models since `dbd421ae`.

## Toolchains and targets

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Target | `xtensa-esp32s3-none-elf` | `riscv32imafc-unknown-none-elf` |
| Compiler | `cargo +esp-1.100` (Espressif's fork 1.100.0.0, from espup) | `cargo +stable` (1.100.1) |
| `core` and `alloc` | built from source: `-Zbuild-std=core,alloc` | prebuilt: `rustup target add` |
| Linker | Espressif's Xtensa GCC (from espup) | Rust's own |
| espflash | any 4.x | 4.5.0 or newer |
| `ch01_hello` app image | 93,280 bytes | 53,024 bytes |
| the capstone's app image (Chapter 26) | 1,433,344 bytes | 1,477,808 bytes |
| a clean release build of the capstone (Chapter 26) | 54.8 s | 55.7 s |

The sizes and the build times were measured with esp-hal 1.3.0, and on the S3 with
`esp-1.100`.

Upstream LLVM does not support Xtensa yet, which is why the S3 needs a fork of the
compiler, and why that fork must build `core` itself. The S31's target is a stock
RISC-V target on stable Rust. Appendix A installs both, and `tools/fw.py` picks the
right one from the chip you name. Why the book names `esp-1.100` is in Appendix A:
esp-hal 1.3.0 and the crates released with it need Rust 1.100. The book used `esp-1.98`
until then, because with esp-hal 1.2.3, images built by the 1.99 and 1.100 forks fault
at start-up, in esp32sim and on a real S3 board alike (Chapter 26).

> [!NOTE]
> **Emulator:** esp-println's automatic console prints on USB-Serial-JTAG once a USB
> host has polled the port, and on UART0 otherwise. In esp32sim the S3's lines appear
> on both consoles, and the S31's on USB-Serial-JTAG only, where the ROM and the
> bootloader print too (Chapter 1). `tools/fw.py` passes `--console usb`, which suits
> both chips.

## What runs where, chapter by chapter

`yes`: runs in the emulator on that chip. `partial`: some of the chapter's programs run
there, and the chapter says what the others need. `no`: not possible today; the
chapter explains why. "On a board only" means the program is built and meant for
silicon, but does not run in the emulator.

| Chapter | Topic | S3 | S31 |
| --- | --- | --- | --- |
| 1–7 | Part I | yes | yes, except Chapter 6's shared-bus preview (the `custom` board's sensors are on the S3's command line only) |
| 8 | Memory, heap, PSRAM | yes | yes (the Mosaico's PSRAM) |
| 9 | I²C drivers | yes (`custom`) | yes (the Mosaico's BMI270, BMM150 and BQ27220) |
| 10 | Testing | yes | yes |
| 11 | SPI, DMA, first display | yes (`custom`'s ILI9341) | yes (the Mosaico's CO5300 over quad SPI) |
| 12 | LEDs, PWM, encoders, motors | yes (`atech14`: RMT, LEDC, PCNT) | partial: the motor as a plain GPIO; WS2812s as an SPI bit stream, whose colors need a board model to show (Chapter 24); no LEDC or MCPWM driver, and no RMT or PCNT model |
| 13 | ADC and I²S | yes (`atech14`: ADC1, I2S0 out, I2S1 in) | no: no ADC model in esp32sim; the I²S driver is new in esp-hal 1.3.0, and the chapter's I²S programs stay S3 only |
| 14 | Framebuffers, large panels | yes (`waveshare-lcd4b`'s RGB panel from PSRAM; `waveshare-amoled18-v2`'s CO5300 with TE) | partial: the Mosaico's CO5300 with TE; no LCD_CAM model and no RGB panel |
| 15 | Touch | yes (GT911, CST820, the `custom` board's FT5x06 with three fingers, and `waveshare-amoled175`'s CST9217 with two) | yes (CST9220, one finger) |
| 16 | LVGL | yes (`waveshare-lcd4b`) | yes (`mosaico`) |
| 17 | A touch dashboard | yes (the dashboard on `waveshare-lcd4b`, the round instrument on `waveshare-amoled18-v2`) | partial: the round instrument; the dashboard is for a square panel by design |
| 18–19 | Wi-Fi, protocols, TLS | yes | yes (without a board, a server needs the firmware to set a MAC address, since the eFuse holds none) |
| 20 | Bluetooth LE | on a board only: esp32sim's `--ble` expects ESP-IDF's controller interface; the GATT server is tested on the host | no: esp32sim has no BLE for the S31 (esp-radio has it since 1.0.0-rc.0) |
| 21 | Storage | yes (flash, kept between runs with `--flash-file`; SD cards with `--sd`) | yes (flash, kept with `--flash-file`; no SD card model) |
| 22 | Two cores | yes | yes (an idle second core spins in the emulator, so runs take longer in wall time) |
| 23 | Power, watchdogs, updates | yes for the watchdog, crash record, safe mode, deep sleep with a timer wake and updates with rollback; light sleep on a board only (the emulated S3 never wakes from it) | yes for updates with rollback; the watchdog program is built only (the RTC watchdog does not count, and a reset clears LP memory); no sleep in esp32sim (esp-hal has the driver since 1.3.0) |
| 24 | Board models | yes (`lab-board` on `waveshare-lcd4b`; a MAX31855 on SPI, read by DMA; a heater rig in another process through `socket:`, with a serial line on UART1) | yes (`lab-board` on `mosaico`; the MAX31855); `socket:` carries GPIO inputs only through the library, and the CLI refuses it |
| 25 | Capstone | yes (`waveshare-lcd4b` on `lab-board`: chime, LED ring, tilt sensor, watchdog, updates, configuration page; BLE built only) | yes (`mosaico` on `lab-board`: the round face with an on-screen ring and alarm, updates, configuration page); no chime, no LED ring |
| 26 | From emulator to silicon | yes (`ch26_version`) | yes (`ch26_version`) |

Both chips run the capstone on one core: the S3's main RAM has no room for a second
core's stack beside the product's statics, and on the S31, LVGL on core 1 beside
esp-radio hung in the emulator (Chapter 25).

## On a board

Every S3 program the book emulates has run on a real board, a Freenove ESP32-S3, built
with esp-hal 1.2.3 and `esp-1.98` before the book moved to esp-hal 1.3.0 (Appendix I);
no S31 board has run them yet. What the chapters and those runs established about each
chip's path to silicon:

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Flashing | espflash 4.7.0, `fw.py s3 flash`; used for every board run of Appendix I | espflash 4.7.0 recognizes the chip and bundles a bootloader built with ESP-IDF v6.1's preview support; `fw.py s31 flash`; not tried on an ESP-Mosaico |
| Bootloader at | 0x0 | 0x2000 |
| Debugger | the built-in USB-JTAG adapter (GPIO 19 and 20) with Espressif's OpenOCD (`board/esp32s3-builtin.cfg`) and GDB; probe-rs 0.29.1 lists the chip | none yet: the OpenOCD build checked (v0.12.0-esp32-20250707) has no S31 configuration, and probe-rs 0.29.1 does not list it |
| Strapping pins | GPIO 0, 46 (boot mode), 45 (flash voltage) and 3 (JTAG source) | GPIO 27, 28, 36 to 40, 60 and 61 (esp-hal's metadata); their meaning is in the preliminary datasheet |
| esp32sim against silicon | compared instruction by instruction over JTAG; the book's programs compared console by console (Appendix I) | not compared: written from ESP-IDF v6.1's headers |
| Security features | secure boot, flash encryption and anti-rollback through ESP-IDF's tools (Appendix H) | esp-hal 1.3.0 has the eFuse fields, but ESP-IDF supports the S31 as a preview target: burn no security eFuses on an ESP-Mosaico |

## The boards

esp32sim models the board around the chip as well as the chip: what hangs off the
pins, wired as on the real board. The book uses these.

### ESP32-S3

| Board (`--board`) | Real board | What it models | Chapters |
| --- | --- | --- | --- |
| `atech14` (the default) | Atech 14-port kit with Pocket Synth | two buttons (GPIO 17, 16), a rotary encoder (CLK 5, DT 4, SW 9), a 12-LED WS2812 ring (GPIO 8), two 3×3 light grids, an ST7735 160×80, a MAX98357A on I2S0 | 3, 5, 12, 13 |
| `custom` with `--device` | a bare module | only the parts you wire on it (Appendix E) | 6, 9, 10, 11, 15 |
| `waveshare-lcd4b` | Waveshare ESP32-S3-Touch-LCD-4B | ST7701S 480×480 on LCD_CAM RGB, its init through a TCA9554 expander, GT911 touch, ES8311 | 14–17, 24, 25 |
| `waveshare-amoled18-v2` | Waveshare ESP32-S3-Touch-AMOLED-1.8 V2 | CO5300 368×448 over QSPI with TE on GPIO 13, CST820 touch, QMI8658 IMU | 14, 15, 17 |
| `waveshare-amoled175` | Waveshare ESP32-S3-Touch-AMOLED-1.75 | CO5300 466×466 round over QSPI, CST9217 touch with two contacts (INT GPIO 11, reset GPIO 40), QMI8658 IMU | 15 |
| `socket:PATH`, `tcp:HOST:PORT` | yours, in another process | whatever the peer implements | 24 |
| none: `lab-board` through the library | the Lab Monitor: `waveshare-lcd4b` with a sensor board | the carrier plus AHT20, BMP280, INA226 (0x41), TCS34725, AMG8833 (0x68) on its I²C bus; with the product's extras, an MPU-6500 (0x69) and a 12-LED WS2812 ring on GPIO 15, driven by the RMT | 24, 25 |
| `none` with `lab-board`'s `ThermocoupleBoard` | a bare module with a thermocouple | a MAX31855 on SPI2 (SCLK 12, MISO 13, CS 10) | 24 |

esp32sim also models `waveshare-cam` (ESP32-S3-CAM with an OV5640) and `stopwatch`
(M5Stack StopWatch, a CO5300 468×466). The book does not use them. `waveshare-cam`,
`waveshare-lcd4b`, `waveshare-amoled18-v2` and `waveshare-amoled175` need `--flash-mb 16
--psram-mb 8`, and `stopwatch` sets them itself; the S3's defaults are 8 MiB of flash
and 2 MiB of PSRAM.

### ESP32-S31

| Board (`--board`) | Real board | What it models | Chapters |
| --- | --- | --- | --- |
| `mosaico` | Espressif ESP-Mosaico v1.2 | CO5300 480×480 round AMOLED on GP-SPI2 in quad mode (TE on GPIO 43), CST9220 touch, BMI270, two BMM150, BQ27220, ES8311 on I2S0, the AI key (GPIO 7) and Boot key (GPIO 61), a vibration motor (GPIO 8), SPI NAND | 3, 5, 8, 9, 11, 12, 14–17, 24, 25 |
| none: `lab-board` through the library | the Lab Monitor: `mosaico` with a sensor board | the carrier plus the same five sensors as on the S3 | 24, 25 |
| `none` with `lab-board`'s `ThermocoupleBoard` | a bare module with a thermocouple | the same MAX31855 on the same pins as on the S3 | 24 |

`--board mosaico` sets 16 MiB of flash and the board's 16 MiB of in-package PSRAM. A
bare S31 (`--board none`) has 2 MiB of flash. esp32sim's own `examples/mosaico-demo`,
LVGL 9.5 from C on ESP-IDF v6.1, runs on this board and is the reference for the
book's LVGL chapters on the S31.

> [!NOTE]
> **On a board:** esp32sim compares its S3 model with silicon in JTAG lock-step
> (Appendix E). Its S31 models are written from ESP-IDF v6.1's register headers and are
> not silicon-qualified, and the Mosaico demo has not been run on a physical board. A
> difference you see between the emulated S31 and a real one is worth reporting
> (Chapter 26).

## The rest of the family

esp32sim runs four more Espressif chips. The book does not use them, but most of what
it teaches carries over, since esp-hal supports all four.

| Chip | CPU | esp32sim status and boards | esp-hal target |
| --- | --- | --- | --- |
| ESP32 (classic) | 2 × Xtensa LX6 | early: LilyGO TTGO T-Display, ESP32-2432S028 "Cheap Yellow Display", AI-Thinker ESP32-CAM (raw capture), Ulanzi TC001 | `xtensa-esp32-none-elf` (revisions from v3.0) |
| ESP32-C3 | RISC-V RV32IMC | draft: console only | `riscv32imc-unknown-none-elf` |
| ESP32-C6 | RISC-V RV32IMAC | draft: Waveshare ESP32-C6-LCD-1.47 with the 802.15.4 radio, Seeed XIAO ESP32-C6 | `riscv32imac-unknown-none-elf` |
| ESP32-P4 | 2 × RISC-V RV32IMAFC | draft: Waveshare ESP32-P4-WIFI6-Touch-LCD-3.5, with Wi-Fi through an emulated C6 co-processor | `riscv32imafc-unknown-none-elf` (revisions from v3.0) |

The classic ESP32, the S3 and the C6 can also take a board in another process
(`--board socket:`), which is why Chapter 24 runs that kind of board on the S3 only.
The S31's bus calls fewer of a board model's hooks than the S3's: `advance_to` every
quantum, in nanoseconds, and output changes through `gpio_changes` at the end of a
quantum, but never `uart_tx`, `uart_rx`, `gpio_output_at` or `released_inputs`. A
board of your own on the S31 sees GPIO outputs late and no UART (T14).
