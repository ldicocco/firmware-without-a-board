# Firmware Without a Board

*Embedded Rust with Embassy on the ESP32-S3 and ESP32-S31*

by Luciano Di Cocco

A hands-on book on embedded Rust for programmers who know Rust and have blinked an LED
or two. It goes from a first `no_std` program to Embassy, drivers, displays with LVGL,
networking and robust firmware, and every program in it runs in
[esp32sim](https://github.com/mikroverk/esp32sim), an open-source emulator of the ESP32
family written in Rust. The image you run in the emulator is the image you would flash;
a board is optional.

All 26 chapters, the preface and the nine appendices are written. The programs run in
the emulator on the ESP32-S3 (the Bluetooth LE firmware, which esp32sim cannot run yet,
is built for a board and tested on the host) and, wherever esp-hal and esp32sim allow,
on the ESP32-S31. Every output in the book comes from a real run, and golden files check
the programs' output again whenever the code changes. Every S3 program that runs in the
emulator has also run on a real board, a Freenove ESP32-S3 camera board, and its
console has been compared with the emulator's (Appendix I): first with the book's
previous esp-hal release, then, all but the deep-sleep program, with the current stack.
An ESP32-S31 board is to follow. The trials that checked each chapter's ground are in
[`code/firmware/trials/`](code/firmware/trials/), and the conventions the book is
written with are in [`tools/AUTHORING.md`](tools/AUTHORING.md).

- **Read the whole book:** [`book/Firmware-Without-a-Board.pdf`](book/Firmware-Without-a-Board.pdf) (generated)
- **Read chapter by chapter:** every chapter as Markdown, code included, in [`book/chapters/`](book/chapters/) (generated)
- **Run the code:** the firmware workspace is [`code/firmware/`](code/firmware/), run through [`tools/fw.py`](tools/fw.py)

## Contents

<!-- toc:start -->
[Preface](book/chapters/00-preface.md)


**Part I — From Blinky to Embassy**

| | Chapter |
|---|---|
| 1 | [Firmware Without a Board](book/chapters/01-firmware-without-a-board.md) |
| 2 | [What `no_std` Really Means](book/chapters/02-what-no-std-means.md) |
| 3 | [Pins, Peripherals and Ownership](book/chapters/03-pins-peripherals-ownership.md) |
| 4 | [Interrupts and Shared State](book/chapters/04-interrupts-shared-state.md) |
| 5 | [Embassy: Async on a Microcontroller](book/chapters/05-embassy.md) |
| 6 | [Tasks That Talk](book/chapters/06-tasks-that-talk.md) |
| 7 | [Logging, Panics and Debugging in an Emulator](book/chapters/07-logging-debugging.md) |

**Part II — Memory, Buses and Devices**

| | Chapter |
|---|---|
| 8 | [Memory Without an Operating System](book/chapters/08-memory.md) |
| 9 | [I²C and Sensor Drivers](book/chapters/09-i2c-drivers.md) |
| 10 | [Testing Firmware on the Host and in the Emulator](book/chapters/10-testing.md) |
| 11 | [SPI, DMA and a First Display](book/chapters/11-spi-dma-display.md) |
| 12 | [LEDs, PWM, Encoders and Motors](book/chapters/12-leds-pwm-encoders.md) |
| 13 | [Analog and Sound: ADC and I²S](book/chapters/13-adc-i2s.md) |

**Part III — Displays and User Interfaces**

| | Chapter |
|---|---|
| 14 | [Framebuffers, PSRAM and Large Panels](book/chapters/14-framebuffers-large-panels.md) |
| 15 | [Touch Input](book/chapters/15-touch.md) |
| 16 | [LVGL from Rust](book/chapters/16-lvgl.md) |
| 17 | [A Touch Dashboard with LVGL](book/chapters/17-lvgl-dashboard.md) |

**Part IV — Connected and Robust Devices**

| | Chapter |
|---|---|
| 18 | [Wi-Fi and embassy-net](book/chapters/18-wifi-embassy-net.md) |
| 19 | [Application Protocols: HTTP, MQTT, WebSockets and TLS](book/chapters/19-protocols.md) |
| 20 | [Bluetooth LE](book/chapters/20-ble.md) |
| 21 | [Storage: Flash, Settings and SD Cards](book/chapters/21-storage.md) |
| 22 | [Two Cores and Priorities](book/chapters/22-two-cores-priorities.md) |
| 23 | [Power, Watchdogs and Updates](book/chapters/23-power-watchdogs-updates.md) |

**Part V — Putting It Together**

| | Chapter |
|---|---|
| 24 | [The Emulator as a Library: Boards of Your Own](book/chapters/24-board-models.md) |
| 25 | [Capstone: The Lab Monitor on Two Chips](book/chapters/25-capstone-lab-monitor.md) |
| 26 | [From Emulator to Silicon](book/chapters/26-emulator-to-silicon.md) |

**Appendices**

| | Chapter |
|---|---|
| A | [Setting Up Your Environment](book/chapters/A-setup.md) |
| B | [esp-hal and Embassy Cheat Sheet](book/chapters/B-cheat-sheet.md) |
| C | [Reading Older esp-rs Code](book/chapters/C-older-code.md) |
| D | [The ESP32-S3 and ESP32-S31 Side by Side](book/chapters/D-chips.md) |
| E | [esp32sim Reference](book/chapters/E-esp32sim.md) |
| F | [Other UI Stacks](book/chapters/F-ui-stacks.md) |
| G | [Glossary](book/chapters/G-glossary.md) |
| H | [Further Reading](book/chapters/H-further-reading.md) |
| I | [The Book on Real Boards](book/chapters/I-boards.md) |
<!-- toc:end -->

## Running the code

Appendix A ([`book/src/A-setup.md`](book/src/A-setup.md)) lists what to install: stable
Rust with the ESP32-S31's target, Espressif's toolchain `esp-1.100` for the ESP32-S3,
espflash 4.7.0 (4.5 or newer), esp32sim 0.5.0 (a prebuilt download for macOS and Linux),
and the mask ROMs. A board is optional. Then:

```sh
git clone https://github.com/ldicocco/firmware-without-a-board
cd firmware-without-a-board
. ~/export-esp-1.100.sh                   # the ESP32-S3's GCC on PATH (or ~/export-esp.sh)
tools/fw.py s3  run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
tools/fw.py s31 run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
tools/run_examples.py --tests             # every program on its chips, then the host tests (long)
```

`tools/fw.py s3 flash -p ch01-hello --bin ch01_hello` writes a program to a board
instead (Chapter 26), and `tools/board_run.py s3 --port PORT` runs every program on a
board and in the emulator and compares the two consoles (Appendix I).

## Rebuilding the book

The book is built from `book/src/` with [pandoc](https://pandoc.org) and
[Typst](https://typst.app), and Graphviz (`dot`) for the diagrams:

```sh
python3 tools/build_book.py check         # includes, anchors, images, headings
python3 tools/build_book.py all           # diagrams, book/chapters/, README contents, PDF
python3 tools/build_book.py pdf --only 05 # preview one chapter in book/.build/
```

## Feedback

Found a mistake, a command that does not work, or an output that differs from yours?
Please open an issue on
[GitHub](https://github.com/ldicocco/firmware-without-a-board/issues), with the chapter,
your operating system and the versions of the tools you used.

## License

The text, diagrams and screen captures are licensed under
[CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/)
([`LICENSE-CC-BY-NC-SA`](LICENSE-CC-BY-NC-SA)). The code is available under the MIT
license ([`LICENSE-MIT`](LICENSE-MIT)) or the Apache License, Version 2.0
([`LICENSE-APACHE`](LICENSE-APACHE)), at your option. The fonts in `book/fonts/` are
under the SIL Open Font License 1.1.
