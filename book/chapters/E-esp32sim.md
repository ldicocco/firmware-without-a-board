# Appendix E · esp32sim Reference

esp32sim is the book's hardware. This appendix is the part of its documentation the
book relies on, in one place: the release the book pins and why, how to install it,
the command-line flags and script commands the chapters use, the boards and devices it
models for the two chips, how esp32sim is checked against silicon, the browser page,
the library crates the book's host code uses, and how the book's `tools/fw.py`,
`tools/run_examples.py` and `tools/board_run.py` drive it. The full references are in
esp32sim's repository: `docs/cli.md` lists every flag, `docs/boards.md` every board, and
`docs/peripherals.md` and `docs/esp32s31.md` what each chip models.

Everything here was checked against esp32sim 0.5.0 (23 December 2026): its `docs/`,
its source, and the `--help` of its prebuilt binary.

## The release the book pins

| | |
| --- | --- |
| Repository | <https://github.com/mikroverk/esp32sim> (MIT) |
| Release | 0.5.0, tag `v0.5.0` (commit `df873fe5`), 23 December 2026 |
| Installed from | the release's prebuilt tarball, or built from the tag with `cargo build --release -p esp32sim` (Appendix A) |

Release 0.5.0 is the first with every fix and feature the book's programs need. The
release before it, 0.4.0 of 15 November 2026, lacks all of these, so until 0.5.0 the
book pinned revisions of esp32sim's `main`, the last `ab8af48c` of 19 December:

| Issue | Fix or feature | Needed by |
| --- | --- | --- |
| #392 | the S31's timer groups | `embassy-time` on the S31, which esp-rtos drives from TIMG0 (Chapter 5) |
| #396 | esp-hal's GPIO interrupts on the S31 | async GPIO on the S31 (Chapters 4 and 5) |
| #452 | SPI1 reads through the ROM | reading flash through the ROM, as esp-hal's flash driver does (Chapter 21) |
| #373 | the S3's CPENABLE reset value | the S3's CPU state at reset, as silicon has it |
| #475 | the S3's eFuse holds a wafer revision | the bootloader reports chip revision v0.2, as a real S3 of that revision does (Chapter 1) |
| #470 | `--flash-file`: a flash that outlives the run | settings across runs of the command line (Chapters 21 and 25) |
| #471 | the S31's flash as the firmware wrote it, read while the chip runs | the harness's `power_off` on the S31 (Chapter 21) |
| #462 | GP-SPI's received bytes through the S3's GDMA | SPI reads by DMA (Chapter 24) |
| #458, #459 | `waveshare-amoled175`, whose CST9217 reports two fingers | two fingers from a script (Chapter 15) |
| #482 | the `custom` board's FT5x06 takes the script's touches, contacts 0 to 4, and the page's | three fingers from a script (Chapter 15) |
| #487 | the S3's deep sleep, woken by the RTC timer | the sensor node that sleeps a minute at a time (Chapter 23) |
| #478 | the S3's UART `REG_UPDATE` clears when written, so esp-hal's `Uart::new` returns | the heater rig's serial line (Chapter 24) |
| #480 | the S3's timer groups count the crystal clock when a timer selects it | timer-group timers and esp-rtos's alarms at their set times on the S3 (Chapters 4, 5 and 7) |
| #484 | the S31 lists `--wifi-nearby`'s networks in a scan | the S31's scan (Chapter 18) |
| #473, #494 | the CO5300 keeps sleep, display on/off and brightness, and is black while off or asleep | the panel's state in the Mosaico's report, which showed the brightness the drivers left out (Chapters 11 and 14) |
| #504, #505 | the S31's CLINT, whose machine software interrupt esp-hal 1.3 uses between the cores | every S31 program: esp-hal 1.3's start-up writes the CLINT's MSIP register (Chapters 22 and 26) |
| #506 | the RMT reports `MEM_RADDR_EX`, and the S3's whole RMT RAM is decoded | the S3's status ring: esp-hal 1.3 checks the read address after every transmission, and the frame spans seven RAM blocks (Chapter 12) |

The last two rows are the book's own pull requests for its move to esp-hal 1.3:
without #505 every S31 program faults in its start-up, before `main`, and without #506
the S3's status ring ends every frame in `TxError::Underrun`.

> [!NOTE]
> **Emulator:** `esp32sim --version` prints `esp32sim 0.5.0`, and a build of a later
> `main` prints the same until the workspace's version moves on with the next release.
> To know which revision you built, ask git in your checkout: `git rev-parse --short
> HEAD`.

## Installing

### From a release

Each release carries prebuilt tarballs for macOS on Apple silicon, Linux x86_64 and
Linux arm64 (<https://github.com/mikroverk/esp32sim/releases>). A tarball holds
`esp32sim`, its aliases `esp32sim-c3`, `esp32sim-c5`, `esp32sim-c6`, `esp32sim-p4`
and `esp32sim-s31`, the license, the README, the quick start, the CLI reference, the
getting-started guide and `tools/fetch-rom-elfs.sh`, but not the browser page's files.
On macOS, Gatekeeper may refuse the first start of a binary downloaded with a browser;
allow it under System Settings, Privacy & Security.

Release 0.5.0's tarball is the book's emulator: Appendix A downloads it, checks its
SHA-256 against the release's `esp32sim-0.5.0-SHA256SUMS.txt`, and copies `esp32sim`
into the book's `.tools/bin/`.

### From source

From the folder that holds the book's repository, so that the two checkouts sit side by
side (Appendix A):

```sh
git clone https://github.com/mikroverk/esp32sim
cd esp32sim
git checkout v0.5.0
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
cd ../esp32sim
sh tools/fetch-rom-elfs.sh DIR
```

It runs from the esp32sim checkout; for the book, DIR is
`../firmware-without-a-board/.tools/roms`, where `tools/fw.py` looks first.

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
ESP-IDF build produces; the book uses it to boot esp32sim's own LVGL demo in Chapter 16,
and Chapter 1 shows it beside the first.

Always give a limit, `--max-seconds` or `--exit-on`: a run without one goes on until
you stop it.

The tables list every flag the book uses, with the chapters that use or explain it,
and a few more worth knowing, marked "(not used)". The "Chapters" column counts a
chapter's programs too: the `args` of their harness lines (Chapter 10) are esp32sim
flags.

### Images and boot

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--chip s3\|s31` | the chip (default `s3`); also `esp32`, `c3`, `c5`, `c6`, `p4` | 1, 16, 26 |
| `--boot rom` | start at the mask ROM's reset vector: ROM, bootloader, then the app (`app` loads the app's segments and jumps to its entry, skipping the ROM and the bootloader) | 1, 16, 26 |
| `--rom F` | the mask ROM ELF | 1, 2, 16 |
| `--flash-image F` | a whole flash image, written at offset 0 | 1 |
| `--bootloader F`, `--ptable F`, `--app F` | three images, written at 0x0, 0x8000 and 0x10000 | 1, 16 |
| `--flash-mb N`, `--psram-mb N` | flash and PSRAM sizes. S3 defaults: 8 and 2. S31: 2 MiB of flash; `--board mosaico` sets 16 and its 16 MiB of in-package PSRAM | 3, 8, 14–17, 24, 25 |
| `--elf F` | symbols for traces, profiles and backtraces (repeatable) | 1, 2, 7, 26 |
| `--board NAME` | the board model (below) | 3 and after |
| `--device SPEC` | with `--board custom`, wire one device on the bare S3 (below) | 6, 9, 10, 11, 15, 24 |
| `--strap HEX` | the chip's raw GPIO_STRAP value, the strapping pins' levels at reset; with `--reset-cause`, `--efuse-regs` and `--regs-init`, it reproduces a real chip's boot state for the lock-step tests (below) | 26 |
| `--flash-file F` | the whole flash as a file that outlives the run: loaded at the start when it holds an image (it then wins over `--flash-image`, which only seeds a new file), written back at the end and on Ctrl-C, through a temporary file and a rename | 21, 25 |
| `--flash-out F` | the flash as the run left it, written to F at the end; the next run does not read it | (not used) |
| `--flash-at OFFSET=FILE` | write a file into flash at a hex offset, on top of `--flash-image` or `--flash-file`; `tools/fw.py` writes a fresh bootloader, partition table and application this way when a run keeps its flash in a file | 21 |
| `--no-reboot` | stop at the first chip reset instead of rebooting from the ROM | (not used) |

### Running and ending

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--max-seconds S` | stop after S seconds of emulated time, reboots included | 1 and after |
| `--exit-on TEXT` | stop as soon as UART0 or USB-Serial-JTAG prints TEXT, with exit status 0; a run given `--exit-on` that ends any other way exits with 1 | 1, 10 and after |
| `--timeout DUR` | stop after DUR of wall-clock time (`500ms`, `5s`, `2m`), exit status 124 | 7 |
| `--console usb\|uart0\|both\|all\|none` | which consoles to print; `--exit-on` still watches a console turned off (`none` for Chapter 7's defmt run, whose binary frames are not text) | 1, 7 |
| `--realtime` | pace emulated time to wall time, without the browser UI | 7, 10, 18, 19 |
| `--web PORT` | serve the board at `http://127.0.0.1:PORT/`: display, buttons, knob, touch, consoles, audio, and with `--wifi` a Network panel (implies real time) | 7, 10, 15, 18 |
| `--web-dir DIR` | where the page's files are (esp32sim's `web` folder); without it, esp32sim looks for `web` beside the binary and up to three folders above it, so a binary copied to `.tools/bin` serves only 404s | 7 |

### Inputs

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--script F` | host actions at emulated times (below) | 1, 3, 4, 5, 12, 13, 15–17 |
| `--imu-motion N` | `0` at rest, `1` a 30 s tilt, flip and shake script on guest time, for the IMUs and magnetometers of `waveshare-amoled18-v2`, `waveshare-amoled175`, `mosaico` and `custom` (where it also makes the AHT20 drift) | 9, 17 |
| `--adc-raw PIN=COUNT` | a 12-bit count on an ADC pad before the first instruction | 13 |
| `--i2s-tone PORT:HZ:AMPLITUDE` | a continuous sine into I²S receive (`0:1000:0.5`) | 13 |
| `--mic-wav [PORT:]FILE` | a 16-bit PCM WAV into I²S receive, resampled to the firmware's rate and played once | 13 |
| `--rtc-epoch S` | start the board's real-time clock set to S (Unix seconds), as a board whose battery kept it; only `waveshare-amoled175`'s PCF85063A takes it | (not used) |
| `--sd IMAGE`, `--sd-rw IMAGE` | an SD card on the S3's SDMMC: copy-on-write, or written through to the file | 21 |
| `--sd-prg-us N` | the card's busy time after a write or an erase, in emulated microseconds (default 0: at once) | 21 |
| `--serial TEXT` | bytes into the USB-Serial-JTAG console before the run | (not used) |
| `--inject DATA`, `--inject-on TEXT` | bytes into UART0, at the start or once UART0 printed TEXT | (not used) |

### Outputs

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--tft-png F` | the display's last frame as the glass shows it (`--gram-png F`: the controller's raw memory) | 1, 11, 14, 16, 17 |
| `--wav F` | audio captured from I²S | 1, 13 |
| `--pwm PIN` | a pin's PWM frequency and duty at the end of the run (LEDC or MCPWM; repeatable) | 12, 26 |
| `--adc PIN` | an ADC pad's last completed conversion: its 12-bit count and how many there were (repeatable) | 13 |
| `--pcap F` | every Ethernet frame the Wi-Fi station sends and receives, in emulated time | 18 |
| `--vcd F` | GPIO edges and interrupt lines as a waveform for GTKWave or PulseView | 1, 3, 5 |
| `--buslog F` | GPIO edges, GP-SPI transactions and bit-banged panel bytes as readable text | 3, 14 |
| `--no-dump` | leave the register dump out of the end-of-run report | 7 |

### Network and radio

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--wifi SPEC` | a virtual access point, `ssid=lab,psk=lab-pass-2026`, with DHCP, DNS and SNTP on 10.0.2.0/24 (the station is 10.0.2.15); repeat it for more, up to 8 | 18, 19, 23, 25 |
| `--wifi-nearby SPEC` | a network a scan lists but the station cannot join, `ssid=Workshop,chan=11,rssi=-67` (`secure=1` for a protected one); needs `--wifi`; on the S31 too (#484) | 18 |
| `--wifi-sta SPEC` | a virtual station that joins the firmware's own access point, `ssid=NAME,psk=PASSPHRASE` | 18 |
| `--net nat\|none[,epoch=S][,station=A.B.C.D]` | forward traffic to the host's network (default) or refuse it; `epoch` fixes the SNTP clock for reproducible runs; `station` leases the firmware another address, such as the host's own on its LAN, so what it announces is reachable there (new in 0.5.0, not used by the book); an unknown mode or key is refused | 18, 19, 23, 25 |
| `--hostfwd tcp:HOST:HOSTPORT-GUEST:GUESTPORT` | publish a firmware port on the host, such as `tcp:127.0.0.1:8080-:80` (also `udp:`); needs `--wifi` with `--net nat`, or `--wifi-sta`, which forwards to the firmware's own access point (Chapter 18's setup page). On the S31 without a board, only once the firmware has set a MAC address, since that chip's eFuse holds none in 0.5.0 (Chapter 19); on `--board mosaico` the eFuse has one (Chapter 25) | 18, 19 |
| `--ble` | the virtual Bluetooth LE controller (S3); needs the application's `--elf`, and finds its functions by ESP-IDF's names, so esp-radio's firmware cannot use it in 0.5.0 (Trial T6) | 20, 26 |

### Debugging

| Flag | What it does | Chapters |
| --- | --- | --- |
| `--trace-fn PREFIX` | log every call to functions whose names start with PREFIX, with arguments and caller (append `$` for an exact name; repeatable) | 2, 5, 7, 26 |
| `--trace`, `--trace-from N` | a trace of every instruction, from instruction N; with N past the end of the run, only the exceptions | 2 |
| `--profile-blocks` | instructions per function, at full speed; needs `--elf` | 7 |
| `--profile` | the busiest PCs by instruction count; single-steps, and keeps idle cores stepping, so an idle core shows as a hot `waiti` | 5, 24, 25 |
| `--coverage` | the code that ran, per function | 7 |
| `--irq-latency` | per interrupt line, the cycles from the request reaching a core to the core taking it | 4, 7, 26 |
| `--log-periph` | log the first access to every peripheral register the model does not know (S3; the S31 lists them in its end-of-run report) | 1, 7, 26 |
| `--debug AREAS` | what the models print: `mmio` (every peripheral access), `i2c`, `spi`, `gdma`, `lcd_cam`, `wifi`, `net`, `wifi-frames`, `usb` and more; names or prefixes, such as `lcd` | 1, 7, 9, 14, 18 |
| `--break PC`, `--watch ADDR` | stop when a core reaches PC, or when the word at ADDR changes, with a register dump | 2, 5, 7, 25, 26 |
| `--peek ADDR,N`, `--disasm ADDR,N` | dump memory, or disassemble N instructions, at the end of the run | 2, 7, 14 |
| `--stop-after-exceptions N` | stop after N exceptions, for a run that faults in a loop | 7 |
| `--regstat F` | access counts per register, written at exit; refused on the S31 in 0.5.0 | 7 |
| `--no-jit` | run the interpreter instead of compiled blocks: the oracle when a result looks wrong | 7 |
| `--approximate-timing` | a timing model instead of one cycle per instruction (S3 only, with `--approximate-memory` and `--approximate-cache`); not in 0.5.0's `docs/cli.md`, and no run in the book uses it | 7 |
| `--stub SYMBOL[=VALUE]` | return VALUE at once when execution reaches a function; needs `--elf` | (not used) |

`--watch` is the emulator's own watchpoint. The S3 core's watchpoint registers,
`DBREAKA` and `DBREAKC`, are kept but never checked in 0.5.0, so
esp-hal's stack guard, which uses one, does not fire (Chapter 25).

Two environment variables matter: `ESP32SIM_ROM_DIR` (where the ROMs are) and
`ESP_EMU_DEBUG=a,b`, which acts as `--debug a,b` for every run.

### Resets

A software reset, a watchdog reset or a wake from deep sleep does not end a run:
esp32sim logs it, as in
`[emu] chip reset at t=3.256s: cause 0x10 (RTCWDT_RTC_RESET)`, and boots again from
the mask ROM, through the bootloader, within the same emulated time. The flash keeps
what the firmware wrote. What else survives differs by chip in 0.5.0 (Trial T8,
Chapter 23):

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| RAM and RTC (LP) memory | kept, as on silicon | cleared: each reset builds a fresh chip |
| RTC timer | keeps counting | starts again from zero |
| RTC watchdog | stages fire at half the programmed time; no interrupt status | does not count |
| Timer-group watchdogs | never fire | do not count |
| Deep sleep | ends at the RTC timer's alarm, with reset cause 5 (`DSLEEP`); no other source wakes it | not tried: `docs/esp32s31.md` lists no sleep, and Trial T8 ran before esp-hal had an S31 driver |
| Light sleep | never ends | not tried, as for deep sleep |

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

| Command | Arguments | What it does | Chapters |
| --- | --- | --- | --- |
| `press` | `PIN [MS]` | press a button for MS milliseconds (default 100) | 3, 4, 5, 12 |
| `release` | `PIN` | release a button (drive it high) | (not used) |
| `gpio` | `PIN 0\|1` | drive an input pin low or high | 3, 4, 5 |
| `knob` | `cw\|ccw [DETENTS]` | turn the board's rotary encoder | 12 |
| `touch` | `X Y 1\|0 [CONTACT]` | press the touch panel at (X, Y), or release it; CONTACT numbers a finger after the first: 1 on `waveshare-amoled175`, whose CST9217 reports two, and 1 to 4 on the `custom` board's `ft5x06` | 15, 16, 17 |
| `adc` | `PIN VOLTS` | a constant voltage on an ADC pad | 13 |
| `adcwave` | `PIN FILE RATE_HZ` | a voltage waveform from a file of samples | 13 |
| `serial` | `TEXT` | a line into the USB-Serial-JTAG console | (not used) |
| `uart0`, `uart1` | `TEXT` | a line into the UART's receive FIFO | (not used) |
| `keypad` | `KEY down\|up` | press or release a key of `cardputer-adv`'s keyboard, by its label | (not used) |
| `power` | `key 0\|1`, `usb 0\|1`, `battery MV PERCENT`, `battery none` | the power key, USB power and battery of `waveshare-amoled175`'s AXP2101 | (not used) |
| `waituart0` | `TIMEOUT_S TEXT` | hold later actions until UART0 prints TEXT or the timeout passes | (not used) |
| `ble` | `connect`, `discover`, `read H`, `write H HEX`, `subscribe H`, `disconnect`, … | drive the virtual BLE central (with `--ble`) | (not used) |
| `stop` | | end the run | (not used) |

The book's scripts are in each chapter's crate, under `scripts/`. Its tests write
theirs as text: `TouchScript` builds the `touch` lines of a gesture (Chapter 15), and
`Sim::press` and `Sim::turn_knob` write a `press` or `knob` line for the present
moment and load it in place of the script's remaining actions.

Buttons and the encoder are active low, with pull-ups, so `release` drives the pin
high. A PIN is a GPIO number or a name the board gives it:

| Board | Names |
| --- | --- |
| `atech14` | `btn1` (GPIO 17), `btn2` (GPIO 16), `sw` or `knob` (the encoder's switch, GPIO 9) |
| `mosaico` | `ai` (also `power`, `btn1`, `button`; GPIO 7), `boot` (also `btn2`; GPIO 61) |

## Boards per chip

| Chip | `--board` | Notes |
| --- | --- | --- |
| ESP32-S3 | `atech14` (default), `waveshare-lcd4b`, `waveshare-amoled18-v2`, `waveshare-amoled175`, `waveshare-cam`, `stopwatch`, `cardputer-adv`, `custom`, `none` | `waveshare-lcd4b`, `waveshare-amoled18-v2`, `waveshare-amoled175` and `waveshare-cam` need `--flash-mb 16 --psram-mb 8`; `stopwatch` defaults to them. `waveshare-amoled175` (alias `amoled175`) is the one whose touch controller, a CST9217, reports two fingers (Chapter 15) |
| ESP32-S3 | `socket:PATH`, `tcp:HOST:PORT` | a board in another process that keeps emulated time, with GPIO and UART (`docs/socket-board.md`; also the classic ESP32 and the C6). Chapter 24's `lab-heater` is one, on GPIO and UART1. esp-hal's `Uart::new` hung on the S3 before #478 (Trial T14) |
| ESP32-S31 | `mosaico` (alias `esp-mosaico`), `none` | `mosaico` sets 16 MiB of flash and 16 MiB of PSRAM. The CLI refuses `socket:`; through the library a `SocketBoard` reaches the S31's GPIO inputs, but the chip's outputs and its UART never reach the peer (T14) |
| both, through the library | `lab-board` (the book's) | the Lab Monitor's carrier, `waveshare-lcd4b` or `mosaico`, with its sensor board; the CLI cannot load it (Chapters 24 and 25) |

What each board wires, pin by pin, is in Appendix D and in esp32sim's
`docs/boards.md`. `tools/fw.py` passes `--board none` unless you give a board.

## The `custom` board

`--board custom` is a bare S3 with nothing on it but the parts you wire with
`--device`, each on its real bus. It is how the book gets the Lab Monitor's sensors
without a board that has them (Chapters 6, 9, 10, 11 and 17), and an FT5x06 touch
controller (Chapter 15). On the command line it is the S3's only; the harness builds
it on the S31 too, through the library (Chapter 10).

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
| Display, touch, keyboard | `sh1106`, `serlcd`, `ft5x06`, `cardkb2` |
| Clock | `pcf8523` |
| GPIO expanders | `pcf8574`, `pcf8574a`, `mcp23008`, `mcp23017` |
| Haptics, radio | `drv2605l`, `rda5807m` |
| NFC | `pn532` at 0x24, a card reader with an ISO 14443A tag (a MIFARE Classic 1K or an NTAG213) |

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
| `bmi270`, `mpu6500`, `mpu6886` | 0x68 or 0x69 | tilt (the MPU-6500 is `lab-board`'s, Chapter 25) |
| `bmm150` | 0x10–0x13 | heading |
| `sh1106` | 0x3C or 0x3D | a 128×64 OLED |
| `ft5x06` | 0x38–0x3E | a touch panel (Chapter 15) |
| `cardkb2` | 0x5F | a keyboard (Chapter 17) |

The board has one slot per (bus, address) and one per panel kind, and the CLI refuses
a second device in either. Plan the addresses: an `ina226` and an `sht21` both answer
at 0x40 by default, so give the `ina226` another of its addresses (`0:0x41:ina226`),
and a `tcs34725` and a `vl6180x` cannot share 0x29 on one bus: put the
`vl6180x`, which accepts any address, elsewhere. The `ft5x06` and the `aht20` share
0x38, so not both on one bus either. Models the book does not use crowd the same
addresses: the `pcf8523` answers at 0x68 like the `amg8833`, the `pcf8574a` at 0x38 to
0x3F, and the `rda5807m` takes both 0x10 and 0x11.

The I²C models attach to a controller, not to pins: bus 0 is `I2C0` and bus 1 is
`I2C1`, whichever GPIOs the firmware routes them to. They measure fixed values unless
the emulator's library changes them: 25 °C on the thermometers, 50 % relative humidity
on the AHT20, 1006.53 hPa on the BMP280, and a 5 V bus with 10 mV across the shunt on
the INA226 (Chapter 9). The motion sensors follow `--imu-motion 1`.

> [!NOTE]
> **Emulator:** the `cardkb2` model has a keyboard FIFO, but its host input is not
> yet exposed by the CLI, so a script cannot type on it in 0.5.0 (`keypad` is the
> Cardputer ADV's own keyboard). A host test can: it holds the model through
> `SharedDevice` and calls its `press` (Chapter 17's exercises). The `ft5x06` takes the
> script's touches, contacts 0 to 4, and the page's (Chapter 15). The QMI8658 on
> `waveshare-amoled18-v2` reads zeros unless `--imu-motion 1` is given, where a board
> at rest would read 1 g (Chapter 17). The panels take software SPI or a GP-SPI host
> routed onto the same pins, but nothing is read back on MISO. A board of your own
> can answer on MISO, by DMA too (Chapter 24).

## Checking the emulator against silicon

esp32sim's `docs/hardware-testing.md` describes how each chip model is compared with
hardware. The S3's is the strictest: JTAG lock-step. Two scripts in the repository's
`hw/` folder drive a real S3 over its built-in USB-JTAG adapter (with OpenOCD and GDB)
and the emulator side by side, from the same flash dump, the eFuses and strapping pins
read from the chip (given to the emulator as `--strap` and `--efuse-regs`), and the
peripheral reset state dumped at `reset halt`:

```sh
# Illustrative, with an S3 board on USB.
cd ../esp32sim
hw/difftest.sh 8000                # reset, then single-step 8000 instructions on both, and diff
hw/difftest-at.sh 403c8948 6000    # run both to a PC (here the bootloader's entry), then step 6000
```

`hw/compare.py` compares the program counter, the address registers, `PS` and
`WINDOWBASE` after every instruction, ignoring what single-stepping itself changes,
and prints the first instruction where the two runs part. The document reports the
ROM's reset path (8,000 steps) and 3,000 steps of the ESP-IDF 5.5 bootloader without a
divergence. The C3 and C6 are checked by comparing a board's console with the
emulator's; the S31 is not checked against silicon at all (Appendix D). Chapter 26
uses the scripts as the last step of settling a disagreement between the emulator and
a board. The book's own comparison, every emulated S3 program's console on a real board
beside esp32sim's, is in Appendix I.

## The browser page

The same emulator, compiled to WebAssembly, runs in a browser tab at
<https://mikroverk.github.io/esp32sim/>, with demos one click away. To run your own
firmware, press *Configure a machine*. The form takes a board (`none` for a bare S3,
`esp32s31` for a bare S31, or a named board), flash and PSRAM sizes (choosing a board
fills in its own; give 4 MB of flash for `fw.py`'s images, 8 MB for Chapter 25's Lab
Monitor, whose partitions end at 6.1 MiB), an optional Wi-Fi spec as
`--wifi` writes it, and files: the mask ROM ELF, `bootloader.bin`,
`partition-table.bin`, `app.bin`, the app's ELF for symbols, and a script. Only the app
is required. Leave the ROM empty and the page uses the site's copy of the chip's ROM.
Nothing is uploaded; the page reads the files in your browser.

In 0.5.0 the form has no field for a merged flash image, though the site's front page
mentions one, so `tools/fw.py s3|s31 parts -p CRATE --bin BIN` cuts the merged image
into the three files, in a folder beside it (Chapter 1). On both chips, switch from the
UART0 tab the page opens with to the USB tab, where esp-println's lines appear, as on
the command line.

The page has the board's display, buttons, knob, touch, consoles and audio, and with
a Wi-Fi spec a Network panel that shows the station's frames live. Its limits:

- **Built-in boards only.** The page runs esp32sim's own boards. A firmware written
  for `lab-board` (Chapters 24 and 25) runs there on its plain carrier,
  `waveshare-lcd4b` or `mosaico`, where it reports its sensor board missing and
  carries on; the product on `lab-board` needs the harness. The book publishes no
  links to its own images; load them by hand as above.
- **No real network.** A browser has no sockets, so Wi-Fi reaches the virtual access
  point and its services, but not the internet.
- **Slower.** The page compiles blocks to WebAssembly rather than to native code, so
  heavy programs run slower than on the command line. It runs in real time, as
  `--realtime` does.

The demo `s31-mosaico` (esp32sim's LVGL compass on the ESP-Mosaico) is the reference
for Chapters 16 and 17 on the S31.

> [!NOTE]
> **Emulator:** the page is rebuilt from esp32sim's `main` on every push, so it can be
> newer than the release the book pins. If a program behaves differently there and on
> your command line, the version is the first thing to compare. `--web PORT` serves
> the same kind of page from your own copy of 0.5.0 (with `--web-dir ../esp32sim/web`
> from the book's checkout, since the prebuilt binary does not carry the page).

## The library crates

esp32sim is also a Rust library: the CLI is a thin program over these crates, and the
book's host workspace (`code/host`) uses them for tests (Chapter 10) and board models
(Chapter 24). They are not on crates.io; the host workspace takes them from git at the
tag `v0.5.0`.

| Crate | What it is | What the book's host code takes from it | Chapters |
| --- | --- | --- | --- |
| `emu-core` | what every emulated CPU shares: the bus contract, the `Core` trait, traps, clocks | nothing directly | |
| `esp-soc` | the machine around a chip, generic over it: scheduler, device time, console capture, scripts, image loading, boards, the device models, the Wi-Fi air and its NAT | `Machine` (with `flash_image()`, the whole flash as the firmware left it), `Soc`, `SocBus`, `Stop`, `Board`, `BoardModel`, `board::{VirtualCycle, BoardEdge, SpiPins, ConfigurableBoard, DeviceSpec}`, `devices` (`PointerThermometer`, `Aht20`, `Bmp280`, `Ina226`, `Tcs34725`, `Amg8833`, `Mpu6500`, `Ws2812Chain`, `ImuMotion`), `wifi::{ApConfig, BeaconAp, StationLink}`, `nat::{Nat, NatTransport}`, `uart`, `pins`, `png` | 10, 18, 24, 25 |
| `esp-periph` | register-level models of the peripheral IP the chips share (UART, timers, GPIO, I²C, GP-SPI, LEDC, PCNT, RMT, I²S, SDMMC, …) | `i2c::I2cDevice`, the trait of every I²C device model; `sdmmc::{SdStore, SdCardConfig}`; `AnalogSource` | 10, 13, 21, 24 |
| `xtensa-lx7` | the S3's CPU core | nothing directly | |
| `riscv-rv32` | the RISC-V cores of the C3, C6, P4 and S31 | nothing directly | |
| `esp32s3` | the S3: memory map, cache MMU, peripherals, its boards | `machine(mac)`, `Machine`, `S3`, `board::make_board`, `bus::SocBus`, `i2c::I2c` | 10, 24 |
| `esp32s31` | the S31: two harts, its peripherals, ROM and flash-MMU boot, `mosaico` | `machine`, `Machine`, `S31`, `board::make_board`, `soc::{SocBus, BoardInputs}` | 10, 24 |
| `esp32sim` (in `cli/`) | the command-line program, and a library with its socket board | `socket_board::{SocketBoard, Endpoint}`: `SocketBoard::connect(&Endpoint::Unix(path), chip, clock_hz)` | 24 |

Both chip crates have the same names as esp-hal's register crates for the chips
(`esp32s3`, `esp32s31`). The host workspace renames them, so both can appear in one
dependency graph:

```toml
# esp32sim's crates at the release the book pins, 0.5.0 of 23 December 2026
# (Appendix E). Both chip crates are renamed, since esp-hal's register crates have
# the same names (`esp32s3`, `esp32s31`).
[workspace.dependencies]
esp-soc = { git = "https://github.com/mikroverk/esp32sim.git", tag = "v0.5.0" }
esp32sim-s3 = { package = "esp32s3", git = "https://github.com/mikroverk/esp32sim.git", tag = "v0.5.0" }
esp32sim-s31 = { package = "esp32s31", git = "https://github.com/mikroverk/esp32sim.git", tag = "v0.5.0" }
esp-periph = { git = "https://github.com/mikroverk/esp32sim.git", tag = "v0.5.0" }
# The command line's crate, for its socket board (Chapter 24): a board in another process.
esp32sim = { git = "https://github.com/mikroverk/esp32sim.git", tag = "v0.5.0" }
```

The book's harness, `sim-harness`, wraps the crates for tests. Most of what a test
does has a flag it stands for:

| On the command line | In a test (`sim-harness`) | Chapter |
| --- | --- | --- |
| `--board NAME`, `--device SPEC` | `Sim::boot(&firmware, Board::Atech14)`, `Board::custom(["0:0x48:tmp102"])`; `Sim::builder(&firmware).board(..)` | 10 |
| a device the CLI fixes | `SimBuilder::i2c_device(bus, address, &shared)` with a `SharedDevice` the test holds; `Sim::connect_i2c`, `disconnect_i2c` | 10 |
| `--script F`, `--imu-motion N`, `--flash-mb N` | `SimBuilder::script`, `imu_motion`, `flash_mb`; `Sim::script`, `press`, `turn_knob`, `set_voltage` during a run | 10, 12, 13 |
| `--max-seconds`, `--exit-on` | `Sim::run_for(duration)`, `Sim::run_until_console(text, limit)` | 10 |
| `--tft-png`, `--wav`, the report | `Sim::frame()` (and `Frame::save_png`), `Sim::audio()`, `Sim::leds()`, `Sim::report()` | 11, 12, 13 |
| `--mic-wav` | `Sim::push_microphone(port, &frames)` | 13 |
| `--wifi`, `--wifi-nearby`, `--net` | `SimBuilder::air(Air::new().access_point(..).nearby(..).network(..).epoch(..))`; `Sim::clear_air`, `Sim::set_air` | 18 |
| `--net nat`, `--hostfwd` | `Network::Collector`, or `Network::Lan` with servers (`Lan::serve`) and clients that dial the firmware (`Lan::dial`) | 18, 19 |
| `--sd`, `--flash-file` | `SimBuilder::sd_card(&card)`; `SimBuilder::flash(image)` with the `FlashImage` of `Sim::power_off()` | 21 |
| `--board socket:PATH` | `SimBuilder::board_model(SocketBoard::connect(..))` | 24 |
| none: a board of your own | `SimBuilder::board_model(LabBoard::new(chip)?)`, with `with_extras` on the S3 (Chapter 25) | 24, 25 |
| `--bootloader`, `--ptable`, `--app` | `Firmware::esp32sim_demo(chip, name)`: the demo images esp32sim ships for its page, which have no ELF | 17 |

A `SharedDevice` is itself an `I2cDevice`, so a board of your own can put a model on
the bus that a test also holds (Chapter 24). A board that watches GPIO edges is called
at every tick of the chip's clock, so the host workspace builds it and `sim-harness`
optimized even in its dev profile (Chapter 25). Appendix B has the harness's calls in
a test's shape.

## How `tools/fw.py` drives it

`tools/fw.py s3|s31 run -p CRATE --bin BIN -- FLAGS` builds the program for the chip,
writes a merged flash image with espflash, and runs:

```text
esp32sim --chip s3|s31 --boot rom --rom .tools/roms/<chip's ROM> \
    --flash-image <image> --elf <program> --console usb --board none --flash-mb 4 FLAGS
```

- `--boot rom` boots the image as silicon does: mask ROM, espflash's bootloader, the
  partition table, then your app.
- `--flash-mb 4` matches the 4 MiB image that `espflash save-image --merge` writes.
  `fw.py` leaves it out when you give `--flash-mb` yourself or choose `--board mosaico`,
  which sets 16 MiB. When a crate's `partitions.csv` reaches past 4 MiB, `fw.py` passes
  espflash `--flash-size` with the next power of two (Chapter 25's table: 8 MiB), and
  the run needs a `--flash-mb` at least as large.
- `--elf` gives esp32sim the program's symbols for traces and backtraces.
- `--console usb` prints USB-Serial-JTAG, where esp-println's lines appear on both
  emulated chips, since esp32sim's port has a host polling it; the ROM and the
  bootloader print there and on UART0.
- `--board none` is left out when FLAGS has a `--board` of its own.
- With `--flash-file F` in FLAGS, the file wins over the image once it holds one, so
  `fw.py` adds `--flash-at` for the bootloader, the partition table and the
  application just built. The data partitions keep what the last run left, as
  `espflash flash` leaves them on a board (Chapter 21).

Everything after `--` goes to esp32sim unchanged, so a chapter's run is a `fw.py` line
plus the flags of this appendix:

```sh
tools/fw.py s3 run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
```

`fw.py` finds esp32sim, espflash and the ROMs in `.tools/` first, then through the
variables `ESP32SIM`, `ESPFLASH` and `ESP32SIM_ROM_DIR`, then on your `PATH`. Its
exit status is esp32sim's, so a run with `--exit-on` fails a script or a CI job when
the line never comes (Chapter 10). Its other actions do not run the emulator: `parts`
cuts the image for the browser page, and `flash` writes the program to a board with
espflash (Chapter 26).

`tools/run_examples.py` boots every program the same way, from the harness line on
one of its first lines (Chapter 10). It adds `--no-dump`, `--max-seconds` (10 unless
the line says otherwise) and the line's `exit-on`, `args` and `args-s3` or `args-s31`.
`sd-card` adds `--sd` with a blank card image, `flash-file` runs the program twice
on one new flash file, `peer=PACKAGE` starts that host program and adds `--board
socket:` with its socket, and `--screens` adds `--tft-png` for the line's `screen`.
`tools/board_run.py` boots every program the same way, writes the same image to a
board, and compares the two consoles (Appendix I).
