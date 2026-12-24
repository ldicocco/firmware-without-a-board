# Appendix I · The Book on Real Boards

This book was written against esp32sim, with no board on the desk, and every chapter
says what its emulated runs check and what they cannot. Once the book was written, its
programs went to real boards. This appendix has two jobs. The first is to show you how
to run every program of the book on a board of your own, one at a time or all at once.
The second is to record which boards the book's programs have run on, how they were
run, and what each board showed. The chapters' **Run on a board:** notes, at the end of
their "On a board" sections, summarize the same results chapter by chapter and point
here for the details.

The record is meant to grow. The first board was an ESP32-S3; an ESP32-S31 board is
expected, and other boards will follow. Each one gets its own section below, and its
results join the first board's. Until an S31 board has run them, everything the book
says about the S31 comes from esp32sim alone.

## Running the programs on your board

Every program in the book runs on a board with one command. You need the setup of
Appendix A, which already includes espflash, the board and its USB cable, and whatever
the program's chapter connects to the chip.

### One program

`tools/fw.py` flashes a program the way it runs one in the emulator. Give it the chip,
the crate with `-p` and the program with `--bin`, and put espflash's own options after
`--`:

```sh
tools/fw.py s3 flash -p ch01-hello --bin ch01_hello
tools/fw.py s3 flash -p ch01-hello --bin ch01_hello -- --port /dev/cu.usbmodem101
tools/fw.py s31 flash -p ch01-hello --bin ch01_hello -- --port /dev/ttyACM0
```

It builds the program as `run` does, writes it with espflash's `flash` command, together
with the bootloader and the partition table the emulator booted, and opens espflash's
monitor. The monitor shows the console and names the functions in a backtrace. In the
monitor, Ctrl-R resets the board and Ctrl-C leaves. Chapter 26 explains each step, the
ports, and what to do when espflash cannot reach the board.

Each crate is a folder of `code/firmware/`, and each program a file in its `src/bin/`.
A `harness:` comment on one of the first lines of every program says how the book runs
it in esp32sim. The trials of the plan live in `code/firmware/trials/` and flash the
same way, for example `-p t1-embassy --bin t1_embassy`.

### What each program needs

Most programs need nothing but the board. The others need the parts their chapter
connects, on the pins it gives. The last column names what the book's emulated runs
used (an esp32sim board, in backquotes, or the ESP-Mosaico for the S31), and the
chapter's "On a board" section says what to connect on a real one. A program marked S3
or S31 is built for that chip only.

| Ch. | `-p` | `--bin` | What the board needs |
|---|---|---|---|
| 1 | `ch01-hello` | `ch01_hello` | nothing |
| 2 | `ch02-no-std` | `ch02_memory_map`, `ch02_panic` | nothing |
| 3 | `ch03-pins` | `ch03_blinky_button` | an LED and a button, as on `atech14` or the Mosaico |
| 4 | `ch04-interrupts` | `ch04_edge_counter` | a button between GPIO 7 and ground |
| 5 | `ch05-embassy` | `ch05_tasks` | the LED and button of Chapter 3 |
| 6 | `ch06-sensor-pipeline` | `ch06_sensor_pipeline`, `ch06_backpressure` | nothing |
| 6 | `ch06-sensor-pipeline` | `ch06_shared_bus` (S3) | a TMP102 and an AHT20 on GPIO 8 and 9 |
| 7 | `ch07-debugging` | `ch07_log`, `ch07_defmt`, `ch07_find_the_bug`, `ch07_bugs_fixed` | nothing |
| 8 | `ch08-memory` | `ch08_static_vs_heap`, `ch08_fragmentation` | nothing |
| 8 | `ch08-memory` | `ch08_psram` | a module with PSRAM |
| 9 | `ch09-i2c-drivers` | `ch09_tmp102` (S3), `ch09_env_sensors` (S3) | the TMP102, AHT20, BMP280 and INA226 breakouts |
| 9 | `ch09-i2c-drivers` | `ch09_mosaico_sensors` (S31) | the Mosaico |
| 10 | `ch10-testing` | `ch10_alarm` (S3) | a TMP102 |
| 11 | `ch11-spi-dma-display` | `ch11_first_screen`, `ch11_draw_cost` (S3) | an ILI9341 panel (the Mosaico's panel on the S31) |
| 12 | `ch12-leds-pwm-encoders` | `ch12_status_ring` (S3) | `atech14`'s ring, knob and buttons |
| 12 | `ch12-leds-pwm-encoders` | `ch12_haptics` (S31) | the Mosaico's motor |
| 13 | `ch13-adc-i2s` | `ch13_adc_logger` (S3), `ch13_alarm_tone` (S3), `ch13_sound_level` (S3) | `atech14`'s divider, amplifier and microphone |
| 14 | `ch14-large-panels` | `ch14_rgb_direct` (S3), `ch14_rgb_panel` (S3) | `waveshare-lcd4b` |
| 14 | `ch14-large-panels` | `ch14_amoled` | `waveshare-amoled18-v2`, or the Mosaico |
| 15 | `ch15-touch` | `ch15_touch_trace`, `ch15_gestures` | Chapter 14's panels, or the Mosaico |
| 15 | `ch15-touch` | `ch15_two_fingers` (S3), `ch15_multitouch` (S3) | `waveshare-amoled175`; an FT5x06 touch panel |
| 16 | `ch16-lvgl` | `ch16_lvgl_hello`, `ch16_widgets` | `waveshare-lcd4b`, or the Mosaico |
| 17 | `ch17-lvgl` | `ch17_dashboard` (S3), `ch17_round_instrument` | `waveshare-lcd4b`; `waveshare-amoled18-v2` or the Mosaico |
| 18 | `ch18-wifi` | `ch18_scan_join`, `ch18_tcp_telemetry`, `ch18_setup_ap` | a WPA2 network, a collector on your computer, a phone |
| 19 | `ch19-protocols` | `ch19_serialize` | nothing |
| 19 | `ch19-protocols` | `ch19_fetch`, `ch19_mqtt_telemetry`, `ch19_config_page` | the network, the lab's server, a broker, a browser |
| 20 | `ch20-ble` | `ch20_ess_peripheral` (S3) | a phone with a BLE scanner |
| 21 | `ch21-storage` | `ch21_flash`, `ch21_settings`, `ch21_event_log` | nothing |
| 21 | `ch21-storage` | `ch21_sd_log` (S3) | an SD card on the chapter's pins |
| 22 | `ch22-cores` | `ch22_late_frames`, `ch22_split_cores`, `ch22_shared` | nothing |
| 23 | `ch23-robust` | `ch23_watchdog_recovery` | nothing |
| 23 | `ch23-robust` | `ch23_deep_sleep` (S3) | nothing; a UART port to watch it |
| 23 | `ch23-robust` | `ch23_ota` | the network and an update server with `ch23_ota_v2` or `ch23_ota_broken` |
| 24 | `ch24-board-models` | `ch24_lab_sensors`, `ch24_thermocouple`, `ch24_heater` (S3) | the sensor board, a MAX31855, the heater rig |
| 25 | `lab-monitor` | `lab_monitor`, `lab_monitor_faults` (S3) | `waveshare-lcd4b` or the Mosaico, the sensors, the network |
| 25 | `lab-monitor` | `lab_monitor_ble` (S3) | the same, and a phone; add `--features ble` |
| 26 | `ch26-silicon` | `ch26_version` | nothing |

`ch23_ota_v2`, `ch23_ota_broken`, `lab_monitor_v2` and `lab_monitor_broken` are not
flashed: they are the images an update server offers to `ch23_ota` and `lab_monitor`
(Chapters 23 and 25). Build their images with `tools/fw.py s3 image` and serve them.

### Programs that need more than one command

A few programs need a setting, a second boot or another port:

- **The network's settings.** The programs of Chapters 18, 19, 23 and 25 read the
  network and the servers when they are built, from the environment: `LAB_SSID`,
  `LAB_PASSPHRASE`, `LAB_COLLECTOR` and `LAB_TIME_SERVER` (Chapter 18); `LAB_SERVER`,
  `LAB_BROKER` and `LAB_DEVICE` (Chapter 19); `LAB_UPDATE_SERVER` (Chapters 23 and 25).
  Without them, the programs use the book's defaults, which only esp32sim's network
  knows. Set them in the shell that runs fw.py:

  ```sh
  LAB_SSID=my-network LAB_PASSPHRASE=... LAB_COLLECTOR=192.168.1.20:7878 \
      tools/fw.py s3 flash -p ch18-wifi --bin ch18_tcp_telemetry
  ```

  The passphrase is then inside the image and the build folder
  (`code/firmware/target/`): do not share either, and expect the next emulated run of
  the same program to rebuild it with the defaults.
- **A blank flash.** espflash's `flash` writes the bootloader, the table and the
  program, and leaves the data partitions as they were. So a board keeps what an
  earlier program stored, where every emulated run starts from blank flash. Erase the
  board first (`espflash erase-flash`), or erase the partitions on the way
  (`-- --erase-parts settings,log`, Chapter 26), or write the emulator's whole image,
  blank partitions included:

  ```sh
  tools/fw.py s3 image -p ch21-storage --bin ch21_settings
  espflash write-bin --monitor 0x0 code/firmware/target/esp-1.100/images/ch21_settings-s3.bin
  ```

- **A second boot.** `ch21_settings` shows what survives a reset: it restarts itself
  once, and the emulator then boots it again on the same flash file (Chapter 21), three
  boots in all. On a board, press its RESET button, or Ctrl-R in the monitor, after the
  second boot's last line.
- **defmt.** `ch07_defmt` prints defmt frames, not text. espflash's monitor decodes
  them with the ELF's table; if it shows raw bytes, add `-- --log-format defmt`.
- **Deep sleep.** `ch23_deep_sleep` turns the chip's USB port off while it sleeps, so
  its console disappears from the computer with it. Watch it on UART0 instead,
  through the board's second USB connector if it has a UART bridge, or a USB-to-UART
  adapter on the UART0 pins, at 115,200 baud. When you want the board back, flash it by
  hand in download mode (Chapter 26).
- **The Bluetooth LE build.** `lab_monitor_ble` needs the `ble` feature, which fw.py
  passes beside the chip's: `tools/fw.py s3 flash -p lab-monitor --bin lab_monitor_ble
  --features ble`.

### Every program at once

`tools/board_run.py` does for a board what `tools/run_examples.py` does for the
emulator. For every program the harness emulates on the chip, it builds the program,
boots it in esp32sim with the program's own harness arguments, writes the same merged
flash image to the board, and reads the board's console until the program's `exit-on`
text or a time limit. It then compares the two consoles:

```sh
$ tools/board_run.py s3 --port /dev/cu.usbmodem101
$ tools/board_run.py s3 --port PORT --only ch21 ch24
$ LAB_SSID=... LAB_PASSPHRASE=... tools/board_run.py s3 --port PORT --only ch18 ch19
```

Four choices make the two runs comparable:

- **The same image, written whole.** espflash writes the image esp32sim boots from
  offset 0 (`espflash write-bin`), not just the program, so every run starts from the
  flash esp32sim starts from, with blank data partitions. A program never sees what the
  previous one stored in flash; RTC memory is another matter ("Working with the
  board").
- **The program's own lines.** As for the golden files, the comparison leaves out the
  mask ROM's, the bootloader's and espflash's lines. The tool sorts each program into
  three kinds: identical consoles, the same lines with other numbers in them, and
  different lines.
- **The second boot of `flash-file` programs.** The tool resets the chip itself, by
  raising RTS on the open USB port with DTR low, and reads the boot from its first
  line.
- **The network's settings for the board only.** The tool builds the board's copies of
  the networked programs with the `LAB_*` settings in its environment, in a folder of
  their own (`code/firmware/target/board-esp-1.100/`), and the emulated copies with the
  book's defaults.

Its files go to `code/firmware/target/board-runs/<chip>/`, outside git: for each
program the emulated console, the board's raw console and its program lines, and a
`summary.md` with one row per program. A networked program's console names the
networks it heard, so read those files before you share them. The `--port` is the
chip's own USB-Serial-JTAG port, which flashed every image of the runs below; on the
S31, the same command takes `s31`.

## The boards

Each board that has run the book's programs has a section here: what it is, what was
connected to it, and how it was used. When another board runs them, its section joins
these, in the same shape, and its results join the tables further on.

### Freenove ESP32-S3 camera board (December 2026)

The first board was Freenove's ESP32-S3 camera board, sold as the "Freenove ESP32
ESP32-S3 camera board kit (8 MB flash)":

- **The module:** an ESP32-S3-WROOM-1 with 8 MB of flash and 8 MB of PSRAM. espflash
  reports the chip as revision v0.2 with a 40 MHz crystal, the same revision esp32sim
  emulates. espflash's feature list does not mention the PSRAM; `ch08_psram` finds all
  8 MiB of it.
- **Two USB-C connectors.** One goes to the chip's own USB-Serial-JTAG port, which
  flashed every program and carried every console. The other goes to a WCH USB-to-UART
  bridge on UART0, whose DTR and RTS lines also drive the chip's reset and GPIO 0, as
  on Espressif's DevKitC boards.
- **A camera connector and a microSD slot.** The camera fitted to the board was not
  used. The slot is wired to Freenove's own pins, not to the SD pins of the book's
  `atech14` wiring (Chapter 21).
- **A breakout board.** The module sat on Freenove's breakout board for its ESP32 and
  ESP32-S3 boards, which brings every GPIO to a terminal block and puts a status LED on
  each one. A pin with nothing wired to it is therefore not floating: its LED loads it.
  Keep that in mind for every reading of an unwired pin below.

Nothing else was connected, in either run below: no sensor, display, touch panel,
button, LED ring, speaker, microphone or SD card wiring of the boards the chapters use.
The programs that use the network joined a home router's WPA2 network. No collector,
broker or update server was running on it.

The book's programs ran on the board twice, with `tools/board_run.py` as above and
espflash 4.7.0. The first runs, on 15 and 16 December 2026, used what the book pinned
then: esp-hal 1.2.3, the `esp-1.98` toolchain and esp32sim at `09d66784`, with fw.py's
`flash` for the toolchain cases at the end. The second, on 24 December 2026, used the
book's current stack: esp-hal 1.3.0, esp-rtos 0.5.0, esp-radio 1.0.0-rc.0, the
`esp-1.100` toolchain and esp32sim 0.5.0, the release the book pins (Appendix A). The
tables below show the second run, except where they say otherwise; the toolchain
table keeps the first runs' cases as they were measured.

### An ESP32-S31 board (to come)

No S31 board has run the book's programs yet. When one does, its section goes here,
the S31 programs' results join the tables, and the chapters' S31 notes will say what it
showed.

### Before the book: an earlier S3 project

A few notes in the chapters come from hardware older than this book: the author's
earlier project on a 5-inch ESP32-S3 board with an RGB panel and a GT911 touch
controller behind a CH422G expander. It ran its own firmware, not the book's programs,
so it has no row in the tables below, and each note says where it comes from: atomic
operations on PSRAM addresses that did not work (Chapter 14), the GT911's address
chosen at reset and the touch controller polled from the task that owns the bus
(Chapter 15), and `println!` stalling the panel with no monitor attached (Chapter 16).

## What the boards showed

### On the Freenove ESP32-S3 board

The table lists every S3 program the harness emulates, by chapter, from the run of 24
December 2026, each beside esp32sim 0.5.0's run of the same image. "Same" means the
same lines in the same order; where only numbers differ, the table gives the board's
figure first and esp32sim's after "for". `ch23_deep_sleep`, which the second run left
out, keeps its row from the first runs.

| Ch. | Program | On the Freenove board |
|---|---|---|
| 1 | `ch01_hello` | identical |
| 2 | `ch02_memory_map`, `ch02_panic` | identical, every address and the backtrace included |
| 3 | `ch03_blinky_button` | the indicator blinks on time; waits for presses no button gives |
| 4 | `ch04_edge_counter` | six reports, 0 edges, one wake-up per report |
| 5 | `ch05_tasks` | the clock reads 125 ms at the first line (esp32sim: 6 ms); 0 presses |
| 6 | `ch06_sensor_pipeline` | identical |
| 6 | `ch06_backpressure` | same lines, two of them 1 ms later |
| 6 | `ch06_shared_bus` | no sensors: acknowledge errors |
| 7 | `ch07_log`, `ch07_bugs_fixed` | same lines, about 125 ms later |
| 7 | `ch07_find_the_bug` | the same backtrace; heartbeats 25, 75 and 25 ms late, for 25, 0 and 25 |
| 7 | `ch07_defmt` | decoded by espflash, with file and line |
| 8 | `ch08_static_vs_heap`, `ch08_fragmentation` | identical |
| 8 | `ch08_psram` | same lines; 695 and 684 µs for 512 and 512 |
| 9 | `ch09_tmp102`, `ch09_env_sensors` | no sensors: a panic, and acknowledge errors |
| 10 | `ch10_alarm` | no sensor: "sensor lost at 750 ms" |
| 11 | `ch11_first_screen`, `ch11_draw_cost` | identical, with no panel connected |
| 12 | `ch12_status_ring` | the status changes; no knob or button events |
| 13 | `ch13_alarm_tone` | same lines; 122,250 frames queued for 122,000 |
| 13 | `ch13_adc_logger` | an unwired pin: 1.0 to 1.3 V, "supply low" |
| 13 | `ch13_sound_level` | no microphone: silence |
| 14–17 | panels, touch and LVGL | no panel or touch controller: each stops at its bring-up with a panic naming the device; `ch14_amoled` prints its first line and waits |
| 18 | `ch18_scan_join` | joined the router after 1,662 ms for 1,635; ten networks heard |
| 18 | `ch18_tcp_telemetry` | 127.0.0.1 is the board itself: unreachable, leaves and rejoins |
| 18 | `ch18_setup_ap` | its access point on the air after 850 ms for 498; no phone joined |
| 19 | `ch19_serialize` | same lines; about 1.4 times esp32sim's times |
| 19 | `ch19_fetch`, `ch23_ota` | `localhost` has no address on the router's DNS |
| 19 | `ch19_mqtt_telemetry` | "localhost has no address", the first runs' fix (below) |
| 19 | `ch19_config_page` | serving at the board's address (no browser opened it) |
| 21 | `ch21_flash` | 8,192 KiB; an erase takes 15,351 µs for 26 |
| 21 | `ch21_settings` | the same three boots, the first and third after an `Other` reset; a save takes 815 µs for 92 |
| 21 | `ch21_event_log` | 47.3 s for 8.8; keeps 3,039 events for 3,926 |
| 21 | `ch21_sd_log` | no card on the book's SD pins |
| 22 | `ch22_late_frames`, `ch22_split_cores` | a handshake takes 1,206 ms for 313; 36 frames late for 19 |
| 22 | `ch22_shared` | the race loses 100,000 additions for 31,230, in each of three runs |
| 23 | `ch23_watchdog_recovery` | the same three crashes, backtrace and safe mode |
| 23 | `ch23_deep_sleep` | first runs: wakes on its timer, awake some 160 ms each time; its budget reads 256 to 284 µA for 18 |
| 24 | `ch24_thermocouple` | identical: the first runs' fix holds (below) |
| 24 | `ch24_lab_sensors`, `ch24_heater` | no sensor board or heater rig; the heater stays off |
| 25 | `lab_monitor` | safe mode, from `ch23_watchdog_recovery`'s crash record (below); after a power-on, no panel, online, clock set |
| 26 | `ch26_version` | identical |

Chapter 20's BLE peripheral is only built, in esp32sim as on the board, and was not
run: it needs a phone or another central (Chapter 20's "On a board").

### The newer toolchains on the Freenove board

Chapter 26's open case went to the same board on 16 December 2026: `ch01_hello` built
with the toolchains that fault at start-up in esp32sim. fw.py's `flash` wrote each
image, and UART0 was watched through the bridge at the same time:

| Build | In esp32sim | On the Freenove board |
|---|---|---|
| `esp-1.98`, esp-hal 1.2.3 (the book's at the time) | starts | starts |
| `esp-1.99`, esp-hal 1.2.3 | a fault in start-up, after 83 exceptions | prints nothing; the RTC watchdog resets the chip every 9 s |
| `esp-1.100`, esp-hal 1.2.3 | a fault in start-up | prints nothing; resets every 9 s |
| `esp-1.100`, esp-hal 1.3.0 (the book's since) | starts | starts, and prints its three steps |

So the board agrees with esp32sim in all four cases, and Chapter 26 settles the case
there: the fault lies in esp-hal 1.2.3's start-up code built by the newer compilers,
not in the emulator. It is a known bug, already fixed: rustc 1.99 no longer keeps
xtensa-lx-rt 0.23.0's reset code in one piece, and esp-hal's pull request
[#6497](https://github.com/esp-rs/esp-hal/pull/6497) fixed it in xtensa-lx-rt 0.24.0
and esp-hal 1.3.0.

## What the board taught about esp32sim

Where a program's logic decides the output, the board printed what esp32sim prints.
The differences come from five places, each one a limit the chapters name:

- **Boot time.** On the board, a program's first line comes some 125 ms after reset;
  in esp32sim, after about 6 ms. The mask ROM and the second-stage bootloader read the
  image over a 40 MHz DIO flash bus, and esp32sim runs them at a fixed instruction rate
  (Chapter 5). Every log timestamp of a board run is later by that much.
- **Speed.** esp32sim counts instructions, not the cycles caches and flash waits cost.
  Straight loops ran about 1.4 times slower on the board (`ch08_psram`, 695 and 684 µs
  for 512; `ch19_serialize`), the handshake of Chapter 22 about four times slower
  (1,206 ms for 313), and `ch22_shared`'s three ways of counting five to seven times.
  Chapter 22's thread-mode executor then missed 36 frames for 19, and its worst
  lateness was 1.18 s for 0.31 s.
- **Parallel cores.** esp32sim runs the two cores in turn, 64 instructions each
  (Chapter 22), which made `ch22_shared`'s unsynchronized counter lose 31,230 of
  200,000 additions. The board's cores lost 4 with the first runs' build, and exactly
  100,000 with the second's, in each of three runs: the two cores ran the loop in step,
  and each store overwrote the other's. The same racy source lost almost nothing with
  one build and half of everything with another. A race that costs little on silicon
  in one run is still a race.
- **Flash.** esp32sim erases a sector at once, and `ch21_flash` timed the erase at
  26 µs, the driver's own work; the board's flash took 15.4 ms. A log that erases
  sectors as it fills (`ch21_event_log`) took more than five times as long for its
  8,000 events, 47.3 s for 8.8, and kept 3,039 of them where esp32sim kept 3,926.
- **Undriven pins.** esp32sim's SPI reads all ones from a MISO line that nothing
  drives. On the board, on its breakout, the same line read low, and in the first runs
  Chapter 24's driver read 0.00 °C frames where it should have reported no converter.
  The fix, the pin's pull-up, is in Chapter 24.

The second run added a difference in how a run starts. esp32sim starts every run with
a power-on, and its programs say so. espflash resets the S3 through its USB port, which
the ROM reports as `rst:0x15 (USB_UART_CHIP_RESET)` and the book's programs as an
`Other` reset (`ch21_settings`: "boot 1, after Other"). Neither that reset nor writing
the flash powers the chip down, so RTC memory keeps what the last program left there,
where esp32sim starts each run with it blank. "Working with the board" tells what that
did to the Lab Monitor.

The board also confirmed what esp32sim models exactly: the boot sequence, the memory
map and every address `ch02_memory_map` prints, the panic and its backtrace (address
for address in both runs, though the addresses moved between the two builds), the
executor's order of tasks, the persistence of settings and of RTC memory across
resets, the watchdog and the panic recovery of Chapter 23, the version descriptor of
Chapter 26, and, in the first runs, the timer wake from deep sleep and the start-up
faults of the newer toolchains.

### Two fixes

The first runs found two problems in the book's own code, both fixed since:

- **`ch24_thermocouple`** turned on GPIO 13's pull-up, so that a missing converter
  reads as all ones on a board as in esp32sim (Chapter 24).
- **`ch19_mqtt_telemetry`** and the Lab Monitor now say when the broker's name has no
  address, once, instead of retrying in silence (Chapters 19 and 25).

The second run confirmed both: `ch24_thermocouple` printed exactly what esp32sim
prints, and `ch19_mqtt_telemetry` said "localhost has no address". It found no other
fault in the programs' logic; its one surprise, the Lab Monitor starting in safe mode,
came from the memory a reset keeps (below).

## Working with the board

A few things went wrong on the way, and each has a lesson for your own board:

- **Deep sleep takes the console away.** The S3's USB-Serial-JTAG port is part of the
  chip, and deep sleep turns it off. In the first runs, `ch23_deep_sleep` woke for
  about 160 ms a minute, too short for the computer to see the port again. The UART
  bridge still showed every wake (`rst:0x5 (DSLEEP)`, then the program's lines), and
  resetting through it ended the cycle. The second run left the program out for that
  reason.
- **A bridge's lines can hold GPIO 0.** After espflash had used the UART bridge, its
  DTR line stayed asserted, which held GPIO 0 low: every reset then stopped in the
  ROM's download mode, "waiting for download". Clearing DTR and RTS on the bridge's port
  (or unplugging it) brings back the normal boot.
- **Flash through the chip's own port.** Writing flash over the bridge failed with
  "invalid CRC"; the USB-Serial-JTAG port wrote every image.
- **espflash's monitor and a running S3.** `espflash flash --monitor` and `write-bin
  --monitor` worked every time. `espflash monitor` alone stopped at "Connecting..."
  while the chip ran a program, so the tool resets the chip itself for a second boot.
- **Lines after a watchdog reset.** In both runs, the first lines a program printed
  right after a watchdog reset did not reach the computer: the reset restarts the USB
  port with the chip. The crash record in RTC memory survived them: the fourth boot
  counted three crashes in a row and named the last, as in esp32sim.
- **A reset keeps RTC memory, and so does flashing.** In the second run, `lab_monitor`
  started as "start: 5 after a Other reset" and went straight to safe mode: "3 crashes
  in a row: safe mode, sensors off, waiting for an update". Writing the flash does not
  power the chip down, and espflash's reset through the USB port is not a power-on, so
  RTC fast memory still held what `ch23_watchdog_recovery`, run before it, had left
  there. The Lab Monitor keeps its boot history and crash record in the same block, with
  the same magic number and CRC (Chapter 23's `kept` module), and trusts the block after
  every reset but a power-on, so it read that program's four boots and three crashes as
  its own. In the first runs, `ch23_deep_sleep`, run in between, had overwritten the
  block. A program that shares a block's layout with the one before it reads its
  history; a power cycle clears it.
- **How to get a power-on reset.** Unplug the board and plug it in again, or reset it by
  its EN line through the UART bridge: an RTS pulse with DTR low, so that GPIO 0 stays
  high. The ROM then reports `rst:0x1 (POWERON)`, and the programs a power-on. After
  such a reset the Lab Monitor started normally (Chapter 25's "Run on a board" note).

## What is still open

The first board answers many of the chapters' questions and leaves these:

- **Parts and boards.** Sensors, displays, touch, sound, the WS2812 ring, the SD card,
  the heater rig and the capstone's carriers: their chapters' notes say what to check
  with the hardware attached.
- **Measurements.** Current in sleep and awake (Chapters 5 and 23), the watchdog's
  stage timing (Chapter 23), PSRAM with scattered access (Chapter 8), a TLS handshake
  against a real server (Chapter 19), and the stack guard (Chapters 2 and 8).
- **BLE.** Chapter 20's peripheral with a phone.
- **The S31.** Every S31 program, on the board to come.
