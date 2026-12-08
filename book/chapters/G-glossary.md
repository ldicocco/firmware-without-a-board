# Appendix G · Glossary

Short definitions of the terms the book uses, with the chapter that explains each one.
Names in `code` are Rust items or esp32sim flags; the chapter gives the details and the
version they belong to.

**ACK and NACK.** The acknowledge bit an I²C device sends after every byte: low
(ACK) means "received", high (NACK) means "no" or "nobody here". A NACK on the address
byte is how a driver learns that a device is missing. (Chapter 9)

**ADC (analog-to-digital converter).** The peripheral that turns a voltage on a pin
into a number, 12 bits on the S3. Attenuation sets the input range, and calibration
maps counts to millivolts. (Chapter 13)

**Address pin (I²C).** A pin on a device that selects one of its few possible bus
addresses, tied to ground or the supply on the board: the INA226's A0 and the
AMG8833's AD_SELECT. It is how two boards' parts that share a default address fit on
one bus. (Chapter 24)

**Alarm.** A hardware timer's compare value: when the counter reaches it, the timer
raises an interrupt. Embassy's time driver is built on alarms. (Chapter 4)

**Aliasing.** A signal faster than half the sample rate appearing, after sampling, as
a slower one that is not there. (Chapter 13)

**`alloc`.** The part of Rust's standard library that needs a heap: `Box`, `Vec`,
`String`, `Rc`. A `no_std` program can use it once it provides a global allocator,
such as esp-alloc's. (Chapter 8)

**Anti-rollback.** A secure bootloader's refusal to start an image whose secure version,
a field of its app descriptor, is below a counter in the chip's eFuses, which the
application raises once a new version has proven itself. It stops an attacker
installing an old, signed but vulnerable image. (Chapter 26)

**App descriptor.** A small structure at a fixed place in the application image that
ESP-IDF's second-stage bootloader reads and checks (version, chip, build data).
`esp_bootloader_esp_idf::esp_app_desc!()` emits it. (Chapter 2)

**Arena.** In embassy-executor releases before 0.8, a fixed region from which task
storage was carved, sized by a Cargo feature. Since 0.8, and in the 0.10 the book uses,
each task's storage is its own `static`, sized at compile time, so there is no arena to
size; you meet the word in older code. (Chapter 5, Appendix C)

**Atomics.** Instructions that read and update a memory word in one indivisible step,
exposed in Rust as `core::sync::atomic`. They share simple values between tasks,
interrupts and cores without a lock. (Chapter 4)

**Attenuation (ADC).** The scaling in front of an ADC that sets its input range: on
the S3, from about 950 mV at 0 dB to about 3.1 V at 12 dB. (Chapter 13)

**Backpressure.** What a bounded queue does when it is full: the sender waits, or its
message is refused, instead of memory growing without limit. (Chapter 6)

**Backtrace.** The list of function calls that led to a panic, printed by
esp-backtrace and turned into function names with the program's ELF. (Chapter 7)

**`BoardModel`.** The trait in esp32sim's `esp-soc` crate that a board implements:
it receives GPIO edges, SPI and I²C traffic from the emulated chip and answers as the
devices on the board would. (Chapter 24)

**Board-support crate.** A crate that holds what one board has (its pins, panel,
touch, buses and extra parts) behind the same names as its siblings', so that the
firmware picks a board with one feature and has no `cfg` of its own. The Lab Monitor
has `bsp-lcd4b` and `bsp-mosaico`. (Chapter 25)

**Bootloader (second-stage).** The program the mask ROM loads from the start of
flash. It reads the partition table, checks the application image and maps it into
memory through the MMU. The book uses the one espflash writes. (Chapter 2)

**Bounce buffer.** A small buffer in internal RAM through which DMA streams pixels
from a framebuffer in PSRAM to an RGB panel, because the panel cannot wait for PSRAM.
(Chapter 14)

**Brown-out.** A dip in the supply voltage that the chip detects and answers with a
reset, before its logic misbehaves. The reset reason says so (`SysBrownOut`); a weak
USB supply under Wi-Fi's bursts is the usual cause. (Chapter 23)

**`build-std`.** Cargo's `-Zbuild-std` option, which compiles `core` and `alloc` from
source for a target that has no prebuilt copy. The S3's Xtensa target needs it; the
S31's RISC-V target does not. (Chapter 1, Appendix A)

**Capacitive touch controller.** A chip under a panel's glass that measures the
glass's capacitance at a grid of electrodes, finds the fingers on it and reports
their positions over I²C, such as the GT911, CST820, CST9220 and FT5x06.
(Chapter 15)

**Carrier board.** The board a chip's module sits on, with its own parts (panel,
touch, codecs), to which further boards plug in. In Chapter 24 the board model of the
carrier, `waveshare-lcd4b` or `mosaico`, is wrapped by `lab-board`, which adds the sensor
board. (Chapter 24)

**Chip select (CS).** The SPI line that tells one device on a shared bus that the
transfer is for it. (Chapter 11)

**CIE 1931 lightness (L\*).** A scale of brightness as people see it, from 0 to 100,
with a formula for the light each level needs: half the lightness takes about 18 % of
the power. Dimming along it looks even; dimming in even duty steps does not.
(Chapter 12)

**CLIC.** The Core-Local Interrupt Controller of the S31's RISC-V cores, with
interrupt levels and a threshold below which interrupts wait. (Chapter 4)

**Codegen unit.** A piece of a crate that the compiler optimizes and generates code
for on its own, in parallel with the others. More units build faster; one unit lets
the optimizer see the whole crate, for smaller and faster code. (Chapter 26)

**Crash record.** A note of what ended the last run (a panic, a stalled task, its
boot and time), written to memory that a reset keeps and read at the next boot. (Chapter
23)

**CRC (cyclic redundancy check).** A checksum computed by polynomial division, which
catches every single-bit error and every burst of errors up to its width. CRC-32 is the
one of Ethernet and zip files. (Chapter 23)

**Critical section.** A stretch of code during which nothing else can run on the data
it touches: interrupts are masked, and on two cores a lock is taken as well. The
`critical-section` crate provides it, and its `Mutex` wraps data that only a critical
section may reach. (Chapter 4)

**D/C (data/command).** A display's extra pin beside SPI's: low, the byte is a
command; high, a parameter or a pixel. QSPI panels such as the CO5300 have none and
put the command in the transaction's address phase instead. (Chapter 11)

**dBFS.** Decibels relative to full scale: `20 log10(level / full scale)`. Doubling an
amplitude adds about 6 dB. (Chapter 13)

**DCS (Display Command Set).** MIPI's set of commands shared by most small panel
controllers: sleep out, display on, the window (CASET, RASET), memory write (RAMWR),
memory access order (MADCTL) and pixel format (COLMOD). (Chapter 11)

**Debouncing.** Ignoring the rapid bounces a mechanical button makes for a few
milliseconds after it is pressed, so one press counts once. (Chapter 3)

**Detent.** One click of a rotary encoder's shaft, usually one full quadrature cycle:
four counts when every edge of both lines is counted. (Chapter 12)

**defmt.** A logging framework that sends compact indexes instead of formatted
strings and formats them on the host. Smaller and faster than `log`. (Chapter 7)

**Deep sleep.** A power state in which everything but the RTC domain is off, drawing
microamps; the wake is a reset, after which `main` starts over. (Chapter 23)

**Determinism.** In the emulator, the property that the same image, flags and script
produce the same output, down to the instruction count. Golden files rely on it.
(Chapter 10)

**DMA (direct memory access).** Hardware that moves data between memory and a
peripheral without the CPU, which only sets up the transfer and is told when it ends.
(Chapter 11)

**DMA-capable memory.** Memory a DMA engine can reach. On these chips not every
region qualifies, so buffers for DMA are placed on purpose. (Chapter 8)

**DMA descriptor.** A small structure in RAM that tells a DMA engine where a buffer
is, how long it is and what comes next. Chains of descriptors describe large or
scattered buffers. (Chapter 11)

**Double buffering.** Drawing into a back buffer while the panel shows the front one,
and swapping the two between scans, so the panel only ever shows finished frames.
(Chapter 14)

**Download mode.** The mask ROM's mode for writing flash: started when GPIO 0 is low
at reset on the S3 (the BOOT button), it takes espflash's commands over a serial port
instead of running the firmware. (Chapter 26)

**DPI (RGB) panel.** A display driven by a parallel bus of color lines plus clock and
sync signals, refreshed continuously from a framebuffer, as on `waveshare-lcd4b`. The
S3 drives it with LCD_CAM. (Chapter 14)

**EOF (DMA).** The "end of frame" flag of a DMA descriptor: when the engine finishes a
descriptor with it set, it raises its EOF interrupt and records the descriptor's
address. Chapter 14 sets it on the last descriptor of each bounce block. (Chapter 14)

**Draw buffer.** The memory LVGL renders into: a few rows of the panel, two of them so
that one is rendered while the other goes to the panel. (Chapter 16)

**Driver crate.** A crate that implements a device's protocol over the
`embedded-hal` traits, so it runs on any chip whose HAL implements them, on a mock,
and in the emulator. (Chapter 9)

**Duty cycle.** The fraction of each PWM period that the output is high. (Chapter 12)

**eFuse.** A one-time programmable bit inside the chip, 0 until burned to 1 and never
back. eFuses hold the MAC address, the chip's revision and calibration, and the
settings of secure boot and flash encryption, with their keys. (Chapter 26)

**Embassy executor.** The part of Embassy that runs async tasks: it polls a task when
its waker says it can make progress and sleeps the core when no task can. (Chapter 5)

**`embassy-net`.** Embassy's TCP/IP stack, built on smoltcp: DHCP, DNS, TCP and UDP
sockets as async APIs. (Chapter 18)

**`embedded-graphics`.** A pure-Rust drawing library: shapes, text and images on any
display that implements its `DrawTarget` trait. (Chapter 11, Appendix F)

**`embedded-hal`.** The traits a HAL implements and a driver uses: digital pins,
delays, I²C, SPI. `embedded-hal-async` adds their async forms. (Chapter 9)

**Emulated time.** The emulator's clock, derived from the instructions and cycles it
has executed, not from the host's clock. A run with `--realtime` or `--web` paces it
to wall time. (Chapter 7)

**Envelope.** A gain that shapes a tone over time, rising from zero at its start and
falling at its end, so the speaker does not click. (Chapter 13)

**esp-alloc.** The crate that provides the global heap allocator for esp-hal
programs, with regions in internal RAM and PSRAM. (Chapter 8)

**esp-hal.** Espressif's `no_std` hardware abstraction layer for its chips, the HAL
every program in the book is built on. (Chapter 1)

**esp-radio.** The crate that drives the chips' Wi-Fi and Bluetooth radios from Rust,
through Espressif's binary radio libraries. Formerly esp-wifi. (Chapter 18)

**esp-rtos.** The scheduler and Embassy time driver for esp-hal programs, started
with `esp_rtos::start` or `#[esp_rtos::main]`. Formerly part of esp-hal-embassy.
(Chapter 5)

**espflash.** The tool that writes images and flashes boards; the book uses its
`save-image --merge` to build the flash image esp32sim boots. (Chapter 1)

**espup.** The installer for Espressif's Rust fork and GCC, which the S3 needs.
(Appendix A)

**Executor.** The loop that runs futures: it polls those that are ready and waits for
a wake-up when none is. (Chapter 5)

**Exponential moving average.** A filter that moves its output a fixed fraction of the
way towards each new sample; with a fraction of `1 / 2^n`, a shift. (Chapter 13)

**Fault injection.** Testing how a program handles a failure by causing it on
purpose: in the book, device models a test writes that miss their address or answer
wrongly, or that it unplugs while the firmware runs. (Chapter 10)

**Flash encryption.** A chip feature that keeps the flash's contents encrypted, with a key
in an eFuse that software cannot read, and decrypts them on the fly as the cache reads
them. A flash chip read off the board gives nothing useful. (Chapter 26)

**Flash XIP (execute in place).** Running code, and reading constants, straight from
external flash through the cache and the MMU, instead of copying them into RAM first.
(Chapter 2)

**Flush (LVGL).** Sending a strip that LVGL rendered to the panel. LVGL calls a flush
callback for each strip and waits until the panel has it before reusing the buffer.
(Chapter 16)

**Flyback diode.** A diode across a motor or relay coil that gives the current a path
when the switch turns off, so the coil's voltage spike does not reach the transistor
or the pin. (Chapter 12)

**Framebuffer.** A block of memory that holds one pixel value for every point of the
screen, or of the part being drawn, as Chapter 11's canvas does for one tile.
(Chapters 11 and 14)

**Future.** A Rust value that represents work not finished yet. An executor calls its
`poll` method until it returns a result. (Chapter 5)

**GATT.** The Bluetooth LE layer that organizes a device's data as services and
characteristics that a client can read, write and subscribe to. (Chapter 20)

**GDMA.** The S3's and S31's general DMA controller, shared by peripherals such as
SPI, I²S and LCD_CAM through channels. (Chapter 11)

**Gesture recognizer.** A state machine that turns a stream of touch samples, a
point or none at a time, into gestures such as a tap, a long press or a swipe.
(Chapter 15)

**GRAM.** A display controller's own frame memory, which holds the picture and shows
it until it is overwritten, so a program need send only what changed. (Chapter 11)

**Golden file.** The lines a run must print, stored in the repository. A run matches
when every line of the file appears in its output in the same order; `SIM_BLESS=1` or
`--bless` rewrites the file from a run. (Chapter 10)

**GPIO matrix and IO_MUX.** The switches that connect peripheral signals to pins: the
IO_MUX gives each pin a few direct functions, and the GPIO matrix routes almost any
signal to almost any pin. (Chapter 3)

**Half duplex.** A transfer in which data flows one way at a time. esp-hal's
half-duplex SPI methods send a command, an address, dummy clocks and data, each on one,
two or four lines. (Chapter 11)

**HAL (hardware abstraction layer).** A library that turns a chip's registers into
types and functions, so programs use drivers instead of addresses. (Chapter 1)

**`heapless`.** A crate of fixed-capacity collections (`Vec`, `String`, queues) that
live in static memory and need no allocator. (Chapter 8)

**Heartbeat.** A sign of progress that a task reports after each piece of useful work,
which a supervisor collects before it feeds the watchdog. (Chapter 23)

**Host test.** A test that runs on your computer with `cargo test`, for the logic
crates and for whole firmware booted in esp32sim as a library. (Chapter 10)

**I²C.** A two-wire bus (clock and data) on which a controller talks to devices by
7-bit address. Most of the book's sensors use it. (Chapter 9)

**I²S.** A serial bus for audio samples, with a bit clock, a word-select line and
data. (Chapter 13)

**Interrupt.** A hardware signal that stops what a core is doing to run a handler,
then resumes it. (Chapter 4)

**Interrupt line (touch).** A touch controller's INT output, which it pulls low
when it has a report, so the program can wait on the pin instead of polling the
bus. (Chapter 15)

**Interrupt executor.** An Embassy executor that runs its tasks from a software
interrupt at a chosen priority, so they preempt tasks on the ordinary executor.
esp-rtos provides `InterruptExecutor`. (Chapter 22)

**Interrupt matrix.** The block that routes each peripheral's interrupt source to an
interrupt line of a core. (Chapter 4)

**I/O expander.** A chip that adds GPIO pins over I²C, such as the TCA9554: its
outputs follow a register the controller writes. On `waveshare-lcd4b` three of them
carry the panel's command bus. (Chapter 14)

**IRAM and DRAM.** The S3's internal SRAM as seen from its instruction bus and from
its data bus. Code that must not wait for flash goes to IRAM (`#[ram]`). (Chapter 2)

**LCD_CAM.** The S3's peripheral for parallel displays (RGB/DPI and i8080) and
cameras. esp-hal 1.2.3 has no such driver for the S31. (Chapter 14)

**LEDC.** The LED controller: PWM channels with configurable frequency and
resolution, and hardware fades. (Chapter 12)

**Light sleep.** A power state in which the clocks stop and the CPU pauses, with RAM
and peripherals kept; a wake source resumes the program where it stopped. (Chapter 23)

**Linker script.** The file that tells the linker which memory regions exist and
which sections of the program go into each. esp-hal provides one per chip.
(Chapter 2)

**Lock-step comparison.** Running the same program on a chip and in an emulator one
instruction at a time and comparing the registers after each, to find the first
instruction where they disagree. esp32sim does it for the S3 over JTAG. (Chapter 26)

**Logic crate.** A `no_std` crate with a chapter's chip-independent code, built for
the chip and tested on the host. (Chapter 10)

**LTO (link-time optimization).** Optimizing across crates when the program is linked,
so a function from one crate can be inlined into another and unused code dropped. The
book's release profile uses `lto = "fat"`. (Chapter 26)

**LVGL.** A C library for embedded user interfaces: a widget tree, styles, layouts,
input devices and a renderer that draws only what changed. (Chapter 16)

**MADCTL.** The DCS command that sets a panel's memory access order: rotation,
mirroring, and whether the glass takes red or blue first. (Chapter 11)

**Mask ROM.** The code fixed in a chip at manufacture, the first thing that runs
after reset. It loads the second-stage bootloader and offers library routines.
esp32sim runs the real ROM. (Chapter 2)

**MCPWM.** The motor-control PWM peripheral, for motor and power-stage signals with
dead time and synchronization. (Chapter 12)

**Median filter.** A filter that outputs the middle value of the last few samples, so
a single spike never gets through. (Chapter 13)

**MEMS microphone.** A small silicon microphone with a digital output: I²S (24-bit
samples in 32-bit slots, such as the INMP441) or PDM. (Chapter 13)

**MMU (memory management unit).** Here, the table that maps pages of external flash
and PSRAM into the chip's address space behind the cache. (Chapter 2)

**Mock.** A stand-in for a bus or a device that implements the same trait, checks
every call against a list of expected transactions, and answers as the list says.
`embedded-hal-mock` provides them. (Chapter 10)

**Mutex (async).** embassy-sync's `Mutex`, which a task can hold across `.await`
points and wait for without blocking the executor. (Chapter 6)

**`no_std`.** A Rust crate that uses `core` (and perhaps `alloc`) but not `std`,
because there is no operating system to provide files, threads or a heap. (Chapter 2)

**OTA (over-the-air) update.** A new firmware received over the network and written
into the other of two application slots, which the bootloader starts at the next
boot once the OTA data selects it. (Chapter 23)

**OTA data (`otadata`).** The partition that tells ESP-IDF's bootloader which OTA slot
to start: two entries, each with a sequence number, a state and a CRC; the valid entry
with the higher sequence number wins. (Chapter 23)

**oxivgl.** The Rust bindings to LVGL 9 the book uses, with a flush pipeline for
esp-hal on both chips and an SDL2 backend for the desktop. (Chapter 16)

**PAC (peripheral access crate).** A crate generated from the chip's register
description, with one type per peripheral and a method per register field. esp-hal
is built on it. (Chapter 3)

**Panic handler.** The function a `no_std` program must provide that runs when code
panics; esp-backtrace prints a backtrace and halts or resets. (Chapter 2)

**Partition table.** The table at flash offset 0x8000 that divides the rest of flash
into named partitions: applications, data, OTA slots. (Chapters 2 and 21)

**PBKDF2.** The key derivation WPA2-Personal applies to a passphrase: 4,096 rounds of
HMAC-SHA1 with the network's name as the salt. It runs at every join that starts from
the passphrase, and on the emulated S3 it holds the core for half a second.
(Chapter 25)

**PCNT (pulse counter).** A peripheral that counts edges on its inputs in hardware,
including the two phases of a rotary encoder. (Chapter 12)

**PDM (pulse-density modulation).** A one-bit stream whose density of ones follows the
signal, sent by many microphones; a filter turns it into samples, in hardware on the
S3's I2S0. (Chapter 13)

**Peripheral singleton.** A value that stands for one peripheral and exists exactly
once, handed out by `esp_hal::init` in `Peripherals`. Owning it is the right to use
the hardware. (Chapter 3)

**Phase accumulator.** A counter whose range is one turn of a circle, advanced by a
fixed step per sample; its top bits index a sine table, giving a tone at any
frequency. (Chapter 13)

**PIE.** The SIMD instruction extension of Espressif's cores, used by esp-dsp and
esp-dl. (Appendix D)

**Preemption.** Interrupting a running task to run a more urgent one. Embassy's
ordinary executor is cooperative and does not preempt; interrupt executors do.
(Chapter 22)

**Property test.** A test that states what must hold for every input and lets a
library (`proptest`) generate inputs, then shrink any failing one to a minimal case.
(Chapter 10)

**Porch.** The idle pixel clocks before and after a line's visible pixels (back and
front porch), or the idle lines before and after a frame's. With the sync pulses they
make up an RGB panel's blanking. (Chapter 14)

**PSRAM.** External RAM on the module or in the chip's package, larger and slower than
internal SRAM, reached through the cache. It holds framebuffers and large heaps.
(Chapter 8)

**Pulse code.** One 32-bit word of the RMT's memory: two halves, each a level and a
length in ticks. A length of zero ends the transmission. (Chapter 12)

**PWM (pulse-width modulation).** A square wave whose duty cycle sets an average
level: LED brightness, motor speed. (Chapter 12)

**QSPI (quad SPI).** SPI with four data lines instead of one, used by flash, PSRAM
and AMOLED panels such as the CO5300. (Chapters 11 and 14)

**Quadrature encoder.** A sensor with two switches a quarter cycle apart, so the order
in which they change gives the direction of rotation. The `atech14` knob is one.
(Chapter 12)

**Raw mutex.** The lock kind an embassy-sync primitive is built on:
`CriticalSectionRawMutex` is safe from interrupts and other cores, `NoopRawMutex` only
within one executor. (Chapter 6)

**Reclaimed RAM.** The internal RAM the second-stage bootloader used, free once the
application runs: about 72 KiB on the S3 and 64 KiB on the S31.
`#[esp_hal::ram(reclaimed)]` places a static there, such as a heap. (Chapter 25)

**Repeated start.** An I²C start condition sent without a stop before it, so a
register address write and the following read form one transaction. (Chapter 9)

**Reproducible build.** A build that gives the same bytes from the same source, whenever
and wherever it runs. Timestamps stand in the way; the `SOURCE_DATE_EPOCH` convention
fixes them. (Chapter 26)

**Reset reason.** The cause of the last reset (power-on, watchdog, software, panic),
which the chip records and the firmware reads at start-up. (Chapter 23)

**Retained mode.** A UI library that keeps the widgets it shows and redraws what
changed, as LVGL and a browser's DOM do; `embedded-graphics` is immediate mode, where
nothing is kept. (Chapter 16)

**RGB565.** A pixel format with 5 bits of red, 6 of green and 5 of blue, two bytes
per pixel, sent to SPI panels high byte first. (Chapters 11 and 14)

**RMS (root mean square).** The square root of the mean of the squares of a block of
samples: the level of a steady signal of the same power. For a sine, its peak over √2.
(Chapter 13)

**RMT (remote control transceiver).** A peripheral that sends and receives precisely
timed pulse trains, used for WS2812 LEDs. (Chapter 12)

**Rollback.** Going back to the previous firmware when a new one fails: an image on
trial that does not confirm itself is marked invalid, and the bootloader starts the
other slot. (Chapter 23)

**RTC fast memory.** A few kilobytes of RAM in the RTC domain (LP memory on the S31).
esp-hal's start-up code clears what is placed there with
`#[esp_hal::ram(unstable(rtc_fast, persistent))]` only after a power-on, so it keeps
data through a reset. (Chapter 23)

**Safe mode.** A reduced start that a device chooses after repeated crashes: it leaves
out the part that keeps failing and keeps what it needs to receive a fix. (Chapter 23)

**Sample rate.** How many samples a second a converter or a stream takes; it can
represent only frequencies below its half. (Chapter 13)

**SAR ADC.** A successive-approximation converter, which finds a voltage one bit at a
time by comparing it with halves of the remaining range. (Chapter 13)

**Script (esp32sim).** A file of actions at emulated times, such as `press`,
`knob` and `touch x y 1|0`, passed with `--script`. `sim-harness`'s `TouchScript`
writes touch scripts from strokes, presses and swipes. (Chapters 3 and 15,
Appendix E)

**Secure boot.** A chip feature that starts only signed software: the mask ROM checks the
bootloader's signature and the bootloader the application's, against a digest of a
public key burned into eFuses. (Chapter 26)

**Socket board.** esp32sim's `--board socket:PATH` (or `tcp:HOST:PORT`): a board
implemented by a program in another process, which exchanges GPIO levels and UART
bytes with the emulator over newline-separated JSON and promises how long it will stay
quiet, so emulated time stays deterministic. Chapter 24's `lab-heater` is one. The S3,
the classic ESP32 and the C6 take one. (Chapter 24, Appendix E)

**Spawner.** The handle with which code starts Embassy tasks on an executor.
(Chapter 5)

**SPI.** A synchronous serial bus with a clock, data out, data in and a chip select
per device, faster than I²C. (Chapter 11)

**`SpiBus` and `SpiDevice`.** `embedded-hal`'s two SPI traits: the bus is the clock
and data lines, the device is one device on a bus, whose `transaction` asserts its
chip select around a list of operations. Drivers take an `SpiDevice`. (Chapter 11)

**Stack guard.** A word near the end of the main stack that the firmware watches,
so that an overflow stops the program where it happens instead of corrupting the data
below. esp-hal sets one with a watchpoint by default. (Chapter 25)

**`static_cell`.** A crate whose `StaticCell` gives a value a `'static` lifetime,
initialized once at run time, without `unsafe` in your code. (Chapter 5)

**Strapping pin.** A pin whose level the chip samples at reset to decide how to boot: on
the S3, GPIO 0 and GPIO 46 choose between flash and download mode, and GPIO 45 the
flash's supply voltage. Anything connected to one takes part in every boot.
(Chapter 26)

**Stride.** The number of bytes from the start of one row of a framebuffer to the
start of the next: the width times the bytes per pixel, or more if rows are padded.
(Chapter 14)

**Supervisor (watchdog).** The one task that feeds the watchdog, and only while every
watched task has reported a heartbeat within its limit. (Chapter 23)

**SYSTIMER.** The system timer of the newer ESP32 chips: a 52-bit counter with alarm
comparators. (Chapter 4)

**Task (Embassy).** An `async fn` marked `#[embassy_executor::task]`, with storage
fixed at compile time, run by an executor. (Chapter 5)

**TE (tearing effect) signal.** A line from a display controller that marks when it
is not reading the part of its memory being written, so a frame can be sent without a
visible tear. (Chapter 14)

**Tearing.** A visible split in a frame, when the panel shows part of an old frame
and part of a new one. (Chapter 14)

**Timer group (TIMG).** A peripheral with general-purpose timers and a watchdog.
esp-rtos runs Embassy's time on TIMG0 in the book's programs. (Chapters 4 and 5)

**Timer handler (LVGL).** `lv_timer_handler`, the one function that runs LVGL's due
timers (the refresh, the input read, animations) and says when to call it next.
(Chapter 16)

**Touch slop.** How far a finger may drift from where it landed and still count as
in place, so that a tap or a long press survives the jitter of a real finger.
(Chapter 15)

**Touch transform.** The scaling, axis swap and mirroring that turn a touch
controller's coordinates into the display's, for its resolution and the picture's
rotation. (Chapter 15)

**Typestate.** Encoding a peripheral's state in its type, so using it in the wrong
state is a compile error rather than a runtime bug. (Chapter 3)

**UART.** An asynchronous serial port with transmit and receive lines and no clock.
(Chapter 7)

**Update marker.** The Lab Monitor's note, in a flash sector of its own, that an
update has just selected a slot. Written before the OTA data, it lets the next boot
treat that slot as new even if the power failed before its state was written.
(Chapter 25)

**USB-Serial-JTAG.** The S3's and S31's built-in USB device that appears on the host
as a serial port and a JTAG adapter. esp-println prints the book's console there.
(Chapter 1)

**Virtual access point.** esp32sim's emulated Wi-Fi network (`--wifi`), with DHCP,
DNS, SNTP and NAT to the host's network. (Chapter 18)

**Waker.** The handle a future gives to whatever will make it ready, such as an
interrupt handler, which calls it to tell the executor to poll the task again.
(Chapter 5)

**Window (display).** The rectangle of a panel's memory that the next memory write
fills, set with CASET and RASET. (Chapter 11)

**Watchdog.** A timer that resets the chip unless the firmware feeds it in time, so
a stuck program recovers. The RTC watchdog has four stages, each with a timeout and an
action, from an interrupt to a reset of the whole chip. (Chapter 23)

**Watchpoint.** A debug register that stops the CPU when an address is read or
written. The S3's core has two; esp32sim keeps their settings but does not check them
at the book's revision. (Chapter 25)

**WS2812.** An addressable RGB LED that takes its color as a timed pulse train,
chained so one pin drives many. (Chapter 12)
