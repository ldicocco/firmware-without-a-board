# Appendix E · esp32sim Reference

esp32sim is the book's hardware. This appendix is the part of its documentation the
book relies on, in one place: the revision the book pins and why, how to install it,
the command-line flags and script commands the chapters use, the boards and devices it
models for the two chips, the browser page, the library crates, and how the book's
`tools/fw.py` drives it. The full references are in esp32sim's repository:
`docs/cli.md` lists every flag, `docs/boards.md` every board, and
`docs/peripherals.md` and `docs/esp32s31.md` what each chip models.

Everything here was checked against esp32sim's `main` at `50efed94` (7 December 2026)
and the `--help` of the CLI built from it.

## The revision the book pins

| | |
| --- | --- |
| Repository | <https://github.com/mikroverk/esp32sim> (MIT) |
| Revision | `main` at `50efed94`, 7 December 2026 |
| Latest release | `v0.4.0`, 15 November 2026, 446 commits earlier |
| Built with | `cargo build --release -p esp32sim` (Appendix A) |

The book pins a git revision rather than a release because `v0.4.0` lacks four fixes
its programs need, all of them on `main`:

| Issue | Fix | Needed by |
| --- | --- | --- |
| #392 | the S31's timer groups | `embassy-time` on the S31, which esp-rtos drives from TIMG0 (Chapter 5) |
| #396 | esp-hal's GPIO interrupts on the S31 | async GPIO on the S31 (Chapters 4 and 5) |
| #452 | SPI1 reads through the ROM | esp-storage reading flash (Chapter 21) |
| #373 | the S3's CPENABLE reset value | the S3's CPU state at reset, as silicon has it |

When a release contains all four, the book moves to it (open decision 7 of the plan),
and this appendix will name that release.

> [!NOTE]
> **Emulator:** `esp32sim --version` prints `esp32sim 0.4.0` on `main` too: the
> workspace's version is still 0.4.0 there. To know which revision you built, ask git
> in your checkout: `git rev-parse --short HEAD`.

## Installing

### From a release

Each release carries prebuilt tarballs for macOS on Apple silicon, Linux x86_64 and
Linux arm64 (<https://github.com/mikroverk/esp32sim/releases>). A tarball holds
`esp32sim`, its aliases `esp32sim-c3`, `esp32sim-c6`, `esp32sim-p4` and
`esp32sim-s31`, the quick start, the CLI reference, the getting-started guide and
`tools/fetch-rom-elfs.sh`. On macOS, Gatekeeper may refuse the first start of a
downloaded binary; allow it under System Settings, Privacy & Security.

A release is the easy way to try esp32sim. For the book's programs, build the pinned
revision instead, until a release has the fixes above.

### From source

```sh
git clone https://github.com/mikroverk/esp32sim
cd esp32sim
git checkout 50efed94
cargo build --release -p esp32sim
```

`-p esp32sim` builds only the command-line package, `esp32sim` and its aliases, into
`target/release/`; without it, Cargo builds the whole workspace. Appendix A copies the
binary into the book's `.tools/bin/`, where `tools/fw.py` looks first.

### The mask ROMs

Every run starts in the chip's mask ROM, as on silicon, and the ROM is Espressif's
code (Apache-2.0), not part of esp32sim. Its repository has a script that downloads
Espressif's `esp-rom-elfs` release 20260528 and checks every file's SHA-256:

```sh
sh tools/fetch-rom-elfs.sh DIR
```

| Chip | ROM file |
| --- | --- |
| ESP32-S3 | `esp32s3_rev0_rom.elf` |
| ESP32-S31 | `esp32s31_rev0_rom.elf` |
| ESP32 (classic), C3, C6, P4 | `esp32_rev300_rom.elf`, `esp32c3_rev3_rom.elf`, `esp32c6_rev0_rom.elf`, `esp32p4_rev0_rom.elf` and `esp32p4_rev300_rom.elf` |

esp32sim looks for the ROM in `--rom F`, then in the folder `ESP32SIM_ROM_DIR` names,
then in an ESP-IDF installation's `~/.espressif/tools/esp-rom-elfs/*/`. Without one it
stops at once with `no <chip> mask ROM ELF found`.

## The command line

```text
esp32sim [--chip s3|s31|...] --boot rom --flash-image flash.bin [--elf app.elf] [options]
esp32sim [--chip s3|s31|...] --boot rom --bootloader B.bin --ptable P.bin --app A.bin [options]
```

One binary serves every chip. `esp32sim-s31` is the same as `esp32sim --chip s31`, and
the default chip is the S3. The book always uses the first form, with the merged image
that `espflash save-image --merge` writes. The second form takes the three images an
ESP-IDF build produces; the book uses it once, to boot esp32sim's own LVGL demo in
Chapter 16.

Always give a limit, `--max-seconds` or `--exit-on`: a run without one goes on until
you stop it.

### Images and boot

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--chip s3\|s31` | the chip (default `s3`); also `esp32`, `c3`, `c6`, `p4` | 1 |
| `--boot rom` | start at the mask ROM's reset vector: ROM, bootloader, then the app (`app` skips the ROM and the bootloader) | 1, 2 |
| `--rom F` | the mask ROM ELF | 1 |
| `--flash-image F` | a whole flash image, written at offset 0 | 1 |
| `--bootloader F`, `--ptable F`, `--app F` | three images, written at 0x0, 0x8000 and 0x10000 | 16 |
| `--flash-mb N`, `--psram-mb N` | flash and PSRAM sizes. S3 defaults: 8 and 2. S31: 2 MiB of flash; `--board mosaico` sets 16 and its 16 MiB of in-package PSRAM | 8, 14 |
| `--flash-at OFFSET=FILE` | write a file into flash at a hex offset, such as a data partition's contents | 21 |
| `--elf F` | symbols for traces, profiles and backtraces (repeatable) | 2, 7 |
| `--board NAME` | the board model (below) | 3 |
| `--device SPEC` | with `--board custom`, wire one device on the bare S3 (below) | 9 |
| `--no-reboot` | stop at the first chip reset instead of rebooting from the ROM | (not used) |

### Running and ending

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--max-seconds S` | stop after S seconds of emulated time, reboots included | 1 |
| `--exit-on TEXT` | stop as soon as UART0 or USB-Serial-JTAG prints TEXT, with exit status 0; a run that ends any other way exits with 1 | 1, 10 |
| `--timeout DUR` | stop after DUR of wall-clock time (`500ms`, `5s`, `2m`), exit status 124 | 10 |
| `--console usb\|uart0\|both\|all\|none` | which consoles to print | 1, 7 |
| `--realtime` | pace emulated time to wall time, without the browser UI | 7 |
| `--web PORT` | serve the board at `http://127.0.0.1:PORT/`: display, buttons, knob, touch, consoles, audio (implies real time) | 7, 15 |

### Inputs

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--script F` | host actions at emulated times (below) | 3, 15 |
| `--imu-motion N` | `0` at rest, `1` a 30 s tilt, flip and shake script on guest time, for the IMUs and magnetometers of `waveshare-amoled18-v2`, `mosaico` and `custom` | 9, 17 |
| `--serial TEXT` | bytes into the USB-Serial-JTAG console before the run | 7 |
| `--inject DATA`, `--inject-on TEXT` | bytes into UART0, at the start or once UART0 printed TEXT | 7 |
| `--adc-raw PIN=COUNT` | a 12-bit count on an ADC pad before the first instruction | 13 |
| `--i2s-tone PORT:HZ:AMPLITUDE` | a continuous sine into I²S receive (`0:1000:0.5`) | 13 |
| `--mic-wav [PORT:]FILE` | a 16-bit PCM WAV into I²S receive, played once | 13 |
| `--sd IMAGE`, `--sd-rw IMAGE` | an SD card on the S3's SDMMC: copy-on-write, or written through to the file | 21 |

### Outputs

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--tft-png F` | the display's last frame as the glass shows it (`--gram-png F`: the controller's raw memory) | 11, 14 |
| `--wav F` | audio captured from I²S | 13 |
| `--pwm PIN` | a pin's PWM frequency and duty at the end of the run (LEDC or MCPWM) | 12 |
| `--adc PIN` | an ADC pad's last completed conversion | 13 |
| `--pcap F` | every Ethernet frame the Wi-Fi station sends and receives, in emulated time | 18 |
| `--vcd F` | GPIO edges and interrupt lines as a waveform for GTKWave or PulseView | 7 |
| `--buslog F` | GPIO edges, GP-SPI transactions and bit-banged panel bytes as readable text | 11 |
| `--no-dump` | leave the register dump out of the end-of-run report | 1 |

### Network and radio

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--wifi SPEC` | a virtual access point, `ssid=lab,psk=lab-password`, with DHCP, DNS and SNTP on 10.0.2.0/24 (the station is 10.0.2.15); up to 8 | 18 |
| `--wifi-nearby SPEC` | a network a scan lists but the station cannot join (ignored on the S31 at `50efed94`) | 18 |
| `--wifi-sta SPEC` | a virtual station that joins the firmware's own access point | 18 |
| `--net nat\|none[,epoch=S]` | forward traffic to the host's network (default) or refuse it; `epoch` fixes the SNTP clock for reproducible runs | 18, 19 |
| `--hostfwd tcp:HOST:HOSTPORT-GUEST:GUESTPORT` | publish a firmware port on the host, such as `tcp:127.0.0.1:8080-:80` (also `udp:`); on the S31, only once the firmware has set a MAC address, since its eFuse holds none at `50efed94` (Chapter 19) | 18, 19 |
| `--ble` | the virtual Bluetooth LE controller (S3); needs the application's `--elf`, and finds its functions by ESP-IDF's names, so esp-radio's firmware cannot use it at `50efed94` (Trial T6) | 20 |

### Debugging

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--trace-fn PREFIX` | log every call to functions whose names start with PREFIX, with arguments and caller (append `$` for an exact name) | 2, 7 |
| `--profile-blocks` | time per function, at full speed; needs `--elf` | 7 |
| `--log-periph` | log the first access to every peripheral register the model does not know | 7 |
| `--debug AREAS` | what the models print: `spi`, `i2c`, `gdma`, `lcd_cam`, `wifi`, `net`, `wifi-frames`, `usb` and more | 7, 18 |
| `--stub SYMBOL[=VALUE]` | return VALUE at once when execution reaches a function; needs `--elf` | 7 |
| `--break PC`, `--watch ADDR`, `--peek ADDR,N` | stop at an address, stop when a word changes, dump memory at the end | 7 |
| `--no-jit` | run the interpreter instead of compiled blocks: the oracle when a result looks wrong | 7 |

`--watch` is the emulator's own watchpoint. The S3 core's watchpoint registers,
`DBREAKA` and `DBREAKC`, are kept but never checked at the pinned revision, so
esp-hal's stack guard, which uses one, does not fire (Chapter 25).

Two environment variables matter: `ESP32SIM_ROM_DIR` (where the ROMs are) and
`ESP_EMU_DEBUG=a,b`, which acts as `--debug a,b` for every run.

### Resets

A software reset or a watchdog reset does not end a run: esp32sim logs it (`[emu] chip
reset at t=3.256s: cause 0x10 (RTCWDT_RTC_RESET)`) and boots again from the mask ROM,
through the bootloader, within the same emulated time. The flash keeps what the
firmware wrote. What else survives differs by chip at the pinned revision (Trial T8,
Chapter 23):

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| RAM and RTC (LP) memory | kept, as on silicon | cleared: each reset builds a fresh chip |
| RTC timer | keeps counting | starts again from zero |
| RTC watchdog | stages fire at half the programmed time; no interrupt status | does not count |
| Timer-group watchdogs | never fire | do not count |
| Light and deep sleep | never end | no driver in esp-hal 1.2.3 |

The bootloader is the real one in the image, so OTA slot choices after a reset are the
same as on a board.

## Script commands

A script (`--script F`) acts on the board at given emulated times, so a run with
input is as reproducible as one without. One action per line, `<seconds> <command>
[arguments]`; `#` starts a comment.

```text
# Illustrative: a button, the knob and a touch on the atech14 and a touch board.
0.5  press btn1 150       # hold button 1 for 150 ms
1.0  knob cw 3            # three detents clockwise
2.0  touch 240 240 1      # touch at (240, 240)
2.2  touch 240 240 0      # and release
3.0  stop
```

| Command | Arguments | What it does |
| --- | --- | --- |
| `press` | `PIN [MS]` | press a button for MS milliseconds (default 100) |
| `release` | `PIN` | release a button (drive it high) |
| `gpio` | `PIN 0\|1` | drive an input pin low or high |
| `knob` | `cw\|ccw [DETENTS]` | turn the board's rotary encoder |
| `touch` | `X Y 1\|0` | press the touch panel at (X, Y), or release it |
| `serial` | `TEXT` | a line into the USB-Serial-JTAG console |
| `uart0`, `uart1` | `TEXT` | a line into the UART's receive FIFO |
| `waituart0` | `TIMEOUT_S TEXT` | hold later actions until UART0 prints TEXT or the timeout passes |
| `adc` | `PIN VOLTS` | a constant voltage on an ADC pad |
| `adcwave` | `PIN FILE RATE_HZ` | a voltage waveform from a file of samples |
| `ble` | `connect`, `discover`, `read H`, `write H HEX`, `subscribe H`, `disconnect`, … | drive the virtual BLE central (with `--ble`) |
| `stop` | | end the run |

Buttons and the encoder are active low, with pull-ups, so `release` drives the pin
high. A PIN is a GPIO number or a name the board gives it:

| Board | Names |
| --- | --- |
| `atech14` | `btn1` (GPIO 17), `btn2` (GPIO 16), `sw` or `knob` (the encoder's switch, GPIO 9) |
| `mosaico` | `ai` (also `power`, `btn1`; GPIO 7), `boot` (also `btn2`; GPIO 61) |

## Boards per chip

| Chip | `--board` | Notes |
| --- | --- | --- |
| ESP32-S3 | `atech14` (default), `waveshare-lcd4b`, `waveshare-amoled18-v2`, `waveshare-cam`, `stopwatch`, `custom`, `none` | `waveshare-lcd4b`, `waveshare-amoled18-v2` and `waveshare-cam` need `--flash-mb 16 --psram-mb 8`; `stopwatch` defaults to them |
| ESP32-S3 | `socket:PATH`, `tcp:HOST:PORT` | a board in another process that keeps emulated time, with GPIO and UART (`docs/socket-board.md`; also the classic ESP32 and the C6; the S31 refuses it). Chapter 24's `lab-heater` is one |
| ESP32-S31 | `mosaico` (alias `esp-mosaico`), `none` | `mosaico` sets 16 MiB of flash and 16 MiB of PSRAM |

What each board wires, pin by pin, is in Appendix D and in esp32sim's
`docs/boards.md`. `tools/fw.py` passes `--board none` unless you give a board.

## The `custom` board

`--board custom` is a bare S3 with nothing on it but the parts you wire with
`--device`, each on its real bus. It is how the book gets the Lab Monitor's sensors
without a board that has them (Chapters 6, 9, 10, 11 and 17).

| Kind | SPEC | Example |
| --- | --- | --- |
| I²C device | `BUS:ADDR:MODEL` (bus 0 or 1, address 0x08 to 0x77) | `0:0x48:tmp102` |
| WS2812 strip | `PIN:LEDS:ws2812` (driven by RMT) | `38:8:ws2812` |
| SPI color panel | `SCLK:MOSI:CS:DC:MODEL` (`st7735`, `ili9341`, `ili9486`, `ili9488`) | `12:11:10:9:ili9341` |
| SPI monochrome panel | `SCLK:MOSI:CS:RS:nt7534` (also `st7565`) | |
| QSPI panel | `HOST:WIDTH:HEIGHT:XOFF:co5300` (on a GP-SPI host in quad mode) | |

The I²C models:

| Kind | Models |
| --- | --- |
| Temperature, humidity | `tmp102`, `max30205`, `aht10`, `aht20`, `aht21`, `htu21d`, `sht21`, `si7021` |
| Pressure | `bmp180`, `bmp280`, `bmp388`, `bmp390`, `ms5611`, `ms5837` |
| Motion | `adxl345`, `bma400`, `bmi160`, `bmi270`, `lis3dh`, `lis2dw12`, `lsm6ds3`, `mpu6500`, `mpu6886`, `mpu9250`, `lsm303dlhc-accel` |
| Magnetic field | `bmm150`, `qmc5883l`, `qmc5883p`, `lis2mdl`, `lsm303dlhc-mag` |
| Light, color, distance, thermal | `tcs34725`, `vl6180x`, `amg8833` |
| Power, health | `ina226`, `max30100`, `max30102` |
| Display, touch, keyboard | `sh1106`, `ft5x06`, `cardkb2` |

The addresses of the parts the book wires:

| Model | Addresses | Used for |
| --- | --- | --- |
| `tmp102` | 0x48–0x4B | the driver written from its datasheet (Chapter 9) |
| `aht20` | 0x38 | temperature and humidity |
| `sht21`, `htu21d` | 0x40 | temperature and humidity |
| `bmp280` | 0x76 or 0x77 | pressure |
| `ina226` | 0x40–0x4F | a bench supply's current and voltage |
| `tcs34725` | 0x29 | light and color |
| `vl6180x` | 0x29 by default | proximity |
| `amg8833` | 0x68 or 0x69 | the 8×8 thermal image |
| `bmi270`, `mpu6886` | 0x68 or 0x69 | tilt |
| `bmm150` | 0x10–0x13 | heading |
| `sh1106` | 0x3C or 0x3D | a 128×64 OLED |
| `cardkb2` | 0x5F | a keyboard (Chapter 17) |

The board has one slot per (bus, address) and one per panel kind, and the CLI refuses
a second device in either. Plan the addresses: an `ina226` and an `sht21` both answer
at 0x40 by default, so give the `ina226` another of its addresses (`0:0x41:ina226`),
and a `tcs34725` and a `vl6180x` cannot share 0x29 on one bus: put the
`vl6180x`, which accepts any address, elsewhere.

The I²C models attach to a controller, not to pins: bus 0 is `I2C0` and bus 1 is
`I2C1`, whichever GPIOs the firmware routes them to. They measure fixed values unless
the emulator's library changes them: 25 °C on the thermometers, 50 % relative humidity
on the AHT20, 1006.53 hPa on the BMP280, and a 5 V bus with 10 mV across the shunt on
the INA226 (Chapter 9). The motion sensors follow `--imu-motion 1`.

> [!NOTE]
> **Emulator:** the `cardkb2` model has a keyboard FIFO, but its host input is not
> yet exposed by the CLI, so a script cannot type on it at `50efed94`. A host test can:
> it holds the model through `SharedDevice` and calls its `press` (Chapter 17's
> exercises). The QMI8658 on `waveshare-amoled18-v2` reads zeros unless `--imu-motion
> 1` is given, where a board at rest would read 1 g (Chapter 17). The panels take software
> SPI or a GP-SPI host routed onto the same pins, but nothing is read back on MISO.

## The browser page

The same emulator, compiled to WebAssembly, runs in a browser tab at
<https://mikroverk.github.io/esp32sim/>. Choose *Configure a machine*, pick the board,
then your images: a bootloader, partition table and app, or a whole flash image such
as the one `tools/fw.py s3|s31 image` writes. Add the ELF for symbols and a script if
you like, and boot. Leave the ROM field empty and the page uses the site's copy.
Nothing is uploaded; the page reads the files in your browser.

The page has the board's display, buttons, knob, touch, consoles and audio, and with
a Wi-Fi spec a Network panel that shows the station's frames live. Two limits: a
browser has no sockets, so Wi-Fi reaches the virtual access point but not the real
network, and there is no native JIT, so heavy programs run slower than on the command
line. The demo `s31-mosaico` (esp32sim's LVGL compass on the ESP-Mosaico) is one click
away, and it is the reference for Chapters 16 and 17 on the S31.

> [!NOTE]
> **Emulator:** the page is rebuilt from esp32sim's `main` on every push, so it can be
> newer than the book's pinned revision. If a program behaves differently there and on
> your command line, the revision is the first thing to compare. `--web PORT` serves
> the same page from your own build at the pinned revision.

## The library crates

esp32sim is also a Rust library: the CLI is a thin program over these crates, and the
book's host workspace uses them for tests (Chapter 10) and board models (Chapter 24).
They are not on crates.io; the host workspace takes them from git at the pinned
revision, and the book's harness, `sim-harness`, wraps them for tests: booting an
image, running in emulated time, waiting for console lines, and connecting device
models from `esp_soc::devices` that a test holds and changes (Chapter 10). It also
selects the motion script, as `--imu-motion` does, and boots the demo images that
esp32sim's repository ships for its browser page, such as the Mosaico's C demo, which
have no ELF (Chapter 17). For the network, `Air` describes the access points and what is behind
them, as `--wifi`, `--wifi-nearby` and `--net` do; `Sim::clear_air` and `Sim::set_air`
take them off the air and put them back during a run; and `Collector` is a TCP server
inside the test, plugged into esp32sim's NAT as its transport (Chapter 18). `Lan`
generalizes it (Chapter 19): a server per port, built from `Peer`s, such as
`HttpFiles`, a `TlsServer` (rustls) around another peer, or `lab-broker`'s MQTT
`Broker`, and clients that dial the firmware's ports, such as `HttpRequest`.
`SimBuilder::board_model` boots a chip on any `BoardModel` instead of a named board,
and a `SharedDevice` is itself an `I2cDevice`, so a board of your own can put a model
on the bus that a test also holds (Chapter 24). The book's board is `lab-board`, the
Lab Monitor's carrier with its sensors added, and on the S3 with the product's LED ring
and tilt sensor (`with_extras`, Chapter 25); the CLI cannot load it, since `--board`
takes only esp32sim's own boards and `socket:`. A board that watches GPIO edges is
called at every tick of the chip's clock, so the host workspace builds it and
`sim-harness` optimized even in its dev profile (Chapter 25).

| Crate | What it is | Used in |
| --- | --- | --- |
| `emu-core` | what every emulated CPU shares: the bus contract, the `Core` trait, traps, clocks | indirectly |
| `esp-soc` | the machine around a chip: scheduler, device time, console capture, scripts, image loading, the `BoardModel` trait, the web server | 10, 24 |
| `esp-periph` | register-level models of the peripheral IP the chips share (UART, timers, GPIO, I²C, GP-SPI, LEDC, PCNT, RMT, I²S, …), and the `I2cDevice` trait of device models | 10, 24 |
| `xtensa-lx7` | the S3's CPU core | indirectly |
| `riscv-rv32` | the RISC-V cores of the C3, C6, P4 and S31 | indirectly |
| `esp32s3` | the S3: memory map, cache MMU, peripherals, its boards | 10, 24 |
| `esp32s31` | the S31: two harts, its peripherals, ROM and flash-MMU boot, `mosaico` | 10, 24 |
| `esp32sim` (in `cli/`) | the command-line program, and a library with its socket board (`esp32sim::socket_board`) | the CLI, 24 |

esp32sim's crate `esp32s31` has the same name as esp-hal's register crate for the
chip. The host workspace renames it, so both can appear in one dependency graph:

```toml
# Illustrative: the rename in code/host/Cargo.toml.
esp32sim-s31 = { package = "esp32s31", git = "https://github.com/mikroverk/esp32sim", rev = "50efed94" }
```

## How `tools/fw.py` drives it

`tools/fw.py s3|s31 run -p CRATE --bin BIN -- FLAGS` builds the program for the chip,
writes a merged flash image with espflash, and runs:

```text
esp32sim --chip s3|s31 --boot rom --rom .tools/roms/<chip's ROM> --flash-mb 4 \
    --flash-image <image> --elf <program> --console usb --board none FLAGS
```

- `--boot rom` boots the image as silicon does: mask ROM, espflash's bootloader, the
  partition table, then your app.
- `--flash-mb 4` matches the 4 MiB image that `espflash save-image --merge` writes.
  `fw.py` leaves it out when you give `--flash-mb` yourself or choose `--board mosaico`,
  which sets 16 MiB. When a crate's `partitions.csv` reaches past 4 MiB, `fw.py` passes
  espflash `--flash-size` with the next power of two (Chapter 25's table: 8 MiB), and
  the run needs a `--flash-mb` at least as large.
- `--elf` gives esp32sim the program's symbols for traces and backtraces.
- `--console usb` prints USB-Serial-JTAG, the console esp-println uses on both chips.
- `--board none` is replaced by your own `--board` when FLAGS has one.

Everything after `--` goes to esp32sim unchanged, so a chapter's run is a `fw.py` line
plus the flags of this appendix:

```sh
tools/fw.py s3 run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
```

`fw.py` finds esp32sim, espflash and the ROMs in `.tools/` first, then through the
variables `ESP32SIM`, `ESPFLASH` and `ESP32SIM_ROM_DIR`, then on your `PATH`. Its
exit status is esp32sim's, so a run with `--exit-on` fails a script or a CI job when
the line never comes (Chapter 10).
