# Appendix G · Glossary

Short definitions of the terms the book uses, with the chapter that explains each one.
Names in `code` are Rust items, crates or esp32sim flags; the chapter gives the details
and the version they belong to. The entries are in alphabetical order word by word,
ignoring case, punctuation, code formatting and a term's expansion in parentheses, so
`.data` comes under D and `esp-hal` before `espflash`.

**ACK and NACK.** The acknowledge bit an I²C device sends after every byte: low
(ACK) means "received", high (NACK) means "no" or "nobody here". A NACK on the address
byte is how a driver learns that a device is missing. (Chapter 9)

**Active low.** A signal that means "on" when it is low. A button wired to ground, with
a pull-up holding the pin high, reads low while pressed, as the `atech14` buttons do.
(Chapter 3)

**ADC (analog-to-digital converter).** The peripheral that turns a voltage on a pin
into a number, 12 bits on the S3. Attenuation sets the input range, and calibration
maps counts to millivolts. (Chapter 13)

**Address pin (I²C).** A pin on a device that selects one of its few possible bus
addresses, tied to ground or the supply on the board: the INA226's A0 and the
AMG8833's AD_SELECT. It is how two boards' parts that share a default address fit on
one bus. (Chapters 9 and 24)

**Advertising (BLE).** A peripheral's periodic broadcasts, at most 31 bytes each, that
say it exists and what it offers, such as a service UUID, so that a central can find it
and connect. (Chapter 20)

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

**ATT (Attribute Protocol).** The BLE protocol that reads and writes a server's
attributes by handle and carries its notifications and indications. GATT is the
convention on top of it. (Chapter 20)

**Attenuation (ADC).** The scaling in front of an ADC that sets its input range: on
the S3, from about 950 mV at 0 dB to about 3.1 V at 12 dB. (Chapter 13)

**Backpressure.** What a bounded queue does when it is full: the sender waits, or its
message is refused, instead of memory growing without limit. (Chapter 6)

**Backtrace.** The list of function calls that led to a panic, printed by
esp-backtrace and turned into function names with the program's ELF. (Chapters 2
and 7)

**Board-support crate.** A crate that holds what one board has (its pins, panel,
touch, buses and extra parts) behind the same names as its siblings', so that the
firmware picks a board with one feature and has no `cfg` of its own. The Lab Monitor
has `bsp-lcd4b` and `bsp-mosaico`. (Chapter 25)

**`BoardModel`.** The trait in esp32sim's `esp-soc` crate that a board implements:
it receives what the emulated chip drives (GPIO levels, SPI transfers, panel frames)
and supplies what the board's parts send back, such as the devices on its I²C buses,
input edges and touches. (Chapter 24)

**Bootloader (second-stage).** The program the mask ROM loads from flash, at `0x0` on
the S3 and `0x2000` on the S31. It reads the partition table, checks the application
image and maps it into memory through the MMU. The book uses the one espflash writes.
(Chapter 2)

**Bounce buffer.** A small block of internal RAM that the DMA reads instead of PSRAM,
so that an RGB panel's pixels always arrive on time; the CPU refills it from the
framebuffer in PSRAM a few lines at a time. (Chapter 14)

**Breakout board.** A small board that carries one part, such as a sensor, with its
pull-ups and supply parts, and brings its pins out to headers for wiring. The book's
board runs also used a breakout for the chip's module, which puts a status LED on every
GPIO. (Chapter 9, Appendix I)

**Brown-out.** A dip in the supply voltage that the chip detects and answers with a
reset, before its logic misbehaves. The reset reason says so (`SysBrownOut`); a weak
USB supply under Wi-Fi's bursts is a common cause. (Chapter 23)

**`build-std`.** Cargo's `-Zbuild-std` option, which compiles `core` and `alloc` from
source for a target that has no prebuilt copy. The S3's Xtensa target needs it; the
S31's RISC-V target does not. (Chapter 1, Appendix A)

**Busy waiting.** Waiting by spinning in a loop until time has passed or a condition
holds, as esp-hal's `Delay` does: the core does nothing else meanwhile and never sleeps.
(Chapter 3)

**Cache write-back.** Pushing data the CPU wrote through the cache out to PSRAM, so that
a DMA engine, which reads PSRAM directly, sees it. Without it a panel can show stale
lines of a framebuffer. (Chapter 14)

**Cancel safety.** The property of a future that can be dropped before it completes
without losing data or leaving an operation half done. `select` drops the losers, so
every future in it should be cancel-safe; embedded-tls does not promise it for its
reads. (Chapters 5 and 19)

**Capacitive touch controller.** A chip under a panel's glass that measures the
glass's capacitance at a grid of electrodes, finds the fingers on it and reports
their positions over I²C, such as the GT911, CST820, CST9220 and FT5x06.
(Chapter 15)

**Carrier board.** The board a chip's module sits on, with its own parts (panel,
touch, codecs), to which further boards plug in. In Chapter 24 the board model of the
carrier, `waveshare-lcd4b` or `mosaico`, is wrapped by `lab-board`, which adds the
sensor board. (Chapter 24)

**CCCD (Client Characteristic Configuration Descriptor).** The descriptor (`0x2902`) of
a characteristic in which a client turns notifications on, by writing 1 into it.
(Chapter 20)

**Central and peripheral (BLE).** The two roles in a connection: the central, such as a
phone, scans and connects; the peripheral advertises and serves its data, as the Lab
Monitor does. (Chapter 20)

**Channel (embassy-sync).** A queue of fixed capacity between tasks: a sender waits when
it is full and a receiver when it is empty, so nothing grows without limit. (Chapter 6)

**Characteristic (BLE).** One value in a GATT service, with a UUID, properties (read,
write, notify) and descriptors, such as Temperature (`0x2A6E`) in Environmental Sensing.
(Chapter 20)

**Chip select (CS).** The SPI line that tells one device on a shared bus that the
transfer is for it. (Chapter 11)

**CIE 1931 lightness (L\*).** A scale of brightness as people see it, from 0 to 100,
with a formula for the light each level needs: half the lightness takes about 18 % of
the power. Dimming along it looks even; dimming in even duty steps does not.
(Chapter 12)

**CLIC.** The Core-Local Interrupt Controller of the S31's RISC-V cores, with
interrupt levels and a threshold below which interrupts wait. (Chapter 4)

**Codec (audio).** A chip that converts between digital samples and analog sound, such
as the ES8311 on `waveshare-lcd4b` and the Mosaico: set up over I²C, fed over I²S.
(Chapters 13 and 25)

**Codegen unit.** A piece of a crate that the compiler optimizes and generates code
for on its own, in parallel with the others. More units build faster; one unit lets
the optimizer see the whole crate, for smaller and faster code. (Chapter 26)

**Cooperative scheduling.** Scheduling in which a task gives up the core only at its
`.await` points, so a task that computes for long without awaiting delays every other
task on its executor. Embassy's executors are cooperative. (Chapters 5 and 22)

**CPU exception.** The CPU's refusal to complete an instruction, such as a load from
an address with no memory behind it (`LoadProhibited`) or an illegal instruction.
esp-hal's exception handler turns it into a panic, so esp-backtrace reports it as one.
(Chapter 7)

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

**`.data` and `.bss`.** The sections that hold statics: `.data` those with an initial
value, copied from flash into RAM at start-up, and `.bss` those that start at zero,
cleared at start-up and stored in the image as only a size. (Chapter 2)

**Data race.** Two flows of control, such as `main` and an interrupt handler, reaching
the same memory without synchronization while at least one writes. Safe Rust rules it
out; `static mut` lets it back in. (Chapter 4)

**dBFS.** Decibels relative to full scale: `20 log10(level / full scale)`. Doubling an
amplitude adds about 6 dB. (Chapter 13)

**DCS (Display Command Set).** MIPI's set of commands shared by most small panel
controllers: sleep out, display on, the window (CASET, RASET), memory write (RAMWR),
memory access order (MADCTL) and pixel format (COLMOD). (Chapter 11)

**Debouncing.** Ignoring the rapid bounces a mechanical button makes for a few
milliseconds after it is pressed, so one press counts once. (Chapter 3)

**Deep sleep.** A power state in which everything but the RTC domain is off, drawing
microamps; the wake is a reset, after which `main` starts over. (Chapter 23)

**defmt.** A logging framework that sends compact indexes instead of formatted
strings and formats them on the host. Smaller and faster than `log`. (Chapter 7)

**Detent.** One click of a rotary encoder's shaft, usually one full quadrature cycle:
four counts when every edge of both lines is counted. (Chapter 12)

**Determinism.** In the emulator, the property that the same image, flags and script
produce the same output, down to the instruction count. Golden files rely on it.
(Chapter 10)

**Device model.** The emulator's stand-in for a part on a board, such as a sensor, a
panel or a codec, which answers the chip's bus traffic as the real part would. A test
can hold one and change it. (Chapters 10 and 24)

**DHCP.** The protocol by which a station gets its IP address, gateway and DNS server
from the network. embassy-net has a client; the Lab Monitor's setup access point serves
addresses with edge-dhcp. (Chapter 18)

**DMA (direct memory access).** Hardware that moves data between memory and a
peripheral without the CPU, which only sets up the transfer and is told when it ends.
(Chapter 11)

**DMA-capable memory.** Memory a DMA engine can reach. On these chips not every
region qualifies, so buffers for DMA are placed on purpose. (Chapter 8)

**DMA descriptor.** A small structure in RAM that tells a DMA engine where a buffer
is, how long it is and what comes next. Chains of descriptors describe large or
scattered buffers. (Chapter 11)

**DNS.** The protocol that turns a host name, such as a broker's, into an IP address.
(Chapter 18)

**Double buffering.** Drawing into a back buffer while the panel shows the front one,
and swapping the two between scans, so the panel only ever shows finished frames.
(Chapter 14)

**Download mode.** The mask ROM's mode for writing flash: started when GPIO 0 is low
at reset on the S3 (the BOOT button), it takes espflash's commands over a serial port
instead of running the firmware. (Chapter 26)

**Draw buffer.** The memory LVGL renders into: a few rows of the panel, two of them so
that one is rendered while the other goes to the panel. (Chapter 16)

**Driver crate.** A crate that implements a device's protocol over the
`embedded-hal` traits, so it runs on any chip whose HAL implements them, on a mock,
and in the emulator. (Chapter 9)

**Driver mode (`Blocking` and `Async`).** The type parameter of an esp-hal driver,
as in `I2c<'d, Blocking>`, that says which methods it has. A driver starts blocking;
`into_async()` adds the `_async` methods and binds the peripheral's interrupt. Async
drivers are not `Send`, so a task on another executor is handed the blocking one.
(Chapters 9 and 22)

**Duty cycle.** The fraction of each PWM period that the output is high. (Chapter 12)

**eFuse.** A one-time programmable bit inside the chip, 0 until burned to 1 and never
back. eFuses hold the MAC address, the chip's revision and calibration, and the
settings of secure boot and flash encryption, with their keys. (Chapter 26)

**ELF.** The file format of the linked program, with its sections, symbols and debug
information. espflash turns it into a flash image; esp32sim (`--elf`) and the backtrace
decoders read its symbols. (Chapters 1 and 2)

**Embassy.** A set of crates for async embedded Rust: an executor (embassy-executor),
timers (embassy-time), channels and other primitives between tasks (embassy-sync) and
a network stack (embassy-net). esp-rtos runs its executor on these chips. (Chapter 5)

**`embassy-net`.** Embassy's TCP/IP stack, built on smoltcp: DHCP, DNS, TCP and UDP
sockets as async APIs. (Chapter 18)

**`embedded-graphics`.** A pure-Rust drawing library: shapes, text and images on any
display that implements its `DrawTarget` trait. (Chapter 11, Appendix F)

**`embedded-hal`.** The traits a HAL implements and a driver uses: digital pins,
delays, I²C, SPI. `embedded-hal-async` adds their async forms. (Chapter 9)

**Emulated time.** The emulator's clock, which advances with the instructions the core
executes and jumps forward while it sleeps, whatever the host's clock does. A run with
`--realtime` or `--web` paces it to wall time. (Chapter 7)

**Envelope.** A gain that shapes a tone over time, rising from zero at its start and
falling at its end, so the speaker does not click. (Chapter 13)

**EOF (DMA).** The "end of frame" flag of a DMA descriptor: when the engine finishes a
descriptor with it set, it raises its EOF interrupt and records the descriptor's
address. Chapter 14 sets it on the last descriptor of each bounce block. (Chapter 14)

**Erase (flash).** Setting a whole 4,096-byte sector of NOR flash back to `0xff`, the
only way back to ones once programming has turned them into zeros. Erasing is slow, and
each sector survives a limited number of erases. (Chapter 21)

**esp-alloc.** The crate that provides the global heap allocator for esp-hal
programs, with regions in internal RAM and PSRAM. (Chapter 8)

**esp-backtrace.** The crate that provides the panic handler of the book's programs:
it prints the panic's message and a backtrace with esp-println, then halts, or calls
hooks of your own that record the crash and restart the chip. (Chapters 2, 7 and 23)

**esp-bootloader-esp-idf.** The crate that fits an esp-hal program to ESP-IDF's
bootloader: the app descriptor, the linker scripts for that memory layout, and access
to the partition table and the OTA data. (Chapters 2, 21 and 23)

**esp-hal.** Espressif's `no_std` hardware abstraction layer for its chips, the HAL
every program in the book is built on. (Chapter 1)

**ESP-IDF.** Espressif's C framework for its chips, with FreeRTOS, drivers and network
stacks; `esp-idf-hal` and `esp-idf-svc` give Rust `std` on top of it. The book uses only
its second-stage bootloader and its image and partition formats. (Chapter 1, Appendix C)

**ESP-Mosaico.** Espressif's ESP32-S31 development board, with a round 480×480 AMOLED,
touch, motion sensors, a battery gauge and an audio codec. esp32sim models it as
`--board mosaico`, the S31's only board. (Chapter 1, Appendix D)

**esp-println.** The crate behind the console of the book's programs: its `println!`
and its logger for `log` print on USB-Serial-JTAG or UART0, and it reads the log level
from `ESP_LOG` when it is compiled. (Chapters 1 and 7)

**esp-radio.** The crate that drives the chips' Wi-Fi and Bluetooth radios from Rust,
through Espressif's binary radio libraries. Formerly esp-wifi. (Chapter 18)

**esp-rtos.** The scheduler, Embassy executors and Embassy time driver for esp-hal
programs, started with `esp_rtos::start` or `#[esp_rtos::main]`. It absorbed the older
esp-hal-embassy. (Chapter 5, Appendix C)

**esp32sim.** The open-source emulator of Espressif's ESP32 family, written in Rust,
that runs nearly every program in the book from the chip's mask ROM: as a command-line
program, in a browser and as a library. (Chapter 1, Appendix E)

**espflash.** The tool that writes images and flashes boards; the book uses its
`save-image --merge` to build the flash image esp32sim boots, and `flash --monitor` to
write a board and show its console. (Chapters 1 and 26)

**espup.** The installer for Espressif's Rust fork and GCC, which the S3 needs.
(Appendix A)

**Executor (Embassy).** The loop that runs async tasks: it polls a task when its waker
says the task can make progress, and puts the core to sleep until an interrupt when no
task can. esp-rtos provides Embassy's executors on these chips. (Chapter 5)

**Exponential moving average.** A filter that moves its output a fixed fraction of the
way toward each new sample; with a fraction of `1 / 2^n`, a shift. (Chapter 13)

**FAT.** The file system of SD cards, which every operating system reads.
`embedded-sdmmc` reads and writes it on the S3, and `lab-card` on the host. (Chapter 21)

**Fault injection.** Testing how a program handles a failure by causing it on
purpose: in the book, device models a test writes that miss their address or answer
wrongly, or that it unplugs while the firmware runs. (Chapter 10)

**Flash encryption.** A chip feature that keeps the flash's contents encrypted, with a
key in an eFuse that software cannot read, and decrypts them on the fly as the cache
reads them. A flash chip read off the board gives nothing useful. (Chapter 26)

**Flash image.** The bytes that go into flash: the bootloader, the partition table and
the application at their offsets. `espflash save-image --merge` writes them as one file,
which esp32sim boots. (Chapter 1)

**Flash XIP (execute in place).** Running code, and reading constants, straight from
external flash through the cache and the MMU, instead of copying them into RAM first.
(Chapter 2)

**Floating input.** An input that nothing drives and no pull sets, so it reads
whatever leakage and noise leave on it. On a board it reads anything; in the emulator,
a fixed value that differs between the chips. (Chapter 3)

**Flush (LVGL).** Sending a strip that LVGL rendered to the panel. LVGL calls a flush
callback for each strip and waits until the panel has it before reusing the buffer.
(Chapter 16)

**Flyback diode.** A diode across a motor or relay coil that gives the current a path
when the switch turns off, so the coil's voltage spike does not reach the transistor
or the pin. (Chapter 12)

**Fragmentation.** Free heap memory split into pieces too small for the allocation asked
for, so that the allocation fails although enough bytes are free in total. (Chapter 8)

**Framebuffer.** A block of memory that holds one pixel value for every point of the
screen, or of the part being drawn, as Chapter 11's canvas does for one tile.
(Chapters 11 and 14)

**Future.** A Rust value that represents work not finished yet. An executor calls its
`poll` method until it returns a result. (Chapter 5)

**GATT.** The Bluetooth LE layer that organizes a device's data as services and
characteristics that a client can read, write and subscribe to. (Chapter 20)

**GDMA.** The general DMA controller, shared by peripherals such as SPI, I²S and
LCD_CAM through channels. The S3's SPI uses a channel of its AHB GDMA (`DMA_CH0`),
the S31's one of its AXI-GDMA (`DMA_AXI_CH0`). (Chapter 11)

**Gesture recognizer.** A state machine that turns a stream of touch samples, a
point or none at a time, into gestures such as a tap, a long press or a swipe.
(Chapter 15)

**Golden file.** The lines a run must print, stored in the repository. A run matches
when every line of the file appears in its output in the same order; `SIM_BLESS=1` or
`--bless` rewrites the file from a run. (Chapter 10)

**GPIO matrix and IO_MUX.** The switches that connect peripheral signals to pins: the
IO_MUX gives each pin a few direct functions, and the GPIO matrix routes almost any
signal to almost any pin. (Chapters 3 and 9)

**GRAM.** A display controller's own frame memory, which holds the picture and shows
it until it is overwritten, so a program need send only what changed. (Chapter 11)

**HAL (hardware abstraction layer).** A library that turns a chip's registers into
types and functions, so programs use drivers instead of addresses. (Chapter 1)

**Half duplex.** A transfer in which data flows one way at a time. esp-hal's
half-duplex SPI methods send a command, an address, dummy clocks and data, each on one,
two or four lines. (Chapter 11)

**Harness line.** The comment on one of a program's first lines, `// harness: emulate
...` or `// harness: build-only`, that tells `tools/run_examples.py` which chips to
build the program for, which esp32sim flags to run it with and when the run ends. The
book's listings leave it out. (Chapters 1 and 10, Appendix E)

**HCI (Host Controller Interface).** The standard interface between a BLE host, such as
trouble-host, and a controller, such as esp-radio's: commands one way, events the other.
(Chapter 20)

**Heap.** A region of memory and an allocator that hands out pieces of it at run time
and takes them back. A `no_std` program has one only if it sets one up, with esp-alloc.
(Chapter 8)

**`heapless`.** A crate of fixed-capacity collections (`Vec`, `String`, queues) that
live in static memory and need no allocator. (Chapter 8)

**Heartbeat.** A sign of progress that a task reports after each piece of useful work,
which a supervisor collects before it feeds the watchdog. (Chapter 23)

**Host test.** A test that runs on your computer with `cargo test`, for the logic
crates and for whole firmware booted in esp32sim as a library. (Chapter 10)

**I/O expander.** A chip that adds GPIO pins over I²C, such as the TCA9554: its
outputs follow a register the controller writes. On `waveshare-lcd4b` three of its
outputs carry the panel's command bus. (Chapter 14)

**I²C.** A two-wire bus (clock and data) on which a controller talks to devices by
7-bit address. Most of the book's sensors use it. (Chapter 9)

**I²S.** A serial bus for audio samples, with a bit clock, a word-select line and
data. (Chapter 13)

**Interrupt.** A hardware signal that stops what a core is doing to run a handler,
then resumes it. (Chapter 4)

**Interrupt executor.** An Embassy executor that runs its tasks from a software
interrupt at a chosen priority, so they preempt tasks on the thread-mode executor.
esp-rtos provides `InterruptExecutor`. (Chapter 22)

**Interrupt line (touch).** A touch controller's INT output, which it pulls low
when it has a report, so the program can wait on the pin instead of polling the
bus. (Chapter 15)

**Interrupt matrix.** The block that routes each peripheral's interrupt source to an
interrupt line of a core. (Chapter 4)

**Interrupt priority.** The level at which an interrupt handler runs: a request of a
higher level interrupts a handler of a lower one. You choose a `Priority` per handler,
`Priority1` to `Priority3` on the S3 and up to `Priority8` on the S31, and esp-hal
routes the source to match. (Chapters 4 and 22)

**IRAM and DRAM.** The S3's internal SRAM as seen from its instruction bus and from
its data bus. Code that must not wait for flash goes to IRAM (`#[ram]`). (Chapter 2)

**JTAG.** The debug port through which a debugger stops a chip's cores, reads registers
and memory and sets breakpoints. The S3 has a JTAG adapter built into its USB port.
(Chapter 26)

**Keep-alive (MQTT).** The interval at which an MQTT client promises to send something,
pinging when it has nothing to say. A broker that hears nothing for one and a half
intervals counts the client as gone. (Chapter 19)

**`lab-board`.** The book's board model of the Lab Monitor: the carrier's model
(`waveshare-lcd4b` or `mosaico`) with the sensor board's devices on its I²C bus, and on
the S3 the product's LED ring and tilt sensor. Tests boot it through
`SimBuilder::board_model`. (Chapters 24 and 25)

**Lab Monitor.** The book's running example: a wall panel for a small lab or workshop
that senses, shows readings and alarms, connects to the network and keeps itself safe.
Chapters build its pieces, and Chapter 25 assembles it for two boards on two chips.
(Preface, Chapter 25)

**LCD_CAM.** The S3's peripheral for parallel displays (RGB/DPI and i8080) and
cameras. esp-hal 1.3 drives the S31's as well, but esp32sim does not model it, so
the book uses LCD_CAM on the S3 only. (Chapter 14)

**LEDC.** The LED controller: PWM channels with configurable frequency and
resolution, and hardware fades. (Chapter 12)

**Light sleep.** A power state in which the clocks stop and the CPU pauses, with RAM
and peripherals kept; a wake source resumes the program where it stopped. (Chapter 23)

**Linker script.** The file that tells the linker which memory regions exist and
which sections of the program go into each. esp-bootloader-esp-idf provides one per
chip, with fragments that esp-hal generates. (Chapter 2)

**Lock-step comparison.** Running the same program on a chip and in an emulator one
instruction at a time and comparing the registers after each, to find the first
instruction where they disagree. esp32sim does it for the S3 over JTAG. (Chapter 26)

**Log level.** The severity of a `log` message: error, warn, info, debug or trace.
Messages below the configured level are left out; esp-println reads the level from
`ESP_LOG` when it is compiled. (Chapter 7)

**Logic crate.** A `no_std` crate with a chapter's chip-independent code, built for
the chip and tested on the host. (Chapter 10)

**LTO (link-time optimization).** Optimizing across crates when the program is linked,
so a function from one crate can be inlined into another and unused code dropped. The
book's release profile uses `lto = "fat"`. (Chapter 26)

**`lv_conf.h`.** LVGL's configuration, a C header: which widgets and fonts are compiled
in, and the size of LVGL's memory pool. The build finds it through `DEP_LV_CONFIG_PATH`.
(Chapter 16)

**LVGL.** A C library for embedded user interfaces: a widget tree, styles, layouts,
input devices and a renderer that draws only what changed. (Chapter 16)

**MAC address.** The 48-bit hardware address of a network interface, read from the
chip's eFuses. The emulated S31 without a board has none there, so a firmware that
serves on it sets one itself. (Chapter 19)

**MADCTL.** The DCS command that sets a panel's memory access order: rotation,
mirroring, and whether the glass takes red or blue first. (Chapter 11)

**Main stack.** The stack `main` and its executor run on, from the end of `.bss` to the
end of the RAM region, so every static you add takes from it. (Chapters 2 and 25)

**Mask ROM.** The code fixed in a chip at manufacture, the first thing that runs
after reset. It loads the second-stage bootloader and offers library routines.
esp32sim runs the real ROM. (Chapter 2)

**MCPWM.** The motor-control PWM peripheral, for motor and power-stage signals with
dead time and synchronization. (Chapter 12)

**Median filter.** A filter that outputs the middle value of the last few samples, so
a single spike never gets through. (Chapter 13)

**MEMS microphone.** A small silicon microphone with a digital output: I²S (24-bit
samples in 32-bit slots, such as the INMP441) or PDM. (Chapter 13)

**`mipidsi`.** A driver crate for panel controllers that speak MIPI's DCS, such as the
ILI9341, which turns a panel into an `embedded-graphics` `DrawTarget`. (Chapter 11)

**MMU (memory management unit).** Here, the table that maps pages of external flash
and PSRAM into the chip's address space behind the cache. (Chapter 2)

**Mock.** A stand-in for a bus or a device that implements the same trait, checks
every call against a list of expected transactions, and answers as the list says.
`embedded-hal-mock` provides them. (Chapter 10)

**MQTT.** A publish-subscribe protocol: a device publishes messages on topics to a
broker, which delivers each one to every subscriber whose filter matches. The device
dials out, so it needs no inbound port. (Chapter 19)

**Mutex (async).** embassy-sync's `Mutex`, which a task can hold across `.await`
points and wait for without blocking the executor. (Chapter 6)

**NAT (network address translation).** Relaying a private network's connections to
another network as one's own. esp32sim's virtual network does it by default
(`--net nat`), so the firmware reaches the host's network. (Chapter 18)

**`no_std`.** A Rust crate that uses `core` (and perhaps `alloc`) but not `std`,
because there is no operating system to provide files, threads or a heap. (Chapter 2)

**NOR flash.** The kind of flash beside the chip: any byte can be read, programming can
only turn ones into zeros, and erasing works on whole sectors. (Chapter 21)

**Notification (BLE).** A value a GATT server sends to a client unasked, after the
client turned notifications on in the characteristic's CCCD. (Chapter 20)

**Open drain.** An output that drives only low and lets go for high, so the line's level
is whatever the rest of the circuit pulls it to. Several open-drain outputs can share a
line, as on I²C. (Chapters 3 and 9)

**OpenOCD.** The on-chip debugger that connects GDB to a chip through JTAG. Espressif's
fork has a board file for the S3's built-in adapter, `board/esp32s3-builtin.cfg`; it has
none for the S31 yet. (Chapter 26)

**OTA data (`otadata`).** The partition that tells ESP-IDF's bootloader which OTA slot
to start: two entries, each with a sequence number, a state and a CRC; the valid entry
with the higher sequence number wins. (Chapter 23)

**OTA (over-the-air) update.** A new firmware received over the network and written
into the other of two application slots, which the bootloader starts at the next
boot once the OTA data selects it. (Chapter 23)

**oxivgl.** The Rust bindings to LVGL 9 the book uses, with a flush pipeline for
esp-hal on both chips and an SDL2 backend for the desktop. (Chapter 16)

**PAC (peripheral access crate).** A crate generated from the chip's register
description, with one type per peripheral and a method per register field. esp-hal is
built on it. (Chapter 7)

**Panic handler.** The function a `no_std` program must provide that runs when code
panics; esp-backtrace prints a backtrace and halts or resets. (Chapter 2)

**Partition table.** The table at flash offset 0x8000 that divides the rest of flash
into named partitions: applications, data, OTA slots. (Chapters 2 and 21)

**PBKDF2.** The key derivation WPA2-Personal applies to a passphrase: 4,096 rounds of
HMAC-SHA1 with the network's name as the salt. It runs at every join that starts from
the passphrase, and on the emulated S3 it holds the core for half a second.
(Chapter 25)

**pcap.** The packet-capture file format that Wireshark reads. esp32sim's `--pcap`
writes every Ethernet frame the Wi-Fi station sends and receives in it. (Chapter 18)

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

**Porch.** The idle pixel clocks before and after a line's visible pixels (back and
front porch), or the idle lines before and after a frame's. With the sync pulses they
make up an RGB panel's blanking. (Chapter 14)

**postcard.** A compact binary format for serde in `no_std`: a report of the Lab Monitor
takes 21 bytes. The book uses it on the wire and for values stored in flash. (Chapters
19 and 21)

**Preemption.** Interrupting a running task to run a more urgent one. Embassy's
thread-mode executor is cooperative and does not preempt; interrupt executors do.
(Chapter 22)

**probe-rs.** A debugger and flasher written in Rust. It supports the S3, through the
same built-in adapter as OpenOCD; its 0.29.1 has no S31. (Chapter 26)

**Property test.** A test that states what must hold for every input and lets a
library (`proptest`) generate inputs, then shrink any failing one to a minimal case.
(Chapter 10)

**PSRAM.** External RAM on the module or in the chip's package, larger and slower than
internal SRAM, reached through the cache. It holds framebuffers and large heaps.
(Chapter 8)

**PubSubChannel.** embassy-sync's publish-subscribe channel: every subscriber sees every
message, with fixed numbers of publishers and subscribers. (Chapter 6)

**Pull-up and pull-down.** A resistor between a pin and the supply (pull-up) or ground
(pull-down) that sets the pin's level when nothing drives it, so an input does not
float. The chip has weak ones inside, chosen with `Pull`. (Chapter 3)

**Pulse code.** One 32-bit word of the RMT's memory: two halves, each a level and a
length in ticks. A length of zero ends the transmission. (Chapter 12)

**PWM (pulse-width modulation).** A square wave whose duty cycle sets an average
level: LED brightness, motor speed. (Chapter 12)

**QoS (MQTT).** The delivery guarantee of an MQTT message: at QoS 0 it is sent once and
may be lost; at QoS 1 it is acknowledged (PUBACK) and sent again after a reconnection
until it is, so it arrives at least once; QoS 2 adds an exchange for exactly once.
(Chapter 19)

**QSPI (quad SPI).** SPI with four data lines instead of one, used by flash, PSRAM
and AMOLED panels such as the CO5300. (Chapters 11 and 14)

**Quadrature encoder.** A sensor with two switches a quarter cycle apart, so the order
in which they change gives the direction of rotation. The `atech14` knob is one.
(Chapter 12)

**Raw mutex.** The lock kind an embassy-sync primitive is built on:
`CriticalSectionRawMutex` is safe from interrupts and other cores, `NoopRawMutex` only
within one executor. (Chapter 6)

**Reclaimed RAM.** The internal RAM the second-stage bootloader used, free once the
application runs: 64 KiB on either chip. `#[esp_hal::ram(reclaimed)]` places a static
there, such as a heap. (Chapters 8 and 25)

**Repeated start.** An I²C start condition sent without a stop before it, so a
register address write and the following read form one transaction. (Chapter 9)

**Reproducible build.** A build that gives the same bytes from the same source, whenever
and wherever it runs. Timestamps stand in the way; the `SOURCE_DATE_EPOCH` convention
fixes them. (Chapter 26)

**Reset reason.** The cause of the last reset (power-on, software, a watchdog, a
brown-out, a wake from deep sleep), which the chip records and the firmware reads at
start-up. A panic that restarts the chip shows as a software reset. (Chapter 23)

**Retained message (MQTT).** The last message of a topic that the broker keeps and gives
to every new subscriber at once, so that a topic can hold a state, such as "online",
rather than an event. (Chapter 19)

**Retained mode.** A UI library that keeps the widgets it shows and redraws what
changed, as LVGL and a browser's DOM do; `embedded-graphics` is immediate mode, where
nothing is kept. (Chapter 16)

**RGB panel.** A display driven by a parallel bus of color lines plus clock and sync
signals, refreshed continuously from a framebuffer, as on `waveshare-lcd4b`. Also
called a DPI (display pixel interface) panel; the S3 drives it with LCD_CAM.
(Chapter 14)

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

**RTC fast memory.** 8 KiB of RAM in the S3's RTC domain (LP memory on the S31). A
static marked `#[esp_hal::ram(unstable(rtc_fast, persistent))]` is zeroed by esp-hal's
start-up code after a power-on only, so it keeps its data through a reset. (Chapter 23)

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

**Secure boot.** A chip feature that starts only signed software: the mask ROM checks
the bootloader's signature and the bootloader the application's, against a digest of a
public key burned into eFuses. (Chapter 26)

**`select` and `join`.** embassy-futures' ways for one task to wait on several futures:
`select` completes with the first to finish and drops the others, `join` waits for all.
(Chapter 5)

**SendSpawner.** A spawner that other executors and cores may use, for tasks whose
arguments are `Send`. `InterruptExecutor::start` returns one, and `Spawner::make_send`
makes one. (Chapter 22)

**`sequential-storage`.** A crate that keeps a key-value map and a queue in flash by
appending items and erasing a page only when it must, so writes spread over the region
and a power cut in the middle of a write leaves the last good item readable. (Chapter
21)

**serde.** Rust's serialization framework: types derive `Serialize` and `Deserialize`,
and a format crate, such as postcard or serde-json-core, chooses the bytes. (Chapter 19)

**`SharedDevice`.** `sim-harness`'s handle on a device model that both a test and the
emulated chip hold, so that the test can change the readings, unplug the device or make
it fail while the firmware runs. (Chapter 10)

**Signal (embassy-sync).** The latest value for one waiter: a new value replaces one
that has not been taken yet. (Chapter 6)

**`sim-harness`.** The book's host crate around esp32sim's library: it builds and boots
a firmware, runs it in emulated time, waits for console lines, holds device models and
checks golden files, from `cargo test`. (Chapter 10)

**Slop (touch).** How far a finger may drift from where it landed and still count as
in place, so that a tap or a long press survives the tremor of a real finger: 12
pixels in the book's gesture recognizer. (Chapter 15)

**SNTP.** The Simple Network Time Protocol: one UDP request to a time server gives the
current time. The book writes its client by hand and tests it on the host. (Chapter 18)

**Socket board.** esp32sim's `--board socket:PATH` (or `tcp:HOST:PORT`): a board
implemented by a program in another process, which exchanges GPIO levels and UART
bytes with the emulator over newline-separated JSON and promises how long it will stay
quiet, so emulated time stays deterministic. Chapter 24's `lab-heater` is one. The S3,
the classic ESP32 and the C6 take one. (Chapter 24, Appendix E)

**Soft-AP.** A chip acting as a Wi-Fi access point that other devices join, as the Lab
Monitor's setup network does. (Chapter 18)

**Software interrupt.** An interrupt that no peripheral raises but code can. Each chip
has four, `FROM_CPU_INTR0` to `FROM_CPU_INTR3`; every interrupt executor needs one of
its own, and on the S3 esp-hal keeps two for itself. (Chapter 22)

**Spawner.** The handle with which code starts Embassy tasks on an executor.
(Chapter 5)

**SPI.** A synchronous serial bus with a clock, data out, data in and a chip select
per device, faster than I²C. (Chapter 11)

**`SpiBus` and `SpiDevice`.** `embedded-hal`'s two SPI traits: the bus is the clock
and data lines, the device is one device on a bus, whose `transaction` asserts its
chip select around a list of operations. Drivers take an `SpiDevice`. (Chapter 11)

**Stack guard.** A word near the end of the main stack, watched by a data watchpoint,
so that an overflow stops the program where it happens instead of corrupting the data
below. esp-hal sets one up by default. (Chapters 2 and 25)

**Starvation.** A task that never gets the core because others always take it first, as
thread-mode tasks while interrupt-executor tasks keep working. (Chapter 22)

**`static_cell`.** A crate whose `StaticCell` gives a value a `'static` lifetime,
initialized once at run time, without `unsafe` in your code. (Chapter 5)

**Station.** A Wi-Fi client that joins an access point, the Lab Monitor's normal mode.
(Chapter 18)

**Strapping pin.** A pin whose level the chip samples at reset to decide how to boot: on
the S3, GPIO 0 and GPIO 46 choose between flash and download mode, and GPIO 45 the
flash's supply voltage. Anything connected to one takes part in every boot.
(Chapters 3 and 26)

**Stride.** The number of bytes from the start of one row of a framebuffer to the
start of the next: the width times the bytes per pixel, or more if rows are padded.
(Chapter 14)

**Style (LVGL).** A set of properties (colors, borders, padding, fonts) that widgets add
and share. The book builds its theme from shared styles instead of setting each widget's
properties inline. (Chapter 17)

**Supervisor (watchdog).** The one task that feeds the watchdog, and only while every
watched task has reported a heartbeat within its limit. (Chapter 23)

**SYSTIMER.** The system timer of the newer ESP32 chips: a 52-bit counter with alarm
comparators. (Chapter 4)

**Task (Embassy).** An `async fn` marked `#[embassy_executor::task]`, with storage
fixed at compile time, run by an executor. (Chapter 5)

**TCP and UDP.** The two transport protocols over IP: TCP gives an ordered, reliable
byte stream over a connection; UDP sends single datagrams that may be lost. embassy-net
has sockets for both. (Chapter 18)

**TE (tearing effect) signal.** A display controller's output that pulses when its
scan enters the vertical blanking, so a write that starts then, and is faster than the
scan, stays ahead of it and does not tear. (Chapter 14)

**Tearing.** A visible split in a frame, when the panel shows part of an old frame
and part of a new one. (Chapter 14)

**Thread mode.** A core's ordinary state, outside any interrupt handler.
`#[esp_rtos::main]` runs its executor there, below every interrupt, including interrupt
executors. (Chapters 5 and 22)

**`Timer` and `Ticker`.** embassy-time's two ways to wait: a `Timer` for one wait, a
`Ticker` for a stream of ticks at a fixed period that does not drift. (Chapter 5)

**Timer group (TIMG).** A peripheral with general-purpose timers and a watchdog.
esp-rtos runs Embassy's time on TIMG0 in the book's programs. (Chapters 4 and 5)

**Timer handler (LVGL).** `lv_timer_handler`, the one function that runs LVGL's due
timers (the refresh, the input read, animations) and says when to call it next.
(Chapter 16)

**TLS.** Transport Layer Security: encryption and authentication of the server over TCP.
The book uses TLS 1.3 through embedded-tls, trusting one certificate authority. (Chapter
19)

**Touch transform.** The scaling, axis swap and mirroring that turn a touch
controller's coordinates into the display's, for its resolution and the picture's
rotation. (Chapter 15)

**Trial.** One of the experiments, T1 to T14, that checked a chapter's ground on both
chips in esp32sim before the chapter was written, such as Trial T8 for watchdogs and
sleep. A chapter names the trial a limit comes from; most of the programs are
in `code/firmware/trials/`. (Preface)

**Typestate.** Encoding a peripheral's state in its type, so using it in the wrong
state is a compile error rather than a runtime bug. (Chapter 3)

**UART.** An asynchronous serial port with transmit and receive lines and no clock.
(Chapter 1)

**`unstable` (esp-hal).** esp-hal's Cargo feature for the drivers and methods whose
API may still change in a minor release; without it, only the stable 1.x API compiles.
The book enables it for every crate. (Chapter 1, Appendix B)

**Update marker.** The Lab Monitor's note, in a flash sector of its own, that an
update has just selected a slot. Written before the OTA data, it lets the next boot
treat that slot as new even if the power failed before its state was written.
(Chapter 25)

**USB-Serial-JTAG.** The S3's and S31's built-in USB device that appears on the host
as a serial port and a JTAG adapter. esp-println prints there once a USB host has
polled the port, and on UART0 otherwise. (Chapter 1)

**USB-to-UART bridge.** A chip on many development boards, such as a CP2102 or a
CH340, that gives the computer a serial port on the chip's UART0. Its DTR and RTS lines
drive the chip's EN (reset) and GPIO 0, which is how espflash resets a board into
download mode through it. (Chapter 26)

**Virtual access point.** esp32sim's emulated Wi-Fi network (`--wifi`), with DHCP,
DNS, SNTP and NAT to the host's network. (Chapter 18)

**Wake source.** What ends a sleep: a timer deadline, a pin, a UART or the Wi-Fi's
beacons. esp-hal arms the timer's with `set_wakeup_deadline`. (Chapter 23)

**Waker.** The handle a future gives to whatever will make it ready, such as an
interrupt handler, which calls it to tell the executor to poll the task again.
(Chapter 5)

**Watch (embassy-sync).** The latest value for up to N receivers, each of which can wait
for the next change. (Chapter 6)

**Watchdog.** A timer that resets the chip unless the firmware feeds it in time, so
a stuck program recovers. The RTC watchdog has four stages, each with a timeout and an
action, from an interrupt to a reset of the whole chip. (Chapter 23)

**Watchpoint.** A debug register that stops the CPU when an address is read or written.
The S3's core has two; esp32sim 0.5.0 keeps their settings but never checks a load
or store against them. (Chapters 2 and 25)

**WebSocket.** A two-way message channel that starts as an HTTP request and upgrades the
connection (RFC 6455). The Lab Monitor's configuration page shows live readings through
one. (Chapter 19)

**Will (MQTT).** A message the client leaves with the broker at connect, which the
broker publishes if the connection ends without a DISCONNECT: a device that loses power
cannot say goodbye. (Chapter 19)

**Window (display).** The rectangle of a panel's memory that the next memory write
fills, set with CASET and RASET. (Chapter 11)

**WS2812.** An addressable RGB LED that takes its color as a timed pulse train,
chained so one pin drives many. (Chapter 12)

**Xtensa and RISC-V.** The CPU architectures of the book's two chips: Xtensa LX7 in the
S3, which needs Espressif's compiler fork, and RISC-V (RV32IMAFC) in the S31, which
stable Rust supports. (Chapter 1)
