# Chapter 26 · From Emulator to Silicon

Everything in this book so far has run on a chip that does not exist: an ESP32-S3 or
ESP32-S31 made of Rust, booting the real mask ROM and the real bootloader on your
computer. That was a choice, not a compromise. It let you learn without a board, run
every program the same way every time, see inside the chip, and test firmware on every
change. But firmware is written for silicon, and sooner or later the Lab Monitor has to
hang on a wall.

This chapter is about that step. Most of your firmware will simply work: espflash
writes the same bytes to the board that it wrote into the emulator's flash image, the
chip runs the same ROM and the same bootloader, and the drivers talk to the same
registers. What changes is everything the emulator told you it does not model. Time
becomes physical, so a loop that was fast enough may not be. Analog inputs are noisy,
radios lose packets, power supplies sag, and a strapping pin held low by a sensor can
stop the chip from booting at all. Every chapter's "On a board" section has been
collecting these, and here they become a checklist.

The chapter ends where the book's method is tested hardest: when the emulator and the
board disagree. One of the book's own findings went through exactly that test. In
Trial T1, images built from esp-hal 1.2.3 with Espressif's Rust toolchains 1.99 and
1.100 faulted at start-up in esp32sim, and the question was whether silicon would fail
too. You will
learn how to decide which side is wrong, how to make the case small, and how to report
it so the right people can fix it, and you will see how a board settled that case.

A word on what this chapter shows. The book's trials had no board, and the chapter was
first written without one: every command for a board below was checked against espflash
4.7.0's source and help. Once the book was written, its programs went to a board, a
Freenove ESP32-S3 camera board on a breakout board (Appendix I): first on 15 and 16
December 2026, built with esp-hal 1.2.3 and `esp-1.98`, then on 24 December with the
book's esp-hal 1.3.0 and `esp-1.100`. Wherever that board has printed or measured
something, this chapter shows it, names the board, and sets it beside what esp32sim
printed; the figures are the second run's unless the text dates them. Where no board has
run a check yet, the text says what to expect and why. The measurements of size, build
time and versions are real, made on the author's Mac (an Apple M4 Pro with 14 cores),
and the one new program runs in the emulator on both chips and on the Freenove board.

**In this chapter you will learn:**

- how to flash and monitor a real board with espflash, on both chips, with the same
  partition table the emulator booted, and how to run every program of the book there
  and compare its console with the emulator's
- what changes on hardware: timing, analog, radio, power, boot strapping, flash and
  PSRAM speed
- what to check on a board for every chapter of the book
- how to measure binary size and build time, and what `opt-level`, LTO and codegen
  units change
- how to give every build an identity a device can report
- where secure boot and flash encryption fit, and why they need care
- how to decide whether the emulator or the board is right when they disagree, and how
  to report it

## Flashing a real board

### The same bytes

You have used espflash since Chapter 1, through `espflash save-image --merge`, which
`tools/fw.py` runs to make the emulator's flash image. `espflash flash` does the same
work and writes the result to a board instead of a file: it turns the ELF into an
application image, adds the bootloader and the partition table, and writes the three
at their offsets (the bootloader at 0x0 on the S3 and 0x2000 on the S31, the table at
0x8000, the application into its partition). The bootloader is the one espflash
bundles, built from ESP-IDF v6.1, the same one every emulated run in this book booted.
So the bytes on the board are the bytes the emulator ran, as long as you give
espflash the same partition table.

That is what `fw.py flash` is for. It builds the program exactly as `run` does and
hands it to espflash with the crate's partition table:

```python
def flash_board(chip: str, elf: Path, crate: str, extra: list[str]) -> None:
    """Writes the program to a board with espflash and opens its monitor: the same
    bootloader and partition table as the image the emulator boots. The flash size is
    left to espflash, which reads it from the board's flash chip and refuses a table
    that does not fit."""
    run([espflash(), "flash", "--monitor", "--chip", CHIPS[chip]["espflash_chip"],
         *partition_table(crate), *extra, str(elf)])
```

For Chapter 1's program on an S3 board, and for the capstone:

```sh
. ~/export-esp-1.100.sh      # or ~/export-esp.sh, espup's default name
tools/fw.py s3 flash -p ch01-hello --bin ch01_hello
tools/fw.py s3 flash -p lab-monitor --bin lab_monitor
tools/fw.py s31 flash -p lab-monitor --bin lab_monitor -- --port /dev/ttyACM0
```

Everything after `--` goes to espflash. Every other program of the book flashes the
same way: Appendix I lists each one's crate and binary, what it needs on a board, and
the few that need more than this command, such as a network's settings or a second
boot. `tools/board_run.py` runs them all at once: it boots each program in esp32sim,
writes the same image to the board, and compares the two consoles (Appendix I).
To flash the capstone without fw.py, run the command `fw.py flash` builds:

```sh
espflash flash --monitor --chip esp32s3 \
    --partition-table code/firmware/lab-monitor/partitions.csv \
    code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/lab_monitor
```

One flag differs from the image that `fw.py image` writes. For the emulator, fw.py
passes `--flash-size 8mb`, because the capstone's table ends at 6.1 MiB and espflash
assumes 4 MiB. On a board, espflash reads the flash chip's ID and uses the size it
finds; both of the capstone's boards have 16 MiB, and the Freenove board of Appendix I
has 8 MiB, which its bootloader reported as `SPI Flash Size : 8MB`. If your board has
less than the table needs, espflash refuses before it writes anything, which is the
check you want.

espflash's `flash` has a few habits worth knowing (`espflash flash --help` lists them
all):

- **It skips what has not changed.** Before writing a region, it compares checksums
  with the flash, and after writing it verifies them. `--no-skip` and `--no-verify`
  turn these off.
- **It writes the application to the first app partition**: `factory` if the table has
  one, otherwise the first `app` entry, `ota_0` for Chapters 23 and 25. It never
  touches the data partitions, so settings, logs and Chapter 25's marker survive a
  reflash. `--erase-parts LABELS` erases named partitions on the way,
  `--erase-data-parts` partitions by subtype.
- **It does not touch `otadata` either.** On a board that has installed an update into
  `ota_1`, a fresh flash writes `ota_0`, and the bootloader still starts `ota_1`, the
  old update. The section on pitfalls comes back to this.
- **It refuses an image without an app descriptor** (`--ignore-app-descriptor`
  overrides it), the check that `esp_app_desc!` satisfies.

### Getting into download mode

The chip runs your firmware after a reset because its strapping pins say "boot from
flash". To write flash, it must start in the mask ROM's download mode instead, where
the ROM listens for espflash's commands on a serial port. On the S3, GPIO 0 held low at
reset selects download mode; development boards wire it to a button called BOOT. You
seldom press it, because espflash resets the chip into download mode by itself, in one
of two ways:

- **Through the S3's own USB port.** The S3 has a USB-Serial-JTAG controller built in:
  a USB device that is a serial port and a JTAG adapter at once, on GPIO 19 and 20.
  espflash recognizes it by its USB product ID (0x1001 under Espressif's vendor ID
  0x303A) and resets the chip through it. Boards with one USB connector usually wire it
  here; on Linux it appears as `/dev/ttyACM0`, on macOS as `/dev/cu.usbmodem…`.
- **Through a USB-to-UART bridge** (a CP2102, CH340 or similar) on UART0, whose DTR and
  RTS lines drive the chip's EN (reset) and GPIO 0 through two transistors. espflash's
  default reset sequence toggles them. It appears as `/dev/ttyUSB0` or
  `/dev/cu.usbserial-…`.

When the automatic reset fails, do it by hand: hold BOOT, press and release RESET (or
EN), release BOOT, and run espflash with `--before no-reset`. This always works,
because the ROM's download mode does not depend on your firmware. It is the way back
from a firmware that took over GPIO 19 and 20, turned the USB controller off, or put
the chip into a sleep it never wakes from.

espflash takes the port by itself when exactly one device it knows is connected: the
common USB bridges, the S3's own USB port, and any you told it to remember. Otherwise it
asks, and offers to remember a USB device by its IDs in `espflash_ports.toml`: the one
beside your project if there is one, otherwise the one in espflash's configuration
folder. `--port` or the `ESPFLASH_PORT` variable choose a port, and the same file with
`[connection]` and `serial = "/dev/ttyACM0"` makes the choice stick. On Linux your user
needs access to serial ports (usually the `dialout` group). Under WSL2, espflash's
README warns that flashing through the S3's USB-Serial-JTAG fails, because the reset
disconnects the device from the virtual machine; a UART bridge works.

> [!NOTE]
> **S31:** espflash 4.7.0 has everything the S31 needs: it recognizes the chip by the ID
> its ROM reports, carries a flasher stub for it (esp-flasher-stub 1.4.1) and a bundled
> bootloader, built from ESP-IDF v6.1 with `idf.py --preview`, ESP-IDF's mark for a
> target still in development. None of this has been tried on an S31 board for this book
> yet (one is expected, Appendix I); the commands are the same with `--chip esp32s31`,
> and `fw.py s31 flash` passes it. Expect more surprises than on the S3, and check
> espflash's changelog first.

### The monitor

`--monitor` keeps the serial port open after flashing and prints what arrives, and
`espflash monitor` does the same without flashing. In the monitor, Ctrl-R resets the
chip and Ctrl-C leaves. Three of its options matter:

- **`--elf FILE`.** The monitor looks up every address it sees in the output in the
  ELF's symbols and prints the function and source line beside it, which turns a
  backtrace into something you can read (Chapter 2). `flash --monitor` passes the ELF
  it just flashed; with `espflash monitor` you give it yourself, and it must be the ELF
  of the image on the board. The section on versions shows how to be sure.
- **`-L defmt`.** Decodes defmt frames (Chapter 7) with the ELF's table. espflash also
  reads the format from the ELF's `.espressif.metadata` section, which esp-println
  writes, so it usually picks defmt by itself. Trial T13 decoded defmt on the host with
  `defmt-print` only; the monitor's decoding was checked on a board later (below).
- **`--non-interactive`.** For scripts: espflash asks nothing (with several ports and
  none chosen, it stops with an error instead), resets the chip before it starts
  monitoring (`--no-reset` skips that), and carries on without a terminal to read keys
  from.

What you see is the console the emulator showed you, with a few differences. The ROM's
first line names the reset cause, which now depends on how espflash reset the chip: a
reset through a bridge's EN line shows as `POWERON`, one through the S3's USB port with
a cause of its own (the S3's ROM knows `USB_UART_CHIP_RESET` and `USB_JTAG_CHIP_RESET`).
The bootloader reports your chip's real revision, which may not be the emulator's
`v0.2`, and the flash size espflash wrote into the image header (16 MB on the
capstone's boards, where the emulator said 4 MB or 8 MB). Then your program prints, as
it did in esp32sim. The first lines can be missing: the ROM and the bootloader print
within milliseconds of the reset, and on the USB port the monitor may open after them.
Press Ctrl-R in the monitor to see a boot from its start.

On the Freenove board, through its USB port, espflash's reset showed as
`rst:0x15 (USB_UART_CHIP_RESET)`, the bootloader reported revision v0.2, as esp32sim
does, and every program's lines followed. Given `-L defmt`, the monitor decoded
`ch07_defmt`'s frames with their file and line, the check Trial T13 left for a board:

```text
0.124 [INFO ] defmt on the esp32s3 (ch07_defmt src/bin/ch07_defmt.rs:46)
```

Three habits of that board are worth knowing for any S3 on its own USB port. First,
`espflash monitor` started on its own stopped at "Connecting..." while the chip ran a
program, where `flash --monitor` and `write-bin --monitor` always worked. To watch a
board that is already running, flash it again with `--monitor` (espflash skips the
regions that have not changed), or open the port in a terminal program and press the
board's reset button. Second, the lines a program printed right after a watchdog reset
never reached the computer: the reset restarts the USB port with the chip, and the
computer needs a moment to see it again. What a program records across resets (Chapter
23's crash record in RTC memory) is the reliable witness, not the console. Third,
espflash's reset through that port is not a power-on, and writing the flash does not
power the chip down: the book's programs report an `Other` reset, and RTC memory keeps
what the last program left there. A program that keeps a record there in the same layout
as the one before it reads that program's record as its own, as the Lab Monitor did with
Chapter 23's crash history (see "The Lab Monitor on a board" below). Unplug the board,
or reset it by its EN line, to start from a power-on.

Which port your program prints on is esp-println's choice. In its `auto` mode, its
default and the book's, it checks whether a USB host has ever talked to the chip's
USB-Serial-JTAG controller (a host sends a start-of-frame packet every millisecond):
if one has, it prints there, otherwise on UART0. So a board plugged into your computer
by its native USB port prints on that port, even while you watch its UART bridge, and
a board on a USB charger prints on UART0. The Freenove board showed the other side of
the rule: after each wake from deep sleep, `ch23_deep_sleep` printed on UART0, where
its bridge showed the lines, because the sleep had turned the USB controller off and no
host had talked to it since.

### `board-info`: the first command on a new board

Before you flash anything to a new board, ask it what it is:

```sh
espflash board-info --chip esp32s3
```

It resets the chip into download mode, reads its registers and eFuses, prints, and
resets it again; it writes nothing. On the Freenove board of Appendix I it printed this
(after espflash's own log lines, and with the MAC address's last three bytes hidden):

```text
Chip type:         esp32s3 (revision v0.2)
Crystal frequency: 40 MHz
Flash size:        8MB
Features:          WiFi, BLE, Embedded Flash
MAC address:       74:4d:bd:xx:xx:xx

Security Information:
=====================
Flags: 0x00000000 (0)
Key Purposes: [0, 0, 0, 0, 0, 0, 12]
Chip ID: 9
API Version: 0
Secure Boot: Disabled
Flash Encryption: Disabled
SPI Boot Crypt Count (SPI_BOOT_CRYPT_CNT): 0x0
```

The chip and its revision come first, then the crystal's frequency, the flash size
espflash detected, a list of features from the eFuses, and the MAC address. The
section headed "Security Information" has the security eFuse flags and the purposes of
the key blocks, and two lines you should check before anything else: `Secure Boot:
Disabled` and `Flash Encryption: Disabled`. If either says `Enabled` on a board you
bought, someone has locked it, and the section on secure boot explains what that
means for you. The feature list does not include the PSRAM, although this board's
module has 8 MiB of it; Chapter 8's `ch08_psram` finds and measures it.

## What changes on hardware

The emulator was honest from Chapter 1 about what it checks: what your firmware does,
its structure, its register sequences, its logic and protocols. It does not check
timing to the cycle, analog behavior, radio physics or power. Here is what that means
in practice, area by area.

### Time

esp32sim's time is functional. It counts instructions, one cycle each, and peripherals
take the time their models say, which is often none: an SPI transfer completes without
the time its bits need on the wire (Trial T3 cleared the ILI9341 in 256 µs; a 40 MHz
wire needs about 31 ms), a flash sector erases in microseconds instead of tens of
milliseconds, and an I²C sensor converts at once. Caches are functional too: an
instruction costs the same whether its data is in internal RAM, in PSRAM or behind a
cache miss on flash. The two cores take turns of 64 instructions.

So every time the book measured is a figure about the firmware's own work, labeled as
emulated, and every one of them needs measuring again on a board: frame rates (Chapters
14 and 16), the TLS handshake (320 ms on the emulated S3, 132 ms on the S31, Chapter
19), how late a display loop falls behind it (Chapter 22), WPA2's key derivation (515 ms
on the emulated S3, Chapter 25), and the window of the update's activation (61 µs on the
emulated S3, 53 µs on the S31, also Chapter 25). Chapter 22 explained why the S31 came
out more than twice as fast as the S3 in the emulator, 41 million instructions for a
handshake against 75 million at a higher clock; on silicon, real instructions take
different numbers of cycles, and the ratio will change. Expect most of these figures to
grow on a board, the ones that touch flash, PSRAM or a bus most of all.

The Freenove board of Appendix I showed by how much. A program's first line came about
125 ms after the reset, where esp32sim needs 6 ms: the ROM and the bootloader read the
image over the flash bus, and every timestamp of a board's console is later by that
much (`ch05_tasks`: "the clock reads 125 ms"). Straight loops ran about 1.4 times
slower than in esp32sim (`ch08_psram`, `ch19_serialize`). Chapter 22's TLS handshake
computed for 1,206 ms against 313 emulated, about four times as long, so its display
loop in thread mode missed 36 frames where the emulated run missed 19. And
`ch22_shared`'s three ways of counting took 37, 52 and 107 ms against 5, 8 and 20: an
atomic instruction or a critical section costs five to seven times the emulated
figure. None of this changed what a program printed, only when.

The method stays the same: an `Instant` at each end, the result printed. A GPIO
toggled at the start and end of a piece of work, watched with a logic analyzer, adds
what a print cannot: the timing of an interrupt, the gap between two SPI transactions,
the time from a timer to a task's first instruction.

### Flash and PSRAM speed

On the S3 your code runs from flash through a cache, and large buffers live in PSRAM
behind the same kind of cache, on one shared SPI memory bus. Their speeds are settings:

- **Flash.** espflash writes the flash mode and frequency into the image headers:
  DIO at 40 MHz by default for both chips, the lines `SPI Mode : DIO` and `Boot SPI
  Speed : 40MHz` in the bootloader's log. `--flash-mode qio` and `--flash-freq 80mhz`
  raise them, and espflash then uses its bootloader built for quad mode. That is never
  the default, as espflash's bootloader manifest explains, because a board may use the
  flash's WP and HD pins for other things. Whether your module's flash runs QIO at
  80 MHz, and whether those pins are free, is in the module's datasheet.
- **PSRAM.** esp-hal's `PsramConfig` on the S3 sets the PSRAM's clock, `ram_frequency`,
  80 MHz by default in esp-hal 1.3 (40 MHz in 1.2.3, which the Freenove board's first
  runs used), and the flash's, `flash_frequency`, 80 MHz by default too: esp-hal
  switches both when it starts the PSRAM, so a program with PSRAM reads its flash at
  80 MHz after start-up, whatever the image's header says. The S31's `PsramConfig` has
  no frequency to choose, only timing parameters, for 200 MHz by default. The book's
  programs use the defaults.

None of this changes anything in the emulator. On a board, Chapter 8's PSRAM timings
and Chapter 14's missed bounce-buffer refills are the measurements that show whether a
faster setting pays.

The Freenove board ran with the defaults. `ch08_psram` wrote and read 32 KiB in 695 µs
in internal RAM and 684 µs in PSRAM (730 and 717 with esp-hal 1.2.3's defaults, in the
first runs), where esp32sim gave 512 for both: a sequential fill misses the cache once
per line, so the two stay close, and the gap a scattered order would show is still to be
measured. Flash was another matter: `ch21_flash` erased a sector in 15,351 µs, against
26 in esp32sim, and `ch21_event_log`, which erases as its log fills, took 47.3 s for
8,000 events instead of 8.8 and kept 3,039 of them instead of 3,926.

### Analog

The emulated ADC converts the moment it starts, without noise, on synthetic calibration
data; the codec's model answers its identity and nothing else; the panels have no
brightness, no viewing angle and no glass. On a board, expect the ADC's last bits to
move from sample to sample and its accuracy to fall near the ends of each range
(Chapter 13), sensors to disagree with each other by a few tenths of a degree and to
warm themselves (Chapter 9), and the first real test of the ES8311's bring-up to be a
speaker (Chapter 25).

### Radio

The emulator's air carries frames, not waves: one station, a signal strength that never
changes, no roaming, no interference, and the S3's Wi-Fi and Bluetooth never competing
for the one radio, because Bluetooth LE did not run in the emulator at all (Chapter 20).
On a board, a scan reports real signal strengths, an enclosure (a metal one above all)
weakens them, the time esp-radio takes to report `BeaconTimeout` after a router goes
away is the radio's, not the 17.5 s the emulated station took in Chapter 25, and the
encryption on the air is real. Coexistence of Wi-Fi and BLE on the S3, with both
libraries' heaps in use at once, can only be tested on a board (Chapter 20's "On a
board").

### Power

esp32sim counts instructions, not milliamps. It ends a timed deep sleep and keeps RTC
memory across it, so Chapter 23's `ch23_deep_sleep` runs in the emulator, but its power
budget is arithmetic on the datasheet's currents and the time awake, not a measurement.
On the Freenove board, in its first runs, the same program woke on its timer every
minute and its counter in RTC memory grew, as in esp32sim. Each wake lasted about 160 ms
instead of 6, mostly the boot, so its budget read 256 to 284 µA where the emulated run
read 18: on a board, the cost of waking up is the boot itself. Measure the real current
to check either figure. On a board: a USB power meter shows the awake current, an INA226
on a shunt (Chapter 9) the sleep current and the length of each wake; a weak USB port
that sags when the radio transmits resets the chip with a brown-out (`SysBrownOut` in
the boot history), which explains many "random resets"; and a battery that sags during a
flash write is the commonest power cut in the field.

### Boot strapping

At every reset the chip samples a few pins, its strapping pins, before your firmware
runs, and their levels decide how it boots. In the emulator they come from `--strap`,
and the boards' models set them right. On a board, anything you connect to them takes
part in the vote. The S3's four, from Espressif's documentation (ESP-IDF's GPIO
summary and eFuse tables for the S3, and the S3's datasheet):

| Pin | Sampled for | What goes wrong |
| --- | --- | --- |
| GPIO 0 | boot mode: high (its default, with a weak pull-up) starts from flash, low enters download mode | a button or a sensor's output that holds it low at reset: the board waits in download mode |
| GPIO 46 | boot mode together with GPIO 0, and whether the ROM prints its messages | held high while GPIO 0 is low: an invalid combination |
| GPIO 45 | the voltage of the flash's supply, VDD_SPI: low for 3.3 V, high for 1.8 V | pulled high on a module with 3.3 V flash: the flash does not start (most modules fix the voltage in an eFuse, which then overrides the pin) |
| GPIO 3 | the JTAG source, only when an eFuse enables that choice | rarely matters |

The rule is short: keep buttons, LEDs that pull, and sensor outputs off these pins, or
make sure whatever is connected is high-impedance or at the default level during reset,
the wake from deep sleep included. Chapter 3 listed them among the pins to avoid for
this reason. The S3's GPIO 26 to 32 also carry the flash and PSRAM on most modules,
and GPIO 33 to 37 on modules with octal PSRAM, such as the N16R8 of Chapter 8: those
pins are not free at all.

Your computer can take part in the vote too. On a board with a UART bridge, the
bridge's DTR and RTS lines drive EN and GPIO 0, so a program on the computer that
leaves DTR asserted holds GPIO 0 low. That happened with the Freenove board: after
espflash had used the bridge, every reset stopped in the ROM's `waiting for download`,
whatever the firmware. Clearing DTR and RTS on the bridge's port, or unplugging that
cable, brought the normal boot back.

> [!NOTE]
> **S31:** esp-hal's chip metadata names the S31's strapping pins: GPIO 27, 28, 36 to
> 40, 60 and 61 (Chapter 3). What each one selects is in the S31's datasheet (Appendix
> H), still preliminary. One hint from esp32sim: its S31 model notes that ESP-IDF
> v6.1's power management code reads GPIO 36 as the flash supply's strap, and that on
> the ESP-Mosaico GPIO 36 is a data line of the CO5300 panel's quad SPI. The Mosaico's
> Boot key is its download-mode button.

### Watchdogs, randomness and what silicon adds

Some differences go the other way: silicon does things the emulator leaves out.
Timer-group watchdogs fire on a board, the RTC watchdog's stages last their full time
instead of half, and the S31's watchdogs count at all (Chapter 23). esp-hal's stack
guard stops an overflow with a debug exception, where the emulator let Chapter 25's
stack run into Wi-Fi's statics. The S31's random number generator produces new numbers
(in the emulator every run draws the same sequence, Chapter 19). The S3's GPIO ignores a
pin whose input buffer is off, which the S3 model does not (Chapter 3). Each is a place
where a program that passed in the emulator can behave differently, usually better.

### A debugger on the S3's USB port

The emulator gave you `--trace-fn`, `--watch` and `--break` (Chapter 7). On a board,
the equivalent is a debugger over JTAG, and the S3 has a JTAG adapter built in, on the
same USB port as its serial console. Chapter 22 promised the setup; here it is, as
pointers to check against your own installation, since the book's board runs have not
used a debugger yet. Espressif's fork of OpenOCD, which ESP-IDF's installer puts in
`~/.espressif/tools/openocd-esp32/`, has a board file for the built-in adapter:

```sh
openocd -f board/esp32s3-builtin.cfg
```

It connects to both cores and serves GDB on port 3333. In another terminal, GDB from
Espressif's Xtensa toolchain attaches with the ELF of the image on the board:

```sh
xtensa-esp32s3-elf-gdb -ex "target extended-remote :3333" \
    code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/lab_monitor
```

Then `monitor reset halt`, breakpoints, `bt` and `info registers` work as on a desktop.
By default, a breakpoint on one core halts both, which is usually what you want.
When core 1 must keep running, start OpenOCD with `-c "set ESP_ONLYCPU 1"` before the
board file, and it debugs core 0 alone (the variable is read by
`target/esp_common.cfg` in the scripts). esp32sim's own lock-step comparison against
silicon uses exactly this pair, OpenOCD and GDB on the built-in adapter (the section on
disagreements comes back to it). probe-rs, a debugger written in Rust, supports the S3
as well (`probe-rs chip list` names it in 0.29.1), and drives the same adapter.

Two warnings from Chapters 3 and 5 apply: a firmware that reconfigures GPIO 19 and 20
loses the adapter, and while a debugger is attached to a RISC-V chip, esp-hal's
`wait_for_interrupt` returns at once, so the S31 would spin instead of sleeping.

> [!NOTE]
> **S31:** the OpenOCD build on the book's machine (v0.12.0-esp32-20250707) has no
> configuration for the S31, and probe-rs 0.29.1's chip list has no S31. A debugger for
> it waits for newer releases of both.

## A checklist per chapter

Each chapter ended with what to try on a board, and each "Emulator:" note said what
the emulator left out. Here they are together, with the checks that the plan's trials
left for silicon. Use it as a release checklist for your own firmware: every item
says what to check and why the emulator could not. Where the S31 differs, the item
says so. Each chapter's **Run on a board:** note, and Appendix I in full, say which of
these checks the Freenove board has already made: those that need only the board
itself. The rest wait for the parts each chapter connects.

### Part I: From Blinky to Embassy

- **Chapter 1, Firmware Without a Board.** Flash `ch01_hello` with `fw.py s3 flash` and
  compare the boot log with Chapter 1's: your chip's revision, the flash size, the reset
  cause. On the Freenove board, everything after the bootloader matched Chapter 1's
  console line for line. The same board also ran `ch01_hello` built with `esp-1.99` and
  `esp-1.100`: the section on disagreements tells what it showed.
- **Chapter 2, What `no_std` Really Means.** Flash `ch02_panic`: the monitor names the
  functions of the backtrace, and the addresses match the emulator's, since the image is
  the same. Overflow the stack as in Exercise 5: on a board, esp-hal's stack guard
  stops it with a panic, which esp32sim cannot show (it models neither chip's
  watchpoints).
- **Chapter 3, Pins, Peripherals and Ownership.** Check what your board's LED is (many
  S3 boards have an addressable one), and wire an LED and a button to free pins that are
  not strapping pins. Count raw against debounced presses: real contacts bounce, the
  emulator's only when a script says so. Never drive a motor from a pin. Emulator: a
  floating pin reads a fixed value, the S3's model ignores the input-enable bit, and no
  model has electrical behavior. S31: the Mosaico's motor should pulse in the rhythm the
  emulator's report counted.
- **Chapter 4, Interrupts and Shared State.** A real button on GPIO 7 bounces; count
  the edges. Put a spare pin high in the handler and measure the latency from edge to
  handler with a logic analyzer: the emulator delivers an interrupt at the next
  instruction (`--irq-latency` reported 0). On a board, a timer-group timer is as good
  as the SYSTIMER, and since #480 it is in the emulator too. S31: with a
  debugger attached, `wait_for_interrupt` returns at once, so the wake-up count measures
  the loop.
- **Chapter 5, Embassy.** The first timestamp's offset (6 ms on the emulated S3) will
  differ, the heartbeats will not. Raise `DEBOUNCE` until a worn button's bounce stops
  counting. Measure the supply current with `ch05_tasks` and with Chapter 3's busy
  loop: the difference is what the idle hook saves, which the emulator cannot measure.
- **Chapter 6, Tasks That Talk.** `ch06_sensor_pipeline` should print the same lines on
  any board; if lines due in the same millisecond come in a different order, report it.
  `ch06_shared_bus` with a TMP102 and an AHT20 on GPIO 8 and 9: a missing pull-up or a
  wrong address appears as an acknowledge error, and the AHT20's status may ask for
  calibration after power-up. Emulator: the sensors answer at once with ideal values,
  and the `custom` board exists for the S3 only.
- **Chapter 7, Logging, Panics and Debugging.** The monitor is your console: check that
  it names backtrace addresses with `--elf`, and that it decodes `ch07_defmt` (Trial T13
  did not; the Freenove board did, with `-L defmt`). On a board, a stall may end in a
  watchdog reset, and a fault inside an interrupt handler may print nothing: that is
  when the debugger above pays.

### Part II: Memory, Buses and Devices

- **Chapter 8, Memory Without an Operating System.** Compare `ch08_psram`'s detected
  size with your module's name (N16R8: 16 MB of flash, 8 MB of PSRAM), then its two
  timing lines, internal RAM and PSRAM, before and after you change `time_fill` to a
  scattered order: the gap is the cache, which esp32sim does not time. On modules with
  octal PSRAM, GPIO 33 to 37 are taken. Keep atomics, mutexes and signals in internal
  RAM: on the S3 atomic instructions do not work correctly on PSRAM.
  Shrink the stack in Exercise 1 until the guard fires. S31: the emulator read the
  PSRAM's size as 8 MiB through refused mode-register accesses; check the Mosaico's
  16 MiB with `AutoDetect`.
- **Chapter 9, I²C and Sensor Drivers.** Before suspecting the code: pull-ups (four
  10 kΩ breakouts in parallel make 2.5 kΩ, fine), addresses (breakouts strap their own),
  wire length (fails at 400 kHz, works at 100 kHz). Real readings disagree by tenths of
  a degree and drift as the board warms; the INA226 depends on your shunt's real value.
  A stuck SDA after a reset needs nine clocks on SCL. S31: turn the Mosaico in your hand
  and watch |B| for hard-iron distortion.
- **Chapter 10, Testing.** Flash `ch10_alarm` with a TMP102 and compare its console with
  the golden file: readings wander by a few hundredths, and the alarm rises a few
  readings after the temperature crosses 28 °C (a real TMP102 converts every 250 ms,
  the model at once). Pull SDA: the sensor should be reported lost 750 ms later.
- **Chapter 11, SPI, DMA and a First Display.** Wire the ILI9341 as the chapter says. A
  white panel means the init never arrived (lower the clock to 10 MHz); swapped red and
  blue mean `ColorOrder`; a mirrored picture means the glass is mounted the other way.
  Above 20 MHz, keep jumpers short. Emulator: transfers take no wire time, so the
  chapter counted transactions and bytes; a logic analyzer shows the gaps between them.
  S31: the CO5300's real frame rate over quad SPI.
- **Chapter 12, LEDs, PWM, Encoders and Motors.** A 12-LED ring at full white draws
  720 mA: give it its own 5 V supply. A WS2812 at 5 V may not read 3.3 V as high: use a
  level shifter. Set PCNT's glitch filter (not modeled) and add 10 nF if the count
  still jumps. Check PWM with a scope; `--pwm` only reported the registers. S31: the
  WS2812 bit stream on SPI must idle low between frames (check with a scope), and the
  motor needs a transistor and a flyback diode.
- **Chapter 13, Analog and Sound.** ADC noise (average, 100 nF on the pad), accuracy at
  the ends of the range, the divider's impedance, a clamp to protect the pad, ADC1 for
  inputs that must work during Wi-Fi. The MAX98357A's gain and channel pins; the
  microphone's clock range (some reject 1.024 MHz). Listen: the WAV was samples, not
  sound. S31: nothing to check yet: esp-hal 1.3 has an I²S driver for it, which the
  book's S31 programs do not use, and esp32sim has no S31 ADC.

### Part III: Displays and User Interfaces

- **Chapter 14, Framebuffers, PSRAM and Large Panels.** Direct scanout from PSRAM
  competes with every cache miss for the bus flash and PSRAM share; esp32sim does not
  model the bus, so run the bounce-buffer program under load and keep the `missed`
  counter visible. Take porches from the board's own firmware; check EXIO3 and the
  expander's other pins on the schematic; power the AMOLED through the AXP2101 and
  release its reset through the expander (the emulated panel needs neither). Film the
  sweep in slow motion with `Pace::Free` and `Pace::Te` to see tearing, and measure the
  real TE signal (esp32sim's is a fixed 60 Hz). S31: the Mosaico's CO5300 with TE, at
  its real rate.
- **Chapter 15, Touch Input.** The GT911 chooses its address from INT's level at reset;
  read its configuration, never write it. Enable a pull-up on INT. Ghost touches that
  follow a charger are a supply problem. Try the slop and swipe thresholds with several
  people's fingers, and near the round panel's edge. Emulator: `waveshare-lcd4b`'s GT911
  has no INT line, so the program polls, and every touch is a scripted contact at an
  exact position.
- **Chapter 16, LVGL from Rust.** Time each strip's render and keep the longest frame,
  not the average. Keep `println!` out of the flush: with no monitor attached it can
  stall. Widen LVGL's areas to even rows and columns on the CO5300 (the model accepted
  odd ones), and check the touch transform on a turned panel. On the S3, watch the
  bounce buffers' deadline while LVGL writes PSRAM. Trial T4 left render time on
  silicon and TE-paced flushing to a board.
- **Chapter 17, A Touch Dashboard with LVGL.** Touch targets with the gloves the lab
  uses, labels read from two meters away, burn-in on the AMOLED, a tearing needle. The
  QMI8658's axes: tilt the board right, and the bubble must go left (the emulated sensor
  read zeros at rest). A real BMM150 needs a hard-iron calibration and tilt
  compensation; the emulator's field was clean.

### Part IV: Connected and Robust Devices

- **Chapter 18, Wi-Fi and embassy-net.** Log the signal strength with each reconnect for
  a day; test in the enclosure. Switch the router off and time `BeaconTimeout` against
  the emulated run. Build with `LAB_COLLECTOR` set to your computer's address (127.0.0.1
  worked only through esp32sim's NAT) and open the firewall. Emulator: no beacon
  timeout in Chapter 18's runs, no deauthentication from a restarted access point, no
  WPA3, no roaming. S31: the scan lists every network in range at its real strength,
  where the emulator lists `--wifi-nearby`'s at the strengths they were given (since
  #484).
- **Chapter 19, Application Protocols.** Set `LAB_SERVER`, `LAB_BROKER` and
  `LAB_DEVICE`; give the server a certificate for its real name; synchronize the time
  before the first handshake. Measure the handshake at 240 MHz and 320 MHz against the
  emulated 320 and 132 ms. Real brokers limit packet size and keep-alive, and a second
  device with the same client name takes over the first one's session. S31: the emulated
  RNG draws the same sequence in every run; on silicon it does not, which is why no
  key pair was ever made in the emulator.
- **Chapter 20, Bluetooth LE.** Everything: nothing of this chapter ran in esp32sim
  (T6). A phone's scanner app shows the service and its formats; subscribe and time the
  notifications; test pairing with a bonded and an unbonded phone; check the heap's peak
  and the link's stability with Wi-Fi and MQTT running (coexistence); forget the device
  on the phone after changing the attribute table. S3 only for now: esp-radio
  1.0.0-rc.0 has Bluetooth LE for the S31 too, but the book builds the service for the
  S3.
- **Chapter 21, Storage.** Time a save that erases a page: tens of milliseconds, during
  which the keeper's executor runs nothing else. Cut the power for real a few hundred
  times with a relay while the firmware saves in a loop: a cut inside an erase or a
  program command happens only on silicon (the emulator cuts between commands). Watch
  for `BrownOut` resets. Test the cheapest SD card you can find, and pull it out
  mid-write.
- **Chapter 22, Two Cores and Priorities.** `ch22_shared`'s lost additions will vary
  from run to run, since the cores really overlap; `ch22_late_frames`' handshake time
  and lateness will change. Watch preemption on a logic analyzer with a pin per task.
  Paint core 1's stack before you give it LVGL. Emulator: the cores take turns of 64
  instructions, with one cycle per instruction; the S31's idle core spins.
- **Chapter 23, Power, Watchdogs and Updates.** Measure the current awake and asleep and
  feed the budget. Time the RTC watchdog's reset with a pin toggled at the last feed,
  for stage 0 and for a stage 1 timeout, which esp-hal 1.3.0 probably halves on silicon.
  Run `ch23_deep_sleep` and check that its wake counter in RTC fast memory grows (on the
  Freenove board's first runs it did, to wake 17, with esp-hal 1.2.3's defaults).
  Interrupt an update by switching the access point off. A bootloader with rollback for
  the window before the claim is ESP-IDF's, given to espflash with `--bootloader`.
  Emulator: the S3's RTC watchdog fires at half time, its timer-group watchdogs never,
  and only the RTC timer ends a deep sleep (light sleep never ends). S31: its watchdogs
  do not count in the emulator, and a reset clears its RTC memory there; on silicon both
  should work, which is the first S31 check of the chapter.

### Part V: Putting It Together

- **Chapter 24, The Emulator as a Library.** Compare the sensor board's wiring with
  `wiring.rs` line by line, scan the real bus with `ch24_lab_sensors`, and capture SDA
  and SCL during the first samples. Measure the heater's overshoot and put the numbers
  into `lab-heater`'s constants, so the emulated runs predict the next change. Talk to
  the rig's serial line by hand, with a USB-to-serial adapter on GPIO 17 and 21 at
  115,200 baud. A missing MAX31855 must read "no converter answers", as it does with
  `ch24_thermocouple`'s pull-up on the Freenove board.
- **Chapter 25, Capstone.** The next section.

### The Lab Monitor on a board

Chapter 25's "On a board" note left the rest of the product's checks to this chapter,
and gave the wiring: each board's I²C bus with the sensor breakouts at `lab-board`'s
addresses, the MPU-6500 with AD0 high (0x69), and on the S3 the WS2812 ring on GPIO
15 with its own 5 V supply and a level shifter. Then, in this order:

1. **Identity.** `espflash board-info`, then flash `ch26_version` (later in this
   chapter) and keep its lines.
2. **Flash the product** with `tools/fw.py s3 flash -p lab-monitor --bin lab_monitor`
   (and `s31` on the ESP-Mosaico). Check that GPIO 15 is free on your revision of the
   Waveshare board before you connect the ring.
3. **The first join.** WPA2's PBKDF2 held the emulated S3's only core for 515 ms,
   in software; time it on the board, with and without a stored derived key
   (Chapter 25's Exercise 2). Then switch the router off: esp-radio reported
   `BeaconTimeout` 17.5 s later in the emulator. Switch it on again and time the rejoin,
   which did not trip the supervisor in the emulator.
4. **The chime.** The ES8311's model answered its identity only, so a speaker is the
   first real check of the codec's registers. S31: no sound until the book's S31
   programs use esp-hal 1.3's I²S driver.
5. **The configuration page** from a real browser on the lab's network: the request
   head must fit picoserve's 1 KiB (a browser sends more headers than the tests did,
   and cookies would make it larger).
6. **The stack.** Paint the S3's main stack (Chapter 25's Exercise 4) and run the day
   with the page open. The emulated runs left 5,616 of 26,888 bytes untouched; on the
   board, LVGL's draws with real data may go deeper, and if one overflows, esp-hal's
   guard stops it with a panic instead of corrupting Wi-Fi's statics silently.
7. **The update marker.** Put the supply on a relay, timed from the console's "read
   back" line, and cut the power around the activation many times: every boot must
   start the old version or the new one on trial, as `ch25_updates.rs` showed in the
   emulator, now with cuts that can fall inside a flash command.
8. **The second core.** On the S31, the emulated hang of LVGL on core 1 beside
   esp-radio (both cores spinning inside esp-rtos) is worth trying on an ESP-Mosaico:
   whether it hangs there too tells whether esp32sim or esp-rtos is at fault.
9. **BLE.** `lab_monitor_ble`, built and never run: its heap with both radios, and the
   service on a phone while MQTT sends.

The Freenove board of Appendix I has none of the Lab Monitor's parts, so it could make
only part of step 3. Built with its network's settings, `lab_monitor` found no panel
(`board: panel: I²C: The acknowledgment check failed`) and went on without it, as
Chapter 25 designed it to. Its first start, right after flashing, came up in safe mode,
with the crash history `ch23_watchdog_recovery` had left in RTC memory taken for its own
(the third habit in "The monitor" above); it joined the network after 1,658 ms, against
1,200 in the emulated run, and set its clock from a real time server 102 ms later. After
a reset by the EN line, a power-on, its first join failed with `AuthenticationExpired`
and the second got it online after 5,325 ms; its supervisor then watched the one task
the missing panel left it. The rest of the list waits for a Waveshare board or an
ESP-Mosaico.

## Binary size

A firmware's size is two numbers: the flash its image takes, and the RAM its statics
take. The first decides whether an update fits its slot; the second, on the S3, decides
how much main stack is left, as Chapter 25 found.

### Measuring

espflash reports the image when it makes one. For the capstone, `fw.py image` prints:

```text
Chip type:         esp32s3
Merge:             true
Skip padding:      false
App/part. size:    1,444,752/3,145,728 bytes, 45.93%
```

and on the S31, `App/part. size: 1,486,064/3,145,728 bytes, 47.24%`. That is the
application image, segments and headers, against the 3 MiB slot of Chapter 25's
partition table; Chapter 1's `ch01_hello` takes 93,264 bytes on the S3 and 53,024 on
the S31. The ELF files are much larger, 20.0 MiB and 26.2 MiB, because of their debug
information (the release profile keeps `debug = 2` for backtraces and the debugger),
which never reaches the chip.

The toolchains' `size` shows the sections inside. Espressif's GCC for each chip has
one: `xtensa-esp32s3-elf-size` on the `PATH` after the export script, and
`riscv32-esp-elf-size` from ESP-IDF's installer. With `-A` it lists every section;
these are the ones that take space on the chip (bytes, from the release builds):

| Section | S3 | S31 | What it is |
| --- | --- | --- | --- |
| `.text` | 1,020,205 | 1,066,340 | code run from flash |
| `.rodata`, `.rodata.wifi` | 362,372 | 370,396 | constants in flash: fonts, LVGL's tables, strings |
| `.rwtext`, `.rwtext.checked`, `.rwtext.wifi` (and the S31's `.trap`) | 48,988 | 36,924 | code copied to RAM: interrupt handlers, `#[ram]` functions, the radio's |
| `.data`, `.data.wifi` | 11,800 | 12,040 | statics with initial values, copied to RAM |
| `.bss` | 253,048 | 252,072 | zeroed statics: task pools, LVGL's pool and draw buffers, socket buffers |
| `.stack` | 26,888 | 145,336 | the main stack: what main RAM leaves over |
| `.dram2_uninit` | 65,536 | 65,536 | the bootloader's reclaimed RAM, the heap here |

The image is roughly the sum of the first four rows. The S3 runs more code from RAM
than the S31 (its interrupt vectors and esp-radio's handlers), and has the same
`.bss`, but its main RAM is smaller, so its stack is about a fifth of the S31's.

### What is large: `cargo bloat`

`size` says how big; `cargo bloat` says what. It reads the ELF's symbol table and
attributes each function in `.text` to a crate by its name. It is not part of the
book's toolchain; install it with Cargo, into `.tools/` if you prefer it out of your
global tools:

```sh
cargo install cargo-bloat --version 0.12.1 --locked --root .tools
```

It builds the program itself, so it takes the same flags as `cargo build`, the S3's
`-Z build-std` included. Give it fw.py's target directory and the variables fw.py's
`c_env` sets for LVGL's C compiler (Chapter 16), or LVGL's C sources do not
compile. Cargo finds `cargo bloat` on your `PATH`, so the second line adds `.tools/bin`
to it, for an install with `--root .tools`. For the S3:

```sh
cd code/firmware
export PATH="$PWD/../../.tools/bin:$PATH"
T=xtensa_esp32s3_none_elf
export CC_$T=$(which xtensa-esp32s3-elf-gcc) AR_$T=$(which xtensa-esp32s3-elf-ar)
export BINDGEN_EXTRA_CLANG_ARGS_$T="--sysroot=$(xtensa-esp32s3-elf-gcc -print-sysroot)"
CARGO_TARGET_DIR=target/esp-1.100 cargo +esp-1.100 bloat --release \
    -p lab-monitor --bin lab_monitor --features s3 \
    --target xtensa-esp32s3-none-elf -Zbuild-std=core,alloc --crates -n 20
```

```text
File  .text     Size Crate
1.5%  30.4% 302.6KiB [Unknown]
0.7%  14.7% 146.9KiB oxivgl_sys
0.4%   8.7%  86.2KiB lab_monitor
0.3%   6.2%  61.7KiB rust_mqtt
0.2%   4.0%  39.8KiB bsp_lcd4b
0.2%   3.6%  35.8KiB esp_hal
0.2%   3.4%  33.9KiB embassy_executor
0.1%   3.1%  30.8KiB ch18_wifi
0.1%   2.2%  22.0KiB sequential_storage
0.1%   2.2%  21.8KiB picoserve
0.1%   2.1%  21.2KiB core
0.1%   1.4%  14.1KiB smoltcp
0.1%   1.4%  13.5KiB esp_radio
0.1%   1.3%  12.7KiB sha2
0.0%   0.9%   9.4KiB lab_ui
0.0%   0.9%   8.8KiB ch14_large_panels
0.0%   0.8%   8.3KiB lhash
0.0%   0.7%   6.9KiB ch23_robust
0.0%   0.7%   6.6KiB esp_rtos
0.0%   0.6%   6.1KiB ch17_lab_ui
0.2%   4.4%  43.8KiB And 48 more crates. Use -n N to show more.
4.9% 100.0% 996.3KiB .text section size, the file size is 20.0MiB

Note: numbers above are a result of guesswork. They are not 100% correct and never will be.
```

The S31's, with the stable toolchain and `--target riscv32imafc-unknown-none-elf
--features s31`:

```text
File  .text     Size Crate
1.4%  37.2% 387.6KiB [Unknown]
0.6%  16.3% 169.4KiB oxivgl_sys
0.3%   8.0%  83.8KiB lab_monitor
0.2%   5.5%  57.2KiB rust_mqtt
0.1%   3.4%  35.0KiB embassy_executor
0.1%   3.1%  32.4KiB esp_hal
0.1%   3.0%  31.4KiB ch18_wifi
0.1%   2.6%  27.1KiB std
0.1%   2.4%  25.4KiB bsp_mosaico
0.1%   2.3%  23.9KiB sequential_storage
0.1%   2.1%  22.1KiB picoserve
0.1%   1.8%  19.1KiB esp_radio
0.1%   1.4%  14.7KiB smoltcp
0.0%   1.1%  11.5KiB sha2
0.0%   0.9%   9.8KiB esp_rtos
0.0%   0.9%   9.5KiB lab_ui
0.0%   0.8%   8.4KiB ch23_robust
0.0%   0.7%   7.6KiB ch17_lab_ui
0.0%   0.7%   7.6KiB lhash
0.0%   0.6%   6.2KiB esp_bootloader_esp_idf
0.2%   4.9%  51.3KiB And 48 more crates. Use -n N to show more.
3.9% 100.0%   1.0MiB .text section size, the file size is 26.2MiB

Note: numbers above are a result of guesswork. They are not 100% correct and never will be.
```

Reading them takes some care, and the tool's last line says why:

- **`[Unknown]` is the largest entry**, and it is not Rust. These are functions that
  belong to no crate's symbol list: Espressif's closed Wi-Fi libraries, which esp-radio
  links as they are (`hostap_recv_mgmt`, `ieee80211_sta_new_state`, `wpa_sm_rx_eapol`,
  WPA2's `SHA1Transform`), and LVGL's C functions declared `static`
  (`theme_apply`, `grid_update`). The S31's radio libraries are larger.
- **`oxivgl_sys` is LVGL**, the C library compiled into that crate.
- **Generic code counts where it was instantiated, mostly.** Every async task is a
  state machine with what it awaits inlined, compiled where the task is written:
  `lab_monitor`'s 86 KiB are its MQTT task (16.8 KiB), the update's `install`
  (15.8 KiB), the page and the rest. rust-mqtt's client, 30.3 KiB for its largest
  function, is generic over the socket and the buffers and counts as `rust_mqtt`;
  smoltcp's `Interface::poll`, 16.6 KiB, counts as `ch18_wifi`, which instantiates it
  for esp-radio's interface. And the largest function of all (the list without
  `--crates`), the main task's future at 33.7 KiB, counts as `embassy_executor`,
  because its name begins with the executor's `TaskStorage`: one of the guesses the
  tool's last line warns about.
- **`core` and `std`.** The S3 builds `core` and `alloc` from source and shows them by
  name; on the S31 they come precompiled and cargo bloat calls them `std`
  (`--split-std` separates them).
- **Only `.text`.** The 354 KiB of constants (fonts, LVGL's tables, strings) are not in
  the list; `size` showed them.

With fat LTO and one codegen unit, functions from many crates are inlined into each
other, which is why cargo bloat calls its numbers guesswork. They are still the fastest
way to answer "what would I gain by dropping this crate?". Without cargo bloat, the
toolchain's `nm` gives the raw material: `xtensa-esp32s3-elf-nm --size-sort -S -C` on
the ELF lists every symbol with its size, largest last.

### What the profile changes

The workspace's profiles (Chapter 1) optimize for size in both: `opt-level = "s"`
always, and in release `lto = "fat"` and `codegen-units = 1`. One crate is the
exception: esp-hal itself is built at `opt-level = 2` in both profiles, as esp-hal 1.3
asks (Chapter 21), and an override for one package is not changed by the variables
below, so the rows that change the level leave esp-hal's code as it is. Each can be
changed for one build through Cargo's environment variables,
`CARGO_PROFILE_RELEASE_OPT_LEVEL`, `CARGO_PROFILE_RELEASE_LTO` and
`CARGO_PROFILE_RELEASE_CODEGEN_UNITS`, which fw.py passes on to Cargo:

```sh
CARGO_PROFILE_RELEASE_OPT_LEVEL=z tools/fw.py s3 image -p lab-monitor --bin lab_monitor
```

Each such build rebuilds every crate, LVGL's C sources included (the `cc` crate passes
the optimization level on to the C compiler). Here is what each setting gives for the
capstone and for `ch01_hello`, application image bytes from espflash, built in a
target directory beside fw.py's so that its builds stay as they are:

| Release profile | `lab_monitor`, S3 | `lab_monitor`, S31 | `ch01_hello`, S3 | `ch01_hello`, S31 |
| --- | --- | --- | --- | --- |
| the book's: `s`, fat LTO, 1 unit | 1,445,920 | 1,487,216 | 93,264 | 53,024 |
| `opt-level = "z"` | 1,430,784 (−1.0 %) | 1,457,200 (−2.0 %) | 92,720 (−0.6 %) | 51,536 (−2.8 %) |
| `opt-level = 2` | 1,620,720 (+12.1 %) | 1,660,896 (+11.7 %) | 94,096 (+0.9 %) | 53,152 (+0.2 %) |
| `opt-level = 3` | 1,721,680 (+19.1 %) | 1,773,424 (+19.2 %) | 98,000 (+5.1 %) | 56,704 (+6.9 %) |
| `lto = "thin"` | 1,482,416 (+2.5 %) | 1,553,888 (+4.5 %) | 95,696 (+2.6 %) | 56,208 (+6.0 %) |
| `lto = "off"` | 1,528,752 (+5.7 %) | 1,598,768 (+7.5 %) | 96,400 (+3.4 %) | 73,776 (+39.1 %) |
| `codegen-units = 16` | 1,444,768 (−0.1 %) | 1,489,296 (+0.1 %) | 93,408 (+0.2 %) | 53,296 (+0.5 %) |
| `lto = "off"`, 16 units | 1,593,872 (+10.2 %) | 1,656,592 (+11.4 %) | 100,304 (+7.5 %) | 60,336 (+13.8 %) |

The first row differs from the figures above by about 1 KiB for the capstone (1,444,752
and 1,486,064 from fw.py's own target directory; the path of the target directory is in
some of the program's strings) and not at all for `ch01_hello`; the comparison is within
each column. What the numbers say:

- **`"s"` is the right default.** `"z"` saves another 1 to 2 % on the capstone and costs
  speed (it inlines even less than `"s"`), which this chapter did not measure; `2` and
  `3` add 12 to 19 %, still inside the 3 MiB slot, for speed that only a board can show,
  since emulated time counts instructions, not cache misses.
- **Fat LTO earns its build time.** Without it the capstone grows 6 to 8 %, and the
  small program on the S31 far more, 39 %: in `ch01_hello`, most of the code is
  esp-hal's and the runtime's, which only LTO can trim to what the program calls.
- **Codegen units matter little with fat LTO**, which merges them anyway: 0.1 % or less
  on the capstone, 0.5 % at most on `ch01_hello`. On the S3 the combination did not
  build at all with `esp-1.98` and esp-hal 1.2.3: with fat LTO and 16 codegen units, the
  assembly in xtensa-lx-rt 0.23, the S3's runtime, stopped assembling, with 203 errors
  of the form `invalid operand for instruction` on special registers such as `LBEG` and
  `EXCSAVE5`, while without LTO 16 units built fine. With `esp-1.100` and esp-hal 1.3.0,
  whose runtime is xtensa-lx-rt 0.24, it builds. A toolchain finding like that one is
  worth a report of its own (the section on disagreements shows the shape), and worth
  trying again after each upgrade.

Each variant was built once, one after another in the same target directory, so their
build times are not comparable with each other: a variant reuses whatever an earlier one
built with the same settings. The next section measures build time properly.

### RAM is the harder limit

On the S3, flash was never the constraint: the capstone uses less than half of its slot.
RAM was. Chapter 25's main stack is what main RAM leaves after `.bss` and `.data`, and
every static future, socket buffer and draw buffer comes out of it: 35.6 KiB before the
configuration page, 26.3 KiB after it. A size optimization rarely gives RAM back,
because RAM goes to buffers, not code; the levers are the ones Chapter 25 used (fewer
server tasks, smaller buffers, the heap in reclaimed RAM, PSRAM for what tolerates it).
Watch the `.bss` and `.stack` rows of `size -A` the way you watch the image size.

## Build time

Measured on the author's Mac, with every crate already downloaded (`cargo fetch`), each
in a target directory of its own:

| Build | S3 (`esp-1.100`) | S31 (`stable`) |
| --- | --- | --- |
| `ch01_hello`, release, from clean | 19.3 s | 18.0 s |
| `lab_monitor`, release, from clean | 54.8 s | 55.7 s |
| `lab_monitor`, release, nothing changed | 0.2 s | 0.2 s |
| `lab_monitor`, release, after touching `lab-monitor/src/app.rs` | 9.6 s | 8.3 s |
| `lab_monitor`, release, after touching `lab-core/src/lib.rs` | 9.9 s | 8.6 s |
| `lab_monitor`, dev, first build beside the release one | 53.4 s | 50.5 s |
| `lab_monitor`, dev, after touching `lab-monitor/src/app.rs` | 3.5 s | 1.1 s |

Trial T1 recorded 17 s for the S31's `ch01_hello` from clean. The S3 takes only 1.3 s
longer than the S31 despite building `core` and `alloc` from source, which costs a few
seconds once. The capstone's clean build includes LVGL's C sources, which oxivgl-sys
downloads into the new target directory and compiles, and bindgen; the times above
leave the download out (LVGL's archive, 97 MiB, was put in place first), since its
time is the network's. A clean build is rare: fw.py keeps one
target directory per toolchain, so the S3 and the S31 never invalidate each other's
artifacts.

The number to watch is the one you wait for many times a day: the rebuild after an
edit. In release, every edit costs a fat-LTO link of the whole program, about 10 s on
the S3 whatever you touched. The dev profile (`fw.py --debug`) skips LTO and builds in
many codegen units, and the same edit takes 3.5 s on the S3 and about a second on the
S31. Its images are larger, 1,813,680 bytes on the S3 and 1,776,112 on the S31, and
still fit the 3 MiB slot, and debug assertions and overflow checks are on, which you
want while you develop. So iterate in dev and test in release: the golden files and
the timing figures of this book come from release builds.

Two more savings: `cargo check` (or rust-analyzer) finds most errors without
generating code, and the logic crates' host tests (`cargo +stable test -p
ch17-lab-model`, for example) run in seconds on your computer with no chip involved,
which is where Chapter 10 put the logic for that reason.

## Versions and builds

A device in the field reports a fault. Before you can do anything with the report, you
need to know which firmware it runs: which version, built from which source, and which
ELF, since only the matching ELF turns its backtrace into function names. The image
already has a place for all of this, the app descriptor of Chapter 23, and the book's
last program reads it.

### What the descriptor holds

`esp_app_desc!` in its short form fills the descriptor from Cargo:

```rust
// The descriptor's short form: the name and the version come from Cargo.toml,
// the date and time from esp-bootloader-esp-idf's build script.
esp_bootloader_esp_idf::esp_app_desc!();
```

The name and the version are the crate's, so the version lives in one place,
`Cargo.toml`. `ch26-silicon` gives itself version 1.4.0 rather than the workspace's,
which is what a product's crate does. The long form, which Chapters 23 and 25 use, takes
them as arguments, for crates with several binaries that each need their own version.
Either way, this version is what Chapter 23's update policy compares and what a device
should report.

Two more fields come from elsewhere. The build date and time are not when your program
was built: esp-bootloader-esp-idf's build script records the time it ran, which is when
that crate was last compiled in your target directory, possibly days earlier (the S3's
run below gives 11:01 UTC for a program built after 16:40 UTC the same day). And the
ELF's SHA-256 is not known when the program is compiled, since the ELF does not exist
yet: espflash computes it when it makes the image and writes it into the descriptor's
`app_elf_sha256` field. The program reads the descriptor where it lives, in flash, so it
sees what espflash wrote.

The commit comes from the build script, which asks git and passes the answer to the
compiler as an environment variable:

```rust
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-link-arg=-Tlinkall.x");

    // Run again when HEAD moves: a checkout changes HEAD, a commit the branch's
    // ref (or `packed-refs`, where git keeps refs it has packed).
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo::rerun-if-changed={dir}/HEAD");
        println!("cargo::rerun-if-changed={dir}/packed-refs");
        if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
            println!("cargo::rerun-if-changed={dir}/{branch}");
        }
    }
    let commit = git(&["rev-parse", "--short=12", "HEAD"]);
    println!(
        "cargo::rustc-env=CH26_COMMIT={}",
        commit.as_deref().unwrap_or("unknown")
    );
}
```

`cargo::rerun-if-changed` on the files git changes when HEAD moves makes Cargo run the
script again after a commit or a checkout; without it, the commit would be the one from
the script's first run. The `main` function prints everything, and adds the chip's
security eFuses:

```rust
#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    // The descriptor lives in flash, in the image's first segment, and the
    // program reads it there: with the ELF's SHA-256 that espflash wrote into it
    // after the link.
    let desc = &ESP_APP_DESC;
    println!(
        "ch26_version: {} {} on the {}",
        desc.project_name(),
        desc.version(),
        esp_hal::chip!()
    );
    println!("commit {}", env!("CH26_COMMIT"));
    println!("built {} {} UTC", desc.date(), desc.time());
    println!("ELF SHA-256 {}", Short(desc.app_elf_sha256()));
    println!("descriptor's secure version {}", desc.secure_version());
    println!("{}", Security::read());
    println!("ch26_version: done");

    let delay = Delay::new();
    loop {
        delay.delay_millis(1000);
    }
}
```

Run on the emulated S3 on 16 December (`tools/fw.py s3 run -p ch26-silicon --bin
ch26_version`), the program's lines are:

```text
ch26_version: ch26-silicon 1.4.0 on the esp32s3
commit 08a97a83ce70
built 2026-12-16 11:01:38 UTC
ELF SHA-256 e1859c0bfedf99f6
descriptor's secure version 0
secure boot off, flash encryption off, eFuse secure version 0
ch26_version: done
```

and on the S31, with its own ELF:

```text
ch26_version: ch26-silicon 1.4.0 on the esp32s31
commit 08a97a83ce70
built 2026-12-16 16:17:18 UTC
ELF SHA-256 7ce4177e7dd8400a
descriptor's secure version 0
secure boot off, flash encryption off, eFuse secure version 0
ch26_version: done
```

The digest's first eight bytes are enough to find the ELF. On your computer:

```sh
shasum -a 256 code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch26_version
```

prints `e1859c0bfedf99f6…`, the same prefix. So keep every ELF you ship, named or
indexed by its SHA-256, and a device's report leads you to the file that
`espflash monitor --elf` needs. The golden files of `ch26_version` contain only the
lines that do not change between builds: the commit, the date and the digest are left
out, and the lines they keep are the same in esp32sim 0.5.0, the release the book pins.
On the Freenove board of Appendix I, the image esp32sim booted printed the same lines,
digest included: the descriptor is part of the image, not of the chip.

### Reproducible builds

If two builds of the same commit gave the same bytes, the commit alone would identify
an image, and anyone could check that a shipped image came from its source. The
descriptor's date stands in the way: a clean build records a new time.
esp-bootloader-esp-idf honors the reproducible-builds convention for that,
`SOURCE_DATE_EPOCH`: when the variable is set, its build script uses that time instead
of the clock.

The natural time to give it is the commit's own, which makes the descriptor's date
mean something too:

```sh
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct) \
    tools/fw.py s3 image -p ch26-silicon --bin ch26_version
```

The build script declares the variable with `cargo:rerun-if-env-changed`, so changing
it rebuilds the descriptor. To see whether that is enough, `ch26_version` was built
four times per chip, each time from an empty target directory, and the ELF and the
image espflash made from it were hashed (SHA-256, first eight bytes):

| Build | S3 ELF | S3 image | S31 ELF | S31 image |
| --- | --- | --- | --- | --- |
| `SOURCE_DATE_EPOCH=1796083200` (1 December 2026) | `ef528f7048791b14` | `0dba043ec57e488f` | `81a1f9ec8a861cea` | `ae8e039b8c79dfc9` |
| the same, from clean again | `ef528f7048791b14` | `0dba043ec57e488f` | `81a1f9ec8a861cea` | `ae8e039b8c79dfc9` |
| the same, in another target directory | `ef528f7048791b14` | `0dba043ec57e488f` | `81a1f9ec8a861cea` | `ae8e039b8c79dfc9` |
| without the variable | `aae054ed45b7bdea` | `cf5d11cf6cceff88` | `29d5914314922e34` | `230068d09b56002c` |

With the variable set, the bytes are the same, ELF and image, on both chips; without it,
the clock makes every clean build different. That holds for this program on one machine,
one toolchain and one lock file; a different toolchain or a different checkout path for
the source (which can end up in panic messages) needs the same check again before you
rely on it (`ch26_version` keeps no path, but the capstone does: built in another target
directory, its S3 image came out 1,168 bytes larger, as the first row of the profile
table shows). The commit line has the same property for free, since it changes only when
the source does.

### The secure version

The descriptor's `secure_version` field is for anti-rollback: a bootloader built
with ESP-IDF's anti-rollback option refuses an image whose secure version is below a
counter in the chip's eFuses, and the application raises the counter once a new version
has proven itself. It defends against an attacker installing an old, vulnerable,
correctly signed image, which Chapter 23's version policy cannot stop because the
attacker controls the update. esp-bootloader-esp-idf sets the field from its
configuration (`ESP_BOOTLOADER_ESP_IDF_CONFIG_SECURE_VERSION`, 0 by default), and
`ch26_version` prints both it and the eFuse counter, read with esp-hal's
`efuse::read_field_le`. Raising the counter burns eFuse bits, which leads to the next
section.

## Secure boot and flash encryption

Everything so far protects the Lab Monitor from accidents: a damaged download, a broken
version, a power cut. Two features of the chip protect it from people.

- **Secure boot** lets only signed software run. The mask ROM checks the bootloader's
  signature before it starts it, and the bootloader checks the application's, against a
  digest of your public key burned into the chip's eFuses. On the S3 it is Secure Boot
  v2 with RSA-3072 (RSA-PSS). An image you did not sign does not start, whoever
  flashes it: this is the signature Chapter 23's update check could not provide.
- **Flash encryption** keeps the flash's contents unreadable off the chip. The flash
  holds ciphertext (XTS-AES, with a 128- or 256-bit key on the S3), and the cache
  decrypts on the fly with a key that lives in an eFuse block no software can read.
  Someone who desolders the flash chip, or reads it over the serial port, gets noise,
  and with it neither your firmware nor the secrets in its data partitions.

Both are configured in **eFuses**: one-time programmable bits inside the chip, which
start at 0 and can be burned to 1, never back. That is their strength, since no
firmware can undo them, and their danger.

> [!IMPORTANT]
> Burning eFuses is permanent. Enabling secure boot with a key you then lose leaves a
> board that accepts no new firmware, ever. Enabling flash encryption in release mode
> turns off plaintext flashing over the serial port for good, and a wrong key or a
> half-finished first boot can leave the flash unreadable. Some settings also disable
> JTAG or download mode for good. Do not burn security eFuses on a board you cannot
> afford to lose: practice on a spare one, read Espressif's guide for your exact chip
> first (Appendix H), keep the keys backed up and safe, and never run an eFuse-burning
> command you copied without understanding each field it writes.

Where the esp-rs tools stand at the book's versions:

- **espflash bundles bootloaders built with ESP-IDF's default settings**, without secure
  boot or flash encryption (its `resources/bootloaders/manifest.yaml` lists the
  options). Nothing in the book's workflow can enable either by accident: on ESP-IDF
  chips it is the bootloader that enables them, on its first boot, when it was built to.
- **espflash does not sign or encrypt images.** It knows about the result: it reports
  both states in `board-info`, and it recognizes the ROM's Secure Download Mode, in
  which it turns off `--verify` and `--skip`, because that mode does not let it read the
  flash back. Signing is done with Espressif's `espsecure` (part of esptool), and eFuses
  are burned with `espefuse`; ESP-IDF's guides describe the order of steps. A bootloader
  built with secure boot enabled is given to espflash with `--bootloader`, and a signed
  application can be written with `espflash write-bin` to its partition.
- **On the firmware's side**, esp-hal reads the eFuses (`efuse::read_bit`,
  `efuse::read_field_le` and fields such as `SECURE_BOOT_EN` and `SPI_BOOT_CRYPT_CNT`,
  which `ch26_version` uses) and burns none. Its flash driver can read and write
  encrypted flash, and esp-bootloader-esp-idf's partition entries know whether they are
  encrypted; Chapter 21 noted that `as_flash_region` refuses an encrypted partition, so
  the settings would need `as_encrypted_flash_region`, whose region does not implement
  the NOR flash traits that `sequential-storage` needs.
- **In the emulator**, the eFuses are blank unless a board's model sets some (the
  Mosaico's has a read-protected HMAC key), so `ch26_version` reports everything off on
  both chips, as a new board from the factory would.

A sensible path for a product: develop with neither, as the book does; add signed
images in your update path first (Chapter 23's checker with a signature, or secure boot
with a bootloader built by ESP-IDF); try flash encryption in development mode, which
still allows reflashing, on a spare board; and switch to release mode only for
production, with a written procedure.

> [!NOTE]
> **S31:** esp-hal 1.3.0 has the S31's eFuse fields (`SECURE_BOOT_EN`,
> `SPI_BOOT_CRYPT_CNT`, `SECURE_VERSION` at their own bit positions), and `ch26_version`
> reads them there. ESP-IDF supports the S31 as a preview target, so its security
> features are not yet documented for production; do not burn security eFuses on an
> ESP-Mosaico.

## When the emulator and the board disagree

The emulator is a model, and models are wrong in places. Silicon is the reference, but
silicon runs your firmware too, and your firmware may be the thing that is wrong. When
the two disagree, neither wins by default. Five parties can be at fault, and it helps to
name them before you start:

1. **Your firmware**, which may depend on something the emulator happens to give: a
   pin that reads high when floating, a sensor that converts at once, a race that one
   interleaving hides.
2. **A library**: esp-hal, esp-rtos, esp-radio, a driver crate. The book found several
   such bugs with the emulator's help, from embassy-net's `flush` to esp-rom-sys's
   `strnlen` (Section 14 of the plan lists them).
3. **The toolchain**, which can emit code that is wrong, or right in a way the emulator
   does not execute.
4. **The emulator**, whose model of a peripheral or an instruction may differ from the
   chip.
5. **The board**: wiring, a supply, a strapping pin, a part that is not the one the
   schematic says.

### Deciding

The method narrows the difference until one side contradicts a document: the chip's
Technical Reference Manual, Espressif's register headers, the behavior of ESP-IDF on
silicon, or the emulator's own statement of what it models.

1. **Run the same bytes on both.** Flash the image the emulator booted (`fw.py flash`
   uses the same build and table) and compare the consoles line by line. If the
   difference disappears, it was the build, not the chip.
2. **Make it small.** Cut the firmware down while the difference stays: remove tasks,
   then peripherals, then everything after the line that differs. A program of fifty
   lines that shows it is worth more than the product that does.
3. **Find the first divergence.** In the emulator, `--trace-fn`, `--log-periph`,
   `--watch` and `--break` show what the firmware did up to the point (Chapter 7). On
   the board, prints, GPIO markers and a logic analyzer, or the debugger. On the S3 you
   can go further: esp32sim's repository has scripts (`hw/difftest.sh` and
   `hw/difftest-at.sh`, described in its `docs/hardware-testing.md`) that single-step a
   real S3 over its built-in JTAG and the emulator on the same flash dump, eFuses and
   strapping pins, and compare the registers after every instruction. It is how
   esp32sim checks its S3 model, and it finds the exact instruction where two runs part.
4. **Check that point against the documentation.** A register the model handles
   differently from the TRM is the emulator's; a sequence esp-hal writes that the TRM
   forbids is esp-hal's; a value only a board can show needs a reading from a board.
5. **Decide, and write down what you did not check.**

### The book's own cases

The book's plan keeps a list of every gap it found, and they fall into four kinds,
each settled a different way:

| Kind | Examples from the book | What settles it |
| --- | --- | --- |
| The model contradicts the documentation | the S3's timer groups counted the 80 MHz APB clock whatever clock was selected (Chapter 4, fixed by #480); the S3's RTC watchdog lacks stage 0's multiplier and fires at half time (Chapter 23); the S3's UART never cleared `REG_UPDATE`, so `Uart::new` spun (Chapter 24, fixed by #478) | the TRM and ESP-IDF's headers; a bug report with the register and the reference |
| The model leaves something out | no RMT on the S31 (Chapter 12), no light sleep on the S3 (Chapter 23), the S31's watchdogs do not count, the S3's data watchpoints never fire (Chapter 25), `--ble` does not know esp-radio's controller (Chapter 20) | the emulator's documentation; a feature request, not a bug report |
| A library may be wrong, and only silicon can say | esp-hal's `Rwdt::set_timeout` (1.3.0) divides every stage where the hardware stretches stage 0 only (Chapter 23); its S3 sleep configuration ignores `rtc_fastmem_pd_en` (in the Freenove board's first runs, RTC fast memory was kept anyway); LVGL on the S31's second core beside esp-radio hangs, in esp32sim or in esp-rtos (Chapter 25) | a measurement on a board, then a report to the library or to the emulator |
| A choice, not a fault | the NAT acknowledges TCP data before the host has it, as QEMU's does; it dials 10.0.2.2 literally, where QEMU's reaches the host (Chapter 18) | a discussion upstream, and a note in your own documentation |

The emulator found real library bugs too, by running the real code: esp-rom-sys's
`strnlen` cut LVGL's texts to one character (Chapter 17), and the same image would have
done it on a board. A deterministic emulator is often the best place to find a bug
that silicon would show only now and then.

The Freenove board added a case of the first party, of exactly the kind the list above
names: a pin's level when nothing drives it. esp32sim's SPI reads all ones from a MISO
line that nothing drives, and Chapter 24's thermocouple driver took all ones to mean
"no converter". On the board, the same undriven line read low, held there by the status
LED its breakout board puts on every pin, and the driver printed 0.00 °C frames as if a
converter were there. Neither the emulator nor the board was wrong: the firmware relied
on a level nothing promised it. The fix turns on the pin's pull-up, so a missing
converter reads all ones everywhere (Chapter 24). A second case was quieter. With no
broker on the network, `ch19_mqtt_telemetry` retried in silence, because the emulated
runs always found one at `localhost`; it now says once that the broker's name has no
address (Chapter 19). Both cases came from running the same bytes on both, step 1 of
the method.

### A case a board settled: T1's toolchains

The cleanest example of the method is a case that stayed open until a board came. In
Trial T1, `ch01_hello` built with `esp-1.98` ran in esp32sim, while the same source
built with `esp-1.99` or `esp-1.100` stopped during start-up. Built again with
`esp-1.99` (rustc 1.99.0.0) for this chapter and booted the same way, the run ends here
(emulated, esp32sim 0.5.0; the ROM's and bootloader's lines are as in Chapter 1,
and the application prints nothing):

```text
[emu] stop: Simcall(1073742467) — core0 849958 + core1 0 insns in 0.0s wall = 75.6 Minsn/s; emulated 0.004s (849984 cycles); 83 exceptions, 0 interrupts
[emu] last bus fault: write 0x1c38ff54
core0: pc=40000288   ps=00050936 wb=11 ws=0a80 sar=9 lcount=0 exccause=29 excvaddr=1c38ff54 epc1=403786f5 intenable=00c80402 interrupt=00000000 ccount=1244041 insns=849958
```

`exccause=29` is a store to an address that maps to nothing, `0x1c38ff54`, and
`xtensa-esp32s3-elf-addr2line` on the ELF puts `epc1` in `__naked_user_exception`,
the S3 runtime's handler for exceptions (xtensa-lx-rt's `__default_naked_exception`,
which its linker script gives that second name, and the name Trial T1 recorded): the
exception handler itself faulted, with a stack pointer (`a1 = 0x1c38ff00`) that points
nowhere, after 83 exceptions. T1's image stored to `0x1bd1c664` instead: the
addresses moved with the rebuild, the failure did not. Something in the start-up
code that 1.99 emits went wrong earlier, and the handler made it worse.

Who is wrong? The emulator ran the same start-up built by 1.98 without trouble, and
esp32sim's S3 core is checked against silicon in lock-step; but a newer compiler can
emit an instruction sequence that the lock-step runs never met. The decision needed one
run on a board:

- **If the 1.99 image fails on an S3 too**, the toolchain or esp-hal is at fault. The
  report goes to esp-rs (esp-hal, or Espressif's Rust fork), with the emulator's trace
  as evidence: `--trace-fn` shows the functions up to the first exception, and the
  run is the same every time.
- **If it runs on the S3**, esp32sim mis-executes something the newer compiler emits.
  The report goes to esp32sim. The lock-step scripts would find the instruction:
  `hw/difftest-at.sh` with the application's entry point runs both to it and steps
  from there.

One more emulated run narrowed the case first. Built with `esp-1.100` against esp-hal
1.3.0, whose S3 runtime is xtensa-lx-rt 0.24.0 instead of 0.23.0, the same `ch01_hello`
starts and prints its three steps in esp32sim (`09d66784`, 14 December 2026). So the
fault needs both the 0.23.0 start-up code and a newer compiler.

Then the Freenove board of Appendix I ran the same builds, on 16 December 2026, each
written with `espflash flash --monitor` while the board's UART bridge showed UART0. The
`esp-1.98` image started, as always. The `esp-1.99` image never printed a line of its
own: on UART0, the bootloader loaded it, and nine seconds later the ROM started again
(the lines between two boots):

```text
I (115) boot: Loaded app from partition at offset 0x10000
ESP-ROM:esp32s3-20210327
Build:Mar 27 2021
rst:0x10 (RTCWDT_RTC_RST),boot:0x2b (SPI_FAST_FLASH_BOOT)
```

ESP-IDF's bootloader leaves the RTC watchdog running when it starts the application,
with 9 s to go by default, and esp-hal's `init` stops it. An application that faults
before `init` never does, so the watchdog reset the chip, every nine seconds, for as
long as the board ran; on the USB port, the console disappeared and came back each time.
The `esp-1.100` image with esp-hal 1.2.3 did the same. The `esp-1.100` image with
esp-hal 1.3.0 started and printed its three steps, as it does in esp32sim.

The board agreed with the emulator in every case, so the second branch is closed:
esp32sim runs these images as silicon does, and the fault lies in esp-hal 1.2.3's
start-up code, xtensa-lx-rt 0.23.0, as the newer compilers build it. esp-hal 1.3.0's
runtime starts with `esp-1.100`, in esp32sim and on the board, and on 24 December the
same board ran the book's S3 programs built that way (Appendix I).

Before writing a report, search the tracker: the section below asks for it, and here it
paid. xtensa-lx-rt 0.24.0's changelog says "`Reset` now reaches `main` when built with
the rustc 1.99 Xtensa toolchain", and points to esp-hal's pull request
[#6497](https://github.com/esp-rs/esp-hal/pull/6497), merged on 15 October 2026. It
names the cause. xtensa-lx-rt 0.23.0 writes the S3's reset code, `Reset`, as several
`global_asm!` blocks in a row: the memory set-up, the timer comparators, then the
vector table's address (VECBASE), `__post_init` and `main`. Up to 1.98 the compiler
emitted a module's blocks in source order, so they formed one function. rustc 1.99
gives each block a symbol name, and the names sort in another order: the 1.99 image
still has the later blocks, but at `0x40378667`, before `Reset`, where nothing jumps
to them, and `Reset` ends after its first block. The disassembly of the two builds of
`ch01_hello` shows it (`xtensa-esp32s3-elf-objdump -d`, the end of `Reset`):

```text
esp-1.98:
403786cc:       0020c0          memw
403786cf:       13f000          wsr.ccompare0   a0
...
403786de:       13e720          wsr.vecbase     a2
403786e1:       ff4b21          l32r    a2, 40378410 <sym__post_init> (42010704 <__post_init>)
403786e4:       0002d0          callx4  a2
403786e7:       ff4c21          l32r    a2, 40378418 <sym_main> (4201073c <main>)
403786ea:       0002d0          callx4  a2

esp-1.99:
403786ec:       0020c0          memw
        ...

403786f0 <__default_naked_exception>:
403786f0:       200110          or      a0, a1, a1
403786f3:       ffd112          addmi   a1, a1, 0xffffff00
```

In the 1.99 image, nothing follows the copy of `.data`: the core runs on past the end
of `Reset` into the next function in memory, which is the exception handler that
esp32sim's `epc1` pointed at. It moves the stack pointer down by 256 bytes, as if an
exception had happened, and every pass makes things worse, until a store lands where
nothing is mapped. VECBASE is never set and `main` never runs, and on the board, `init`
never stops the bootloader's watchdog. The fix makes `Reset` a single block again, and
it shipped in xtensa-lx-rt 0.24.0 (dated 7 December 2026 in its changelog), the runtime
of esp-hal 1.3.0. esp-hal 1.2.3 keeps 0.23.0, and no 1.2 release carries the fix, so
there was nothing new to report: the book's case is a known bug, already fixed
upstream.

Notice how the work was shared. The emulator found the fault, showed the instruction
and the handler that faulted, narrowed it to two versions, and did so the same way
every time; the board only had to answer yes or no, four times; and a search of the
tracker found the cause. The book kept `esp-1.98` with esp-hal 1.2.3 (decision 12 of
the plan) until it could move to esp-hal 1.3 on both chips, because a newer toolchain
meant esp-hal 1.3 as well. That move waited for esp32sim's S31: esp-hal 1.3's
inter-processor calls use each RISC-V core's machine software interrupt, so its
start-up on the S31 writes the CLINT's MSIP register at `0x1000_0000`, and esp32sim's
S31 did not map the CLINT. The book reported it as esp32sim's issue #504, and its pull
request #505 models the CLINT and the software interrupt raised through it. With #505
merged, and #506, which lets the S3's RMT report its read address, the book moved to
esp-hal 1.3.0 and `esp-1.100` on both chips, and `esp-1.98`
is no longer needed (Appendix A).

### Writing the report

Chapter 7 told the story of esp32sim's issue #280 and what made it work: the setup
first, one finding per item, evidence for each claim, a fix only where the evidence is
solid, the smallest program that shows it, and what you did not check. Here is that
shape applied to the first row of the table above, as the book drafted it:

```text
Title: S3 timer groups count at the APB clock when the crystal is selected

Setup: esp32sim main at dbd421ae (CLI, macOS, Apple M4 Pro); firmware built with
esp-hal 1.2.3 and esp-rtos 0.4.0 (Rust esp-1.98), imaged with espflash 4.7.0
save-image --merge, booted with --chip s3 --boot rom.

What esp-hal does: it sets USE_XTAL (bit 9 of TIMG_TxCONFIG) to clock the timers
from the 40 MHz crystal (src/soc/esp32s3/clocks.rs) and computes its divider for
40 MHz.

What the model does: esp-periph/src/timg.rs counts APB ticks (80 MHz) whatever
USE_XTAL says, so a PeriodicTimer of 500 ms fires every 250 ms.

What the chip does: Espressif's register description for the S3 (the SVD behind
the esp32s3 crate 0.36.0) says of USE_XTAL: "1: Use XTAL_CLK as the source clock
of timer group. 0: Use APB_CLK". Not measured on silicon.

Reproduce: a short program (to attach) that prints the SYSTIMER's time at each of
five 500 ms timer-group interrupts; in the emulator they come 250 ms apart.

Not checked: the models of the other chips. The S31's follows USE_XTAL.
```

Each paragraph does one job. The setup lets a maintainer reproduce it on the first try.
The three "what" paragraphs separate the firmware's side, the model's side and the
chip's, each with a file or a document a reader can open. The reproduction is small and
attached. And the last line says where the evidence ends, so nobody spends a day on
what you already know. Before you file, search the open issues, try the emulator's
latest `main`, and keep your workaround in the code with a link to the issue, so you
remember to remove it when the fix lands.

This one was filed as esp32sim's issue
[#479](https://github.com/mikroverk/esp32sim/issues/479) on 9 December 2026, with the
C3's timer groups added, since its model had the same gap and the same register. The fix
came as pull request [#480](https://github.com/mikroverk/esp32sim/pull/480), which also
covered the C6 (where PCR selects the clock, issue #486) and was merged the next day.
esp32sim 0.5.0, the release the book pins, has it. Chapter 4's program keeps its
SYSTIMER alarm: that was the workaround, and with the fix either timer is right.

## Putting it together: from the emulator to a board

Taking the book's firmware to a board comes down to a few habits:

- **Flash what you tested.** `fw.py flash` builds as `fw.py run` does and writes the
  same partition table, so the board starts the image the emulator booted.
- **Identify every build.** The descriptor carries the version from `Cargo.toml` and the
  ELF's SHA-256 from espflash, the build script the commit; `ch26_version` prints them,
  and every ELF you ship is kept under its digest.
- **Check what the emulator could not.** The checklist above, chapter by chapter,
  becomes your release checklist; the Lab Monitor's list adds what Chapter 25 measured
  only in emulated time.
- **Measure, then decide.** `size -A` and `cargo bloat` for flash, the `.bss` and
  `.stack` rows for RAM, dev builds for iteration and release builds for tests.
- **Leave the eFuses alone** until you have a procedure, a spare board and a reason.
- **When the two disagree,** make the case small, find the first divergence, check it
  against a document, and report it so that it gets fixed for everyone.

## Common pitfalls

- **Reflashing a board that has run an update.** espflash writes the application to
  `ota_0` and leaves `otadata` alone, so if an earlier update selected `ota_1`, the
  bootloader keeps starting that old image and your new build seems to change nothing.
  Erase the selection with the flash: `tools/fw.py s3 flash -p lab-monitor --bin
  lab_monitor -- --erase-parts otadata,marker` (the marker too, for Chapter 25's
  product). The bootloader then starts `ota_0`, as on the first flash.
- **Settings that survive a reflash.** Data partitions are never written by `flash`, so
  a board keeps Chapter 21's settings and log from the previous firmware, in whatever
  format that firmware used. Erase them with `--erase-parts settings,log` when the
  format changed. You can meet this before the board does: run the old firmware, then
  the new one, on the same `--flash-file` (Chapter 21), and `tools/fw.py` leaves the
  data partitions as `flash` does.
- **A board that never enters download mode.** A sensor, a button or an LED on GPIO 0
  or GPIO 46, or a firmware that took over GPIO 19 and 20. Disconnect what is on the
  strapping pins and enter download mode by hand with BOOT and RESET.
- **A computer that holds GPIO 0.** A UART bridge's DTR line drives GPIO 0 on most
  boards, and a program that leaves it asserted makes every reset end in
  `waiting for download`. Clear DTR and RTS on that port, or unplug it.
- **A console that misses lines.** On the S3's own USB port, a reset restarts the port
  with the chip, and the lines printed in the first moments after a watchdog reset or
  a wake from deep sleep may never reach the computer. Watch UART0 when those lines
  matter, and let the firmware record what must survive (Chapter 23).
- **The wrong ELF in the monitor.** `espflash monitor --elf` with an ELF from another
  build names the wrong functions, confidently. Compare its SHA-256 with the one the
  device prints.
- **A golden file on a board.** The book's golden files come from emulated runs, with
  emulated timestamps and ideal sensors. On a board, compare the lines' order and
  content, not the numbers.
- **Timing figures carried over.** A number measured in emulated time is a figure about
  your firmware's work, not a deadline it will meet on silicon. Measure again.
- **A size measured in the wrong profile.** The capstone's dev image is 26 % larger
  than the release one on the S3 and 20 % on the S31; decide whether an update fits its
  slot with the release build.
- **Copying an eFuse command.** See the IMPORTANT note above: there is no undo.

## Summary

The emulator ran the real ROM, the real bootloader and your real image, so the step to
silicon is mostly a matter of writing the same bytes to a board. `espflash flash` does
it, `fw.py flash` makes sure the partition table is the one the emulator booted, and
`espflash monitor` with the ELF turns the console and its backtraces into something
readable. `board-info` comes first on a new board, and download mode by hand is the
way back from any firmware.

What changes is what the emulator always said it did not model: time, which becomes
physical and usually longer; the analog world; the radio; power; and the strapping pins,
which take part in every reset. The checklist turns every chapter's notes into checks.

Size and build time are measurements, not guesses: espflash and `size -A` for the image
and the RAM, `cargo bloat` for what is large, and the profile's settings, which change
both size and build time. The descriptor gives every build an identity: the version
from `Cargo.toml`, the ELF's digest from espflash, the commit from a build script.
Secure boot and flash encryption are configured in eFuses that cannot be undone, and
the book leaves them to Espressif's guides and a spare board.

When the emulator and the board disagree, neither is right by default: make the case
small, find where the two runs part, check that point against a document, and report it
with the setup, the evidence and the limits of what you checked. The book's own case
went that way: the newer toolchains, with esp-hal 1.2.3's start-up code, failed on a
real S3 as they did in esp32sim, so the fault was in the start-up code they built, not
in the emulator, and esp-hal's tracker already had the cause and the fix (#6497).

Every program of the book runs on a board with `fw.py flash`, and `board_run.py` runs
them all and compares each console with the emulator's. Appendix I records what the
first board, a Freenove ESP32-S3, showed, and keeps room for the boards to come.

That is the end of the book. You started with a chip that did not exist and finished
with firmware that runs on two architectures, tests itself on every change, and is
ready for the wall of a real lab.

## Exercises

1. **Your board's identity.** If you have an S3 board, run `espflash board-info` and
   `fw.py s3 flash -p ch26-silicon --bin ch26_version`, and write down what each says.
   Without one, extend `ch26_version` to print the chip's revision (esp-hal's
   `efuse::chip_revision`) and the MAC address, and run it on both emulated chips.
   *Hint:* `esp_hal::efuse::chip_revision` returns a `major` and a `minor` number, and
   `efuse::base_mac_address` the factory MAC; neither needs a peripheral.

2. **A dirty build.** Make `ch26-silicon`'s build script also record whether the working
   tree had uncommitted changes, and print `commit b9beaf8624f5+` for such a build.
   *Hint:* `git status --porcelain` prints nothing for a clean tree. Think about when
   Cargo reruns the script: a change to a source file does not, unless the script says
   `cargo::rerun-if-changed` for it.

3. **What one crate costs.** Measure what the configuration page of Chapter 25 adds to
   the S3's image and to its `.bss`, by building `lab_monitor` with the page's task
   left out, and compare with the 9,536 bytes of RAM Chapter 25 found.
   *Hint:* `cargo bloat --filter picoserve` lists the crate's functions; `size -A`
   before and after gives the sections.

4. **A report of your own.** Pick another entry of the table of the book's cases, for
   example the S3's RTC watchdog at half time, and write its report in the shape above,
   with the smallest program that shows it. Do not file it; compare it with Chapter 23's
   Emulator note and the plan's entry.
   *Hint:* esp-hal's `rtc_cntl` module and ESP-IDF's `rtc_wdt` code show the
   multiplier; Trial T8's numbers give the reproduction.

5. **Faster flash on a board.** On an S3 board, flash `ch14_rgb_panel` with
   `--flash-mode qio --flash-freq 80mhz` after `--`, and compare its missed refills and
   frame times with the default DIO (at 80 MHz too once esp-hal has started the PSRAM,
   as the section on speed says). Then set `PsramConfig`'s `ram_frequency` to 40 MHz,
   esp-hal 1.2.3's default, and compare again. Without a board, make both images with
   `espflash save-image --merge` and find where they differ: the bootloader espflash
   chose, and the image headers' mode and frequency (ESP-IDF's `esp_image_header_t`).
   *Hint:* check your module's datasheet for QIO and 80 MHz support first; if the board
   stops booting, flash again without the flags. `cmp -l` lists the bytes in which two
   files differ. An image header's mode is its third byte and its frequency the low
   half of the fourth; the bootloader's header keeps DIO, because the bootloader
   switches the flash to QIO itself.
