# The Emulator as a Library: Boards of Your Own

For twenty-three chapters the emulator has been a tool: a program you run with flags, on
boards that someone else wrote. Since Chapter 10 the book's tests have used it as a
library too, through the harness, but on those same boards, with at most a part or two
added to a bus. This chapter opens the emulator up. esp32sim is a Rust workspace, and a
board in it is not a configuration file but a trait. The chip produces events (a pin
changed, a byte went out on SPI, a frame is ready for the panel), and the board decides
what they mean: a lit LED, a picture, a temperature to answer with. Anything that
implements the trait can sit around the chip, including a board you write yourself.

The Lab Monitor needs one. Its sensors sit on a small board of their own that plugs
into one of two carriers: Waveshare's ESP32-S3-Touch-LCD-4B, or Espressif's
ESP-Mosaico with an ESP32-S31. esp32sim models both carriers, with their panels, touch
controllers and codecs, but neither has an AHT20, a BMP280, an INA226, a TCS34725 or an
AMG8833 on its bus. The `custom` board of Chapter 9 can carry parts like these through
`--device`, but it has none of the carriers' panels, touch controllers and codecs. So
the book builds the board the product will have: `lab-board`, a host crate that wraps
esp32sim's model of each carrier, keeps everything on it, and adds the sensor board's
five parts at the addresses the hardware gives them. The same crate scripts what the
sensors measure, in emulated time, so a test can warm the lab up over an afternoon and
check that the alarms follow.

The chapter ends with a board that lives in another process. esp32sim's `--board
socket:` hands the chip's pins to a program at the other end of a socket, and that
program keeps emulated time with the chip. The book's example is a small heater block
with a temperature probe and a thermal cutout, simulated in Rust, which the firmware
holds at 45 °C while a bench computer asks it, over a serial line, how it is doing.
And because a board that helps you will help the next person, the last section is
about giving a model back to esp32sim.

**In this chapter you will learn:**

- how esp32sim is organized, where a board fits between the chip and the outside
  world, and what the `BoardModel` trait asks of it on each chip
- how to compose a board from an existing board and esp32sim's device models, on both
  chips
- how to keep pins and addresses in one place that the firmware and its board model
  both read
- how to script a board's inputs in emulated time and test firmware against it with
  golden files
- how a board answers the chip on SPI, and how the bytes reach memory by DMA
- how a board in another process keeps emulated time, and what it can and cannot carry
- how to contribute a model to esp32sim

## What runs where

Every run in this chapter is emulated, in esp32sim 0.5.0.

| Program | ESP32-S3 | ESP32-S31 | Board |
| --- | --- | --- | --- |
| `ch24_lab_sensors` | yes | yes | the carrier alone (command line), or `lab-board` (tests) |
| `ch15_gestures` (Chapter 15) | yes | yes | `lab-board`, to check that the carrier still works |
| `ch24_thermocouple` | yes | yes | `none` (command line), or `lab-board`'s `ThermocoupleBoard` (tests) |
| `ch24_heater` | yes | no | `--board socket:` with `lab-heater` as the peer |

The code is in four crates. `ch24-board-models-logic` has no chip in it: the wiring of
the sensor board on each carrier, drivers for the TCS34725, the AMG8833 and the
MAX31855, and the heater rig's probe and thermostat; the firmware and the host crates
both depend on it. `ch24-board-models` holds the three programs. On the host,
`lab-board` holds the board models, the Lab Monitor's and the thermocouple's, and
`lab-heater` the heater rig. The harness gained one method for this
chapter, `SimBuilder::board_model`, and `SharedDevice` became an I²C device itself;
both come up below.

Trial T14 (the plan's Appendix B) checked the approach on both chips before the
chapter was written. It found the library route open on both, and two limits that
shaped the socket board's example; esp32sim has since lifted one of them on the S3.
Its numbers are quoted where they matter.

## How esp32sim is built

esp32sim's `docs/architecture.md` lists the crates. The ones a board touches are few:

- **`emu-core`**: what every CPU shares. The `Bus` contract between a core and the
  memory map, the `Core` trait the machine drives, traps and clock trees.
- **`xtensa-lx7`** and **`riscv-rv32`**: the cores. The S3 runs two LX7s, the S31 two
  RISC-V harts.
- **`esp-periph`**: the peripheral IP that Espressif's chips share, one file each:
  UART, GPIO, I²C, SPI, the timers, I²S, RMT and the rest, behind a `Device` trait
  with register reads and writes. The `I2cDevice` trait, which every part on an I²C bus
  implements, lives here too.
- **`esp-soc`**: `Machine<S: Soc>`, written once for every chip. It owns the cores
  and the scheduler (cores run in quanta of 64 instructions natively), device time,
  the console, action scripts, reboots, and the `BoardModel` trait. Its `devices/`
  folder holds the chip-neutral parts boards are built from: panels, touch
  controllers, and the sensor models the `custom` board uses.
- **one crate per chip**: `esp32s3`, `esp32s31` and the others. Each has its memory
  map and peripheral table (its `SocBus`), its boards, and a `make_board(name)` that
  turns `--board waveshare-lcd4b` into a boxed `BoardModel`.

The command line and the browser page are front ends over the same `Machine`. So is
the book's harness. When Chapter 15's tests booted a program on
`Board::WaveshareLcd4b`, the harness built an S3 machine, called the S3 crate's
`make_board("waveshare-lcd4b")`, and stored the result in the bus's `board` field.
The chip never knows what board it is on. It reports what happens at its pins, and it
asks the board for what hangs off them.

![The pieces of Chapter 24. esp32sim's Machine, from esp-soc, runs the cores, which run the firmware in quanta, against a chip crate's SocBus: the peripherals from esp-periph, I2C0 with its devices, GPIO, LCD_CAM and SPI. The bus makes its board calls (advance_to, GPIO, lcd_frame, touch and others) to lab-board's LabBoard, one BoardModel, which forwards every call to the carrier's own model (waveshare-lcd4b on the S3, mosaico on the S31, with its panel, touch, codecs and IMU) and adds the sensors, a clock and a report. Its i2c_devices hands the bus clones of the Sensors handles, SharedDevices around esp-soc's AHT20, BMP280, INA226, TCS34725 and AMG8833 models, which then receive the I2C bytes. An Environment, conditions over emulated time, updates the sensors every 10 ms of emulated time. The wiring, in ch24-board-models-logic, gives LabBoard its addresses and the firmware its pins and addresses; the firmware checks its pins against it. A test in sim-harness holds another Sensors clone.](../images/ch24-boards.svg)

## The `BoardModel` trait

`BoardModel` is in `esp-soc/src/board.rs`. In 0.5.0 it has 60 methods,
and every one but `name` has a default, so a board writes only what it uses. They fall
into a few groups:

- **What the chip drives**: `gpio_changes` and `gpio_output_at` (output levels, with
  the cycle on chips that give one), `spi_transfer` and `spi_transfer_pins`,
  `rmt_frame`, `lcd_frame` (a finished frame from the S3's LCD_CAM), `uart_tx`.
- **What the board drives**: `i2c_devices` (the parts on each I²C bus), `uart_rx`,
  `take_edges` (input edges with their cycle), `input_levels`, `released_inputs`,
  `pull_downs`, and `touch_at` and `touch_contact` for a touch panel's fingers.
- **Time**: `advance_to(cycle)`, which tells the board how far the chip has got, and
  `next_deadline`, the next moment the board wants to be asked.
- **What the page, the PNG and scripts use**: `display` (and, for a CO5300 panel,
  `display_state`: on, asleep, brightness), `leds`, `led_grids`, `encoder`, and
  `named_pin` for scripts' `press btn1`.
- **Life**: `guest_reset`, which tells the board that the chip reset and why (the
  board itself lives on, as a real board does), and `report`, a few lines for the end
  of the run.

Two details decide how a board must be written. First, the unit of time. The trait
calls it `VirtualCycle`, a `u64`, and leaves the rate to the chip. The S3's bus counts
CPU cycles at 240 MHz; the S31's gives its board nanoseconds. The harness now says so
in one place:

```rust
{{#include ../../code/host/sim-harness/src/chip.rs:board_clock}}
```

Second, not every chip calls every hook. Trial T14 read both chip crates' buses for
the calls they make; in 0.5.0 they are:

| Hook | S3 | S31 |
| --- | --- | --- |
| `advance_to`, `take_edges` | only if `uses_gpio_edges()` | always (`advance_to` in nanoseconds) |
| `i2c_devices`, `input_levels` | at boot and after every reset | at boot and after every reset |
| `gpio_output_at` | yes | no |
| `uart_tx`, `uart_rx` | only if `uses_uart_pins()` | no |
| `gpio_changes` | through `gpio_output_at`'s default | yes |
| `spi_transfer` | yes; `spi_transfer_pins` instead if `uses_spi_pins()` | yes |
| `released_inputs`, `touch_at`, `lcd_frame` | yes | no |

> [!NOTE]
> **Emulator:** in 0.5.0 the S31's bus calls a board for time, I²C devices, SPI,
> GPIO output levels (`gpio_changes`) and GPIO inputs, but not for UARTs or for
> `gpio_output_at`. A board that needs those on the S31 waits for esp32sim to add
> them; the socket board below is one.

The last thing to know is how a board gets onto the bus. The chip crate's
`make_board` returns a `Box<dyn BoardModel>` (`esp_soc::Board`), the caller stores it
in `bus.board` and calls `bus.attach_board_devices()`, which asks it for its I²C
devices and its capabilities. The harness's builder now does that with a model you
give it:

```rust
{{#include ../../code/host/sim-harness/src/sim.rs:builder_model}}
```

`board` still names the carrier, because the carrier decides the module: the S3
board's 16 MiB of flash and 8 MiB of PSRAM, the S31 flash part that the Mosaico
carries. The model decides everything wired to the pins.

## One source of truth for pins and addresses

A board model is a claim about hardware. It says that the AHT20 answers at 0x38 on
I2C0, that I2C0's SDA is GPIO 47, that the INA226's shunt is 0.1 Ω. The firmware makes
the same claims from the other side. If they are written down twice, they will drift
apart, and a test will pass against a board that does not exist. So the Lab Monitor's
wiring is written once, in the logic crate, as plain data that builds for both chips
and for the host:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/wiring.rs:device}}
```

Each carrier is the same kind of data: the bus the connector brings out, its pins, and
the parts the carrier already has on that bus.

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/wiring.rs:carrier}}
```

Writing the carriers' own parts down is what turns the sensor board's addresses from a
detail into a design decision. Two of the sensors' default addresses are taken:

| Address | `waveshare-lcd4b` (S3) | `mosaico` (S31) | Sensor board |
| --- | --- | --- | --- |
| 0x40 | ES7210 (microphone codec) | free | INA226's default, moved to 0x41 (A0 to the supply) |
| 0x69 | free | BMI270 (IMU) | AMG8833's default, moved to 0x68 (AD_SELECT to ground) |
| 0x29, 0x38, 0x76 | free | free | TCS34725, AHT20, BMP280 |

One sensor board serves both carriers, so its addresses must be free on both. With the
data in one place, the check is a few lines, and a host test runs it:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/wiring.rs:no_conflicts}}
```

The pins need one more step. esp-hal hands out pins as types (`GPIO47`), and a
constant in a shared crate cannot name a type that exists only for one chip. So each
chip's choice stays in the firmware crate, as a small module selected by its feature,
and the firmware checks the numbers of the pins it took against the wiring when it
starts the bus:

```rust
{{#include ../../code/firmware/ch24-board-models/src/lib.rs:carrier}}
```

```rust
{{#include ../../code/firmware/ch24-board-models/src/lib.rs:start}}
```

`check_pins` returns a `PinMismatch` that names the board, the signal and both
numbers. A program that takes the wrong pin stops as soon as it starts the bus, with
the panic "sensor bus: mosaico: SCL is wired to GPIO 3, the program took GPIO 9",
instead of scanning an empty bus.

## The Lab Monitor's board

`lab-board` is a library crate in `code/host/`. Its main type, `LabBoard`, is a
`BoardModel` built from three things: esp32sim's own model of the carrier, the five
sensor models, and a clock with a script of what the lab is like.

### Wrapping the carrier

```rust
{{#include ../../code/host/lab-board/src/board.rs:lab_board}}
```

The carrier's model is the `esp_soc::Board` that `make_board` returns, the same one
the command line would use. Wrapping it rather than copying it means that the panel,
the touch controller, the I/O expander that resets the panel and the codecs all work
as they do on the plain carrier, and keep working when esp32sim improves them.

```rust
{{#include ../../code/host/lab-board/src/board.rs:new}}
```

`new` asks the carrier's model for its I²C devices before it adds any of its own, and
refuses a sensor whose address one of them answers at. On a real bus two parts at one
address would both acknowledge, and every read would mix their answers; in the
emulator the second would replace the first. The wiring's own test has already
checked this against the wiring's list of each carrier's parts, and a unit test of
`lab-board` checks that list against what esp32sim's models put on the bus. The error
is a plain enum with `Display` and `Error`:

```rust
{{#include ../../code/host/lab-board/src/board.rs:error}}
```

### Models you hand over and keep

`i2c_devices` returns its devices boxed: `Vec<(u8, u8, Box<dyn I2cDevice>)>`, the bus,
the address and the model. Once handed over, a box belongs to the bus. But the board
has to change what its sensors measure while the chip runs, and a test may want to
look at a model too. Chapter 10 met the same problem from the test's side and solved
it with `SharedDevice`, a handle to a model in an `Rc<RefCell<_>>`. For this chapter
the handle became an I²C device itself, so a board can give the bus a clone and keep
another:

```rust
{{#include ../../code/host/sim-harness/src/device.rs:shared_on_bus}}
```

The board's sensors are five such handles:

```rust
{{#include ../../code/host/lab-board/src/sensors.rs:sensors}}
```

All five models come from `esp-soc/src/devices/`, the same ones that `--board custom
--device 0:0x41:ina226` puts on a bus. Two of them convert on a schedule, the INA226 and
the AMG8833, and need to know the time. They read it from an `ImuMotion`, a pair of
atomics that esp32sim's boards share with their models (its name comes from the IMUs
that were its first users); the board stores the chip's time in it, at the rate it is
told:

```rust
{{#include ../../code/host/lab-board/src/sensors.rs:new}}
```

When the bus asks, the board hands it clones, each wrapped in a small `Counted` model
that counts the address phases the sensor acknowledged, for the board's report:

```rust
{{#include ../../code/host/lab-board/src/sensors.rs:on_bus}}
```

```rust
{{#include ../../code/host/lab-board/src/board.rs:board_model}}
```

That is the whole trait implementation that matters. The other 53 methods go to the
carrier's model, as `guest_reset` does, most of them in one line: the board implements
all 60, and none is left to the trait's default. The `tilt` in `i2c_devices`, and the
checks that four of the forwarding methods (`rmt_frame`, `leds`, `set_imu_motion`,
`imu_motion`) make before they pass a call on, are for the parts Chapter 25's product
adds to the carrier; a board
made with `new` has none of them. `uses_gpio_edges` returns `true` because the S3 calls
`advance_to` only for boards that say so, and the lab board needs the calls for its
clock; `waveshare-lcd4b` already says so, and the Mosaico's model, which says `false`,
gets its `advance_to` on the S31 regardless. Both chips call `i2c_devices` again after
every reset, with fresh controllers: the board hands over fresh clones of the same
models, so the sensors keep their state through a reset of the chip, as a sensor board
with its own supply does.

### What the sensors measure

A sensor model has setters in the units its part measures in, and they are not all
friendly. The AHT20 takes degrees and percent. The INA226 takes the bus voltage in volts
and the shunt voltage in millivolts. The TCS34725 takes counts per 2.4 ms integration
cycle. The BMP280 takes the raw counts of its converters, which the firmware's driver
turns into degrees and pascals with the calibration stored in the part. A test should
not have to know any of that. It should say what the lab is like:

```rust
{{#include ../../code/host/lab-board/src/environment.rs:conditions}}
```

and how that changes over time:

```rust
{{#include ../../code/host/lab-board/src/environment.rs:environment}}
```

An `Environment` is a list of points in emulated time with straight lines between
them; a point at the same time as the one before it is a step. Translating conditions
into each model's units is the board's job:

```rust
{{#include ../../code/host/lab-board/src/sensors.rs:apply}}
```

The BMP280 is the interesting one. Its model takes the counts its two converters would
produce, and the driver in the firmware compensates them with the part's calibration
words, a page of integer arithmetic from the datasheet. Rather than invert that
arithmetic, the board asks the model itself: it searches for the counts whose
compensation gives the temperature, then the pressure, on a scratch copy of the model.

```rust
{{#include ../../code/host/lab-board/src/sensors.rs:bmp280_counts}}
```

Forty steps of binary search per update, on a model that costs nothing to run. The
unit test checks that 25.08 °C and 1006.53 hPa, among others, come back within a
hundredth of a degree and two pascals.

### Time

The board brings the sensors up to date in `advance_to`:

```rust
{{#include ../../code/host/lab-board/src/board.rs:update}}
```

Two choices in it keep a run reproducible. The board takes its time only from the chip
(`now`, in the chip's own unit, converted with `clock_hz`), never from the host's
clock. And it updates at the start of fixed 10 ms periods, with the conditions at that
start, rather than whenever the bus calls. The S3 calls `advance_to` at every device
tick, the S31 at moments of its own. With fixed periods a sensor reports the same value
at the same emulated time, however often the board was asked.

### Booting it

A test builds the board, keeps what it wants of it, and gives it to the harness. The
chapter's first test does it on both chips, with an `afternoon()` that the section on
golden tests shows:

```rust
{{#include ../../code/host/firmware-tests/tests/ch24_board_models.rs:boot}}
```

The handles the test kept are the models the bus used, so after the run the test can
ask the AHT20's model how many conversions the firmware started: twelve, one a sample.
The firmware cannot tell the difference between this board and a carrier with a sensor
board plugged in, which is the point.

## The firmware

`ch24_lab_sensors` is the Lab Monitor's sensor side on either carrier. It scans the
bus, starts the sensors that answer, and then samples them once a second, a lab minute
each as in Chapter 17, through Chapter 17's alarms. The drivers are the ones the book
has used: `embedded-aht20`, `edrv-bme280` (whose BMP280 support Chapter 9 used) and
`ina226`, all on an Embassy shared bus. The TCS34725 and the AMG8833 have drivers in
the logic crate, written from their datasheets in Chapter 9's style and tested on the
host with `embedded-hal-mock`.

```rust
{{#include ../../code/firmware/ch24-board-models/src/bin/ch24_lab_sensors.rs:main}}
```

The scan reads one byte from every address and names what answers from the wiring.
Then each sensor is started, and the program keeps the ones that answered:

```rust
{{#include ../../code/firmware/ch24-board-models/src/bin/ch24_lab_sensors.rs:sensors}}
```

A missing sensor is `None`, not a panic. That is a design rule the capstone will
need: esp32sim's browser page runs the plain carriers, without the sensor board, and a
product that boots on the page must say what is missing and go on. The command line
shows it. On the S3, with `--board waveshare-lcd4b`:

```text
ch24_lab_sensors: on the esp32s3 on waveshare-lcd4b
bus: 0x14 gt911
bus: 0x18 es8311
bus: 0x20 tca9554
bus: 0x40 es7210
aht20 at 0x38: missing
bmp280 at 0x76: missing
ina226 at 0x41: missing
tcs34725 at 0x29: missing
amg8833 at 0x68: missing
no sensors: is the sensor board plugged in?
ch24_lab_sensors: done
```

On the S31, with `--board mosaico`, the bus has the Mosaico's six parts instead:

```text
ch24_lab_sensors: on the esp32s31 on mosaico
bus: 0x11 bmm150
bus: 0x12 bmm150
bus: 0x19 es8311
bus: 0x55 bq27220
bus: 0x5a cst9220
bus: 0x69 bmi270
```

and the same five "missing" lines. Those two runs are the golden files that
`tools/run_examples.py` checks.

Sampling reads what is there:

```rust
{{#include ../../code/firmware/ch24-board-models/src/bin/ch24_lab_sensors.rs:sample}}
```

and the loop checks Chapter 17's alarms, a limit only for the sensors that answered,
and Chapter 6's threshold on the hottest pixel of the thermal camera:

```rust
{{#include ../../code/firmware/ch24-board-models/src/bin/ch24_lab_sensors.rs:alarms}}
```

## Golden tests on a custom board

The test that runs `ch24_lab_sensors` on `lab-board` scripts an afternoon in the lab,
compressed to a second of emulated time per minute of the program's clock:

```rust
{{#include ../../code/host/firmware-tests/tests/ch24_board_models.rs:afternoon}}
```

It boots the program on each chip as shown above and compares the console with a
golden file per chip in `firmware-tests/golden/`. The S3's run:

```text
ch24_lab_sensors: on the esp32s3 on waveshare-lcd4b
bus: 0x14 gt911
bus: 0x18 es8311
bus: 0x20 tca9554
bus: 0x29 tcs34725
bus: 0x38 aht20
bus: 0x40 es7210
bus: 0x41 ina226
bus: 0x68 amg8833
bus: 0x76 bmp280
aht20 at 0x38: ready
bmp280 at 0x76: ready
ina226 at 0x41: ready
tcs34725 at 0x29: ready
amg8833 at 0x68: ready
08:00 21.5 °C 45 % 1013 hPa 120 mA, light 4000, surface 21.50 °C
08:01 21.6 °C 45 % 1013 hPa 120 mA, light 4090, surface 21.50 °C
08:02 23.6 °C 43 % 1013 hPa 120 mA, light 4840, surface 21.50 °C
08:03 25.6 °C 41 % 1013 hPa 120 mA, light 5590, surface 21.50 °C
08:04 27.6 °C 40 % 1013 hPa 120 mA, light 6340, surface 21.50 °C
08:05 29.5 °C 38 % 1013 hPa 120 mA, light 7000, surface 72.00 °C
alarm 1 raised: 08:05 Temperature 29.5 °C
hot surface raised
08:06 29.5 °C 38 % 1013 hPa 650 mA, light 7000, surface 72.00 °C
alarm 2 raised: 08:06 Supply current 650 mA
08:07 29.5 °C 38 % 1013 hPa 650 mA, light 7000, surface 72.00 °C
08:08 29.5 °C 38 % 1013 hPa 120 mA, light 7000, surface 24.00 °C
alarm 2 cleared
hot surface cleared
08:09 29.5 °C 38 % 1013 hPa 120 mA, light 7000, surface 24.00 °C
08:10 29.5 °C 38 % 1013 hPa 120 mA, light 7000, surface 24.00 °C
08:11 29.5 °C 38 % 1013 hPa 120 mA, light 7000, surface 24.00 °C
ch24_lab_sensors: done, 2 alarms
```

Every number can be traced back to the script. The first sample comes a second after
the program starts, so minute 08:0*n* is read a little after *n* + 1 s of emulated
time. The air starts warming at 2 s, and 08:01 already reads 21.6 °C, a little way up
the ramp; it reaches 29.5 °C at 6 s, read at 08:05, which crosses the alarm's 28 °C.
The hot plate goes on at 6 s, the supply draws 650 mA between 7 s and 9 s, and the
alarms and the threshold follow. "Light 4000" is the 400 counts per cycle of the
script times ten cycles: the TCS34725's driver integrates for 24 ms.

The S31's run differs in the scan, which lists the Mosaico's parts, and in four light
readings: 4100, 4850, 5600 and 6350 instead of 4090, 4840, 5590 and 6340. The S31 takes
its samples about 6 ms later, so they fall a little further along the light's ramp. The
temperatures and currents agree because they are shown with fewer digits. Both runs
repeat exactly, and the board's report, which `Sim::report` includes, gives the same
counts on both chips (on the S31 each line names `mosaico`):

```text
[lab] waveshare-lcd4b: aht20 at 0x38 addressed 51 times
[lab] waveshare-lcd4b: bmp280 at 0x76 addressed 67 times
[lab] waveshare-lcd4b: ina226 at 0x41 addressed 26 times
[lab] waveshare-lcd4b: tcs34725 at 0x29 addressed 55 times
[lab] waveshare-lcd4b: amg8833 at 0x68 addressed 28 times
```

The board is the carrier and more, and a second test makes sure of the "carrier"
part. It runs Chapter 15's gestures program, which uses the panel and the touch
controller and nothing of the sensor board, on `lab-board` with Chapter 15's touch
script, and compares it with Chapter 15's own golden file:

```rust
{{#include ../../code/host/firmware-tests/tests/ch24_board_models.rs:delegation}}
```

It passes on both chips, line for line. T14 timed the pair: the gestures program's
runs on both chips, about 17 s of emulated time each, took 25.4 s of wall time on
`lab-board` and 24.3 s on the plain carriers, about 4 % for a board that forwards
every call and updates five models a hundred times per emulated second.

> [!NOTE]
> **S31:** everything in this section runs on both chips through the library. The
> S31's command line has no `--board custom --device`, so a board of your own in a
> test is the only way to add a part to the Mosaico's bus.

## A part on SPI, read by DMA

Every part so far answers on I²C, where the chip's bus asks the board for devices once
and then talks to them itself. SPI is the other way round: each transaction goes to
the board, and the board decides what comes back on MISO. The example is a part the Lab
Monitor could use for what its thermal camera cannot see up close, a K-type
thermocouple on a soldering station or a reflow oven, through Analog Devices' MAX31855
converter. The sensor board's connector has I²C only, so the converter goes on a board
of its own: a bare module, esp32sim's `none`, which is the chip and its flash, with a
model that adds the one part.

### The converter's frame

The MAX31855 converts on its own, about ten times a second, and has no registers and no
commands. Pull chip select low and it shifts out 32 bits, most significant first:

| Bits | Content |
| --- | --- |
| D31..D18 | the probe's temperature, 14 bits, two's complement, in quarters of a degree |
| D17 | always 0 |
| D16 | a fault is present |
| D15..D4 | the cold junction's temperature, 12 bits, two's complement, in sixteenths of a degree |
| D3 | always 0 |
| D2, D1, D0 | the fault: shorted to the supply, shorted to ground, open |

The cold junction is the part itself, where the thermocouple's wires end; the converter
needs its temperature to turn the thermocouple's voltage into the tip's. The two
reserved bits are the frame's check. MISO with a pull-up and nothing driving it reads
all ones, and a frame with D17 or D3 set comes from no MAX31855. In code, the
constants and the faults:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/max31855.rs:frame}}
```

Decoding is a `TryFrom<[u8; 4]>`. Each temperature field sits at the top of a 16-bit
word, so reading the word as an `i16` and shifting it right keeps the sign, with no
masks and no sign extension by hand:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/max31855.rs:decode}}
```

The board model will need the other direction, a frame for given temperatures, and it
takes it from the same module:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/max31855.rs:encode}}
```

Sharing the format between the driver and the model is the wiring's idea again, with a
catch: a mistake in shared code is a mistake both sides agree on, and no test between
them finds it. So the host test checks both directions against the datasheet's own
examples, which neither side wrote:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/tests/max31855.rs:datasheet}}
```

The driver is small: one read of four bytes inside one transaction, on any
`SpiDevice`. The device owns chip select, so the driver never touches it:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/max31855.rs:driver}}
```

`cargo +stable test -p ch24-board-models-logic` runs it against a mock device, as
Chapter 10 did for I²C, with the expected transactions listed byte for byte.

### SPI2 with DMA on both chips

The pins go in the shared wiring, like the sensors' addresses. The converter has no
MOSI, and its chip select is a GPIO that the firmware drives, which is what will let a
board model see it:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/wiring.rs:spi_part}}
```

The firmware starts SPI2 as Chapter 11 did, with a DMA channel and its buffers, but
for reading: `with_miso` instead of `with_mosi`. `ExclusiveDevice` from
`embedded-hal-bus` puts the bus and the chip-select pin together into the `SpiDevice`
the driver takes, with `embassy-time`'s `Delay` for its async side. Only the DMA
channel differs between the chips: `SpiDmaChannel` is the S3's `DMA_CH0` or the S31's
`DMA_AXI_CH0`, a type alias per chip feature, so the code that starts the bus is the
same for both:

```rust
{{#include ../../code/firmware/ch24-board-models/src/lib.rs:thermocouple}}
```

MISO gets the pin's pull-up first. Without a converter, nothing drives the line, and
the driver can only tell that from a frame if the line then reads all ones. esp32sim
reads all ones from an undriven line either way. A real S3 need not: without the
pull-up, the line read low on the Freenove board of Appendix I, whose breakout board
puts a status LED on every pin, and the driver read eight frames of 0 °C at the tip
and 0 °C at the junction, a frame that a converter could send. The pull-up has to
survive `with_miso`, which sets the pin up again without one, so the
bus gets the input's signal from `peripheral_input()`. That signal is frozen: the SPI
driver connects it and leaves the pin's configuration alone.

The `let Ok(device) = ...` with no `else` is not an oversight. Setting an esp-hal GPIO
cannot fail, its error type is `Infallible`, and Rust accepts a pattern that leaves out
a case that cannot exist.

The program reads twice a second, eight times. The converter starts a conversion when
chip select rises, and a conversion takes up to 100 ms, so reading faster gets the
same value again:

```rust
{{#include ../../code/firmware/ch24-board-models/src/bin/ch24_thermocouple.rs:read}}
```

From the command line, on `none`, nothing answers:

```console
$ tools/fw.py s3 run -p ch24-board-models --bin ch24_thermocouple -- \
    --exit-on "ch24_thermocouple: done" --max-seconds 10
```

```text
{{#include ../../code/firmware/ch24-board-models/golden/ch24_thermocouple-s3.txt}}
```

That is already a result. The DMA channel moved four bytes of 0xFF from SPI2 into the
buffer, which started out as zeros, and the driver told a line that nobody drives from
a frame. The S31 prints the same eight lines.

### The board model

The model keeps the converter's state behind a handle, as `Sensors` does for the I²C
parts, so a test can change what the probe measures while the chip runs:

```rust
{{#include ../../code/host/lab-board/src/thermocouple.rs:converter}}
```

The board itself uses two hooks. `gpio_changes` follows chip select. `spi_transfer`
answers each transaction: with the converter's frame while chip select is low, with
ones otherwise, as the trait's default does for a board with nothing on MISO:

```rust
{{#include ../../code/host/lab-board/src/thermocouple.rs:board}}
```

The order of the calls is what makes this work, and both chips get it right. Both
call the board as soon as the firmware's store to a GPIO register changes an output:
the S31 through `gpio_changes`, the S3 through `gpio_output_at`, whose default calls
`gpio_changes`. The S3 also delivers any change still pending before it hands a
transaction to the board. Either way, the board has seen chip select fall before the
transaction arrives. Whatever `spi_transfer` returns, the chip's SPI model writes to
memory through the DMA channel the firmware gave it, the GDMA on the S3 and the
AXI-GDMA on the S31, and the descriptor chain ends as it would on silicon.

A board with several parts on one controller, each on its own chip select, would want
to know the pins of each transaction. `uses_spi_pins` and `spi_transfer_pins` give
them, on the S3; following chip select through `gpio_changes`, as here, works on both.

### The test

The test boots the program on each chip, on `Board::None` with the model, and changes
the converter between readings: the probe goes into a hot-air stream after the second,
comes unplugged after the fourth, and is back after the sixth:

```rust
{{#include ../../code/host/firmware-tests/tests/ch24_board_models.rs:thermocouple_test}}
```

```text
{{#include ../../code/host/firmware-tests/golden/ch24_thermocouple_probe-s3.txt}}
```

Each change shows in the next reading: the test stops the run as soon as reading 2 is
printed, half a second before reading 3, and sets the state then. Stopping on a line
is exact, so the runs repeat. The cold junction reads 24.56 °C, not the 24.5625 °C that
the model sent: the driver keeps hundredths and drops the rest. Both chips print the
same readings. The model counted eight frames, all with chip select low, and no
transaction without it.

> [!NOTE]
> **Emulator:** both chips call `spi_transfer` for GP-SPI2 and GP-SPI3 in 0.5.0,
> and both deliver what it returns by DMA, the S3 since commit `1dd0575d` (6 December
> 2026, merged with #462). Transfers take no time on the wire, as Chapter 11
> measured. On the S31's Mosaico, SPI2 is the
> panel's and SPI3 the storage NAND's, so a board of your own that wraps the Mosaico
> must pass those transactions on, as `LabBoard` does with every call.

## A board in another process

`lab-board` runs inside the test's process, linked against esp32sim. Sometimes the
board is better somewhere else: a device simulator written in Python or C, a recording
of real traffic, a model shared with a team that does not use Rust. For those,
esp32sim offers `--board socket:PATH` (or `tcp:HOST:PORT`): a board whose calls go to
another program over a socket, as one JSON object per line. Its protocol is in
esp32sim's `docs/socket-board.md`.

### Time on both sides

The emulator keeps the clock. Every time on the socket is in nanoseconds of emulated
time since power-on. The peer makes two promises, in its `hello` and again after each
exchange:

- **`quiet_until`**: it will say nothing before this time. `null` means never.
- **`latency`**: it answers what it is sent no sooner than this. `null` means it never
  answers.

The emulator runs freely until the earlier of `quiet_until` and the first event since
the last exchange plus `latency`. Then it sends `sync` with the time, and waits for the
peer's messages up to `done`. Between those moments the chip runs at full speed and
the board's callbacks cost no exchange. A message from the peer carries its own time,
which may be later than the sync, and the emulator holds it until then. With a peer
that is itself deterministic, a run repeats exactly.

What crosses the socket is the UARTs and GPIOs: `uart_tx` with the bytes and their
route (port, pins, baud), `gpio_out` for the pins the peer asked for, and `reset`;
back from the peer, `uart_rx`, `gpio_in` (it drives a pin) and `release` (it stops
driving one). I²C and SPI do not cross: a device on those buses must answer within
the transfer, and forwarding it would cost a round trip over the socket for every
byte.

### What Trial T14 found

The first plan for this chapter was a serial temperature probe on UART1. T14 tried it
on an earlier esp32sim, commit `f788546f`, and the program never got past starting the
UART. On the S3, esp-hal's `Uart::new` writes the UART's `REG_UPDATE` bit (bit 31
of `UART_ID_REG`, offset 0x80) to move the new settings into the UART's clock domain,
and waits for the hardware to clear it. esp32sim's S3 UART model treated that register
as plain storage, so the bit stayed set and the driver waited forever. On the S31
esp32sim models UART0 only, and UART1's `REG_UPDATE` at 0x98 never clears either. The
socket board's UART path itself worked: esp32sim's own tests drive it with small
hand-written guests that never write `REG_UPDATE`.

The book sent the S3's half upstream as a pull request,
[#478](https://github.com/mikroverk/esp32sim/pull/478): the bit now clears when it is
written, on the S3 and on the C3. It was merged on 9 December 2026, and `dbd421ae`
contains it.

> [!NOTE]
> **Emulator:** since `dbd421ae`, esp-hal's `Uart::new` returns on the emulated S3, for
> every UART. On the S31's UART1 it still spins in `sync_regs` in 0.5.0, which models
> that chip's UART0 only. The book's other programs print through USB-Serial-JTAG and
> never met either.

By then the GPIO side had worked on the first try, in both directions, and the probe had
changed to one that needs nothing but a pin: a TMP05 from Analog Devices. A TMP05 has no
bus. It drives its output high for a time TH and low for a time TL, over and over, and
the temperature is in their ratio: T = 421 − 751 × TH / TL, in degrees Celsius. At 25 °C
the datasheet gives TH = 40 ms and TL = 76 ms. Such a probe asks more of a socket board
than a UART would: every edge must arrive at its exact emulated time, or the temperature
comes out wrong. The probe stayed, and the serial line came back in another role once
the S3's UART started: a bench computer's line to the rig, which asks how the block is
doing.

### The heater rig

The rig is a heater block of about 11 g of aluminum, a 30 W heater switched by a
MOSFET on GPIO 5, the TMP05 on GPIO 18, and a thermal cutout on GPIO 6: a switch on the
block that holds the line low while closed and opens when the block reaches 60 °C,
after which the chip's pull-up takes the line high. A bench computer's serial line
reaches UART1, its TX on GPIO 17 and its RX on GPIO 21, at 115,200 baud. Its wiring
joins the rest in the logic crate:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/wiring.rs:heater_rig}}
```

The firmware decodes a period with the datasheet's formula, in integers and rounded to
a hundredth of a degree:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/heater.rs:tmp05}}
```

`ch24_heater` holds the block at 45 °C with an on-off thermostat: Chapter 6's
`Threshold` turned around, so that its "too hot" switches the heater off, and its
hysteresis keeps the heater from switching at every reading near the setpoint.

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/heater.rs:thermostat}}
```

A task times the probe's pulses with GPIO edge interrupts and Embassy's `Instant`, at
a microsecond's resolution, and sends each period's temperature to `main`:

```rust
{{#include ../../code/firmware/ch24-board-models/src/bin/ch24_heater.rs:probe}}
```

`main` switches the heater, never heats without a reading for half a second, and stops
at once if the cutout opens. A silent probe switches the heater off but leaves the
thermostat as it was, so the first reading after it switches the heater on again if
the block still needs heat, as the first reading of the run does:

```rust
{{#include ../../code/firmware/ch24-board-models/src/bin/ch24_heater.rs:control}}
```

After each reading, `main` also leaves the temperature and the heater's state where the
serial line can find them: a `Cell` behind a blocking mutex, since the latest value is
all the line needs and nothing waits for it.

### A serial line

The bench computer sends one command a line, ended by `\n`, and gets one line back.
The logic crate gathers bytes into lines and lines into commands, so that the host can
test it. A line too long for its buffer is refused whole, so that its tail cannot pass
for a command of its own:

```rust
{{#include ../../code/firmware/ch24-board-models-logic/src/heater.rs:terminal}}
```

The firmware starts UART1 with the rest of the rig, at 115,200 baud and otherwise
esp-hal's defaults (eight data bits, no parity, one stop bit), and a task answers on
it. `read_async` returns as soon as the buffer is full or the line has gone quiet for
the UART's receive timeout (by esp-hal's default, ten characters' time), with however
few bytes have come; `write_all` comes from embedded-io-async's `Write` trait, as for
Chapter 18's sockets, and writes an answer to its end:

```rust
{{#include ../../code/firmware/ch24-board-models/src/bin/ch24_heater.rs:terminal}}
```

### The peer

`lab-heater` is a host crate, a library with a small binary. The block is a thermal
model: the heater's power flows in, a loss proportional to the difference with the
room flows out, and the probe follows the block with a lag of half a second.

```rust
{{#include ../../code/host/lab-heater/src/block.rs:constants}}
```

```rust
{{#include ../../code/host/lab-heater/src/block.rs:block}}
```

The model moves in 1 ms steps with sums and products only. That is deliberate: a
function like `exp` may round differently on another host's math library, and the
probe's readings end up in golden files.

The protocol side is a `Rig` that answers one message at a time. Its `hello` asks for
GPIO 5's changes and for UART1's bytes only (by default a peer is sent every UART's
bytes, the console's included), and promises nothing about answers, because the rig
answers nothing the chip does. What the heater does shows in the probe's next edge,
and the bench computer speaks at times of its own; the rig names both anyway:

```rust
{{#include ../../code/host/lab-heater/src/peer.rs:hello}}
```

The bench computer is a schedule in the same crate: three requests for the status, and
one command the rig does not know.

```rust
{{#include ../../code/host/lab-heater/src/peer.rs:bench}}
```

At each sync the rig sends every edge due by then, each stamped with its own time, and
every command due by then as `uart_rx`: bytes on the line into GPIO 21 at 115,200 baud,
the first starting at the command's time. Its `quiet_until` is the earlier of the next
edge and the next command. Before each edge it runs the block up to the edge's time,
applying the heater's changes at the times the chip made them:

```rust
{{#include ../../code/host/lab-heater/src/peer.rs:sync}}
```

```rust
{{#include ../../code/host/lab-heater/src/peer.rs:high_time}}
```

What the chip writes on UART1 comes back as `uart_tx`, with the time its first byte
went into the TX FIFO (`t`) and the time its last one did (`t_end`). The rig keeps the
bytes until a line ends, and the line with the time it ended:

```rust
{{#include ../../code/host/lab-heater/src/peer.rs:uart_tx}}
```

The peer and the firmware share the TMP05's constants from the logic crate, and the
heater's pins from the wiring, so the two sides of the socket cannot disagree about
them either. `serve` reads lines, hands each to the rig, and writes its answers:

```rust
{{#include ../../code/host/lab-heater/src/peer.rs:serve}}
```

### Running it

From the command line, the peer first, since the emulator connects to it:

```text
cargo run -q --manifest-path code/host/Cargo.toml -p lab-heater -- /tmp/heater.sock &
tools/fw.py s3 run -p ch24-board-models --bin ch24_heater -- \
    --board socket:/tmp/heater.sock --max-seconds 40 --exit-on "ch24_heater: done"
```

`tools/run_examples.py` does the same for a program whose harness line says
`peer=lab-heater`: it builds and starts the peer on a socket in a temporary folder,
waits until it listens, and adds `--board socket:` to esp32sim's flags. The S3's run:

```text
{{#include ../../code/firmware/ch24-board-models/golden/ch24_heater-s3.txt}}
```

The block warms at nearly 3 °C a second at first, the heater goes off at 45.6 °C, and
the reading goes on rising to 46.8 °C. That overshoot is the probe's lag: the block
was already hotter than the probe said when the heater went off. A real thermostat on
a real block behaves the same way, and this one learned it without a board.

The bench computer's side of the run is in the peer's report, on its standard error
when the emulator hangs up:

```text
lab-heater: 356 syncs, 176 readings, 4 gate changes, cutout closed
lab-heater: 5.000 s > status
lab-heater: 5.001 s < 34.34 °C, heater on
lab-heater: 10.000 s > status
lab-heater: 10.001 s < 46.76 °C, heater off
lab-heater: 12.500 s > temp?
lab-heater: 12.501 s < error: unknown command
lab-heater: 15.000 s > status
lab-heater: 15.001 s < 45.33 °C, heater off
```

At 115,200 baud a command's seven bytes take 608 µs on the line. The receive timeout
then waits ten characters' time, 868 µs, as it would on silicon, and each answer was
in the TX FIFO within 15 µs after that: its last byte at 5.001490 s for the first. The
answer's own 21 bytes then take 1.8 ms more on a real line; `t_end` says when the chip
wrote them, not when they left. The run's 20 s of emulated time took a fraction
of a second of wall time and 356 exchanges: two per period of the probe, and one for
each command. The emulator's report says so on its `[socket]` line, with the 27 bytes
the rig sent and the 88 the chip answered.

The same run works from a test. The harness gives a test esp32sim's `SocketBoard`
through `board_model`, since it is a `BoardModel` like any other, from esp32sim's
command-line crate (`esp32sim`, a library as well as a binary). The test serves the
rig from a thread, and gets the rig back when the run is over:

```rust
{{#include ../../code/host/firmware-tests/tests/ch24_board_models.rs:peer}}
```

```rust
{{#include ../../code/host/firmware-tests/tests/ch24_board_models.rs:heater_test}}
```

The console is the same as the command line's, line for line, and the test checks it
against the same lines. It also checks what only the peer knows: the rig saw as many
gate changes as the program reports switches, the block itself, not the probe, ends
within the band, and the bench computer got the four answers it should have, each
within 2 ms of its command.

A second test breaks the rig. With `Fault::StuckOn` the heater's MOSFET has failed
short, and the heater stays on whatever the chip says:

```rust
{{#include ../../code/host/firmware-tests/tests/ch24_board_models.rs:stuck_test}}
```

```text
{{#include ../../code/host/firmware-tests/golden/ch24_heater_stuck-s3.txt:9:}}
```

The cutout opened when the block reached 60 °C, at 14.096 s, at the start of a period
of the probe. The same edge ended the period before, so a reading arrived with it,
and the program, which looks at the cutout with every reading, saw it within a
millisecond, while the lagging probe still said 58.61 °C. It is a test that
would be hard to run on a bench, where the fault means a burnt heater.

A third test takes the probe away. With `Fault::ProbeSilent` the probe sends nothing
from 3 s to 4 s, as a loose connector would, and its line stays low:

```rust
{{#include ../../code/host/firmware-tests/tests/ch24_board_models.rs:silent_test}}
```

```text
{{#include ../../code/host/firmware-tests/golden/ch24_heater_silent-s3.txt:4:8}}
```

Half a second after the last reading the program switches the heater off, and again
half a second later. The period that spans the silence has a low time of a second,
which no TMP05 sends, so the probe task drops it; the reading after it, at 4.1 s,
switches the heater on again. The block reaches its setpoint 0.7 s later than in the
healthy run, and the run ends with the same 49 % of heating, in six switches.

> [!NOTE]
> **S31:** esp32sim's command line offers `--board socket:` for the classic ESP32, the
> S3 and the C6. Through the library, T14 connected a `SocketBoard` to the S31 with a
> nanosecond clock: the peer's drives reached the chip (GPIO 6 read low, and five
> periods of the TMP05 measured within 2 µs of the S3's), but the chip's outputs did
> not reach the peer, since the S31's bus does not call `gpio_output_at`, and T14's
> program stopped at starting UART1, which 0.5.0 does not model yet. `ch24_heater`
> therefore runs on the S3 only.

## Contributing a model upstream

`lab-board` lives in the book because it is the book's product. A model of a part or a
board that others own, though, is worth giving back: the next person with a TMP05 or a
Waveshare board starts where you stopped, and esp32sim's maintainers keep it working
when the emulator changes. esp32sim's `docs/adding.md` has the recipes:

- **A device** is an `I2cDevice` (or an `esp_periph::Device` for a peripheral) in
  `esp-soc/src/devices/` or the chip crate, with the datasheet sections it follows in
  its first comment, as the AMG8833's and the INA226's have. `Reg8Device` covers parts
  that are only registers.
- **A board** is one `impl BoardModel`, one arm in the chip's `make_board`, and a few
  names by hand: the `--board` help in `cli/src/lib.rs`, the page's lists in
  `web/emu.js`, `web/workbench.js` and `web/run.html`, a row in `docs/boards.md` and
  `docs/cli.md`, and a run script under `examples/<board>/`.
- **An event a chip does not deliver yet** is a change to that chip's bus, and, for a
  kind of event no method carries, a new `BoardModel` method with a default, so that
  no existing board changes. The S31's UART calls need only the first: `uart_tx` and
  `uart_rx` exist.

A pull request is easier to take with evidence: a test in the emulator's own suite,
the run of an unchanged program (an Arduino library, an esp-hal example) against the
model, and a check that nothing else got slower or different, since every board and
every firmware shares the bus. For a larger change, esp32sim's `CONTRIBUTING.md` asks
for an issue first. For the gaps the book finds, its rule (the plan's decision 14) is
an issue or a pull request on esp32sim, and a fallback in the chapter until the change
is merged. The S3's `REG_UPDATE` above went
that way, from T14's finding to #478 and a serial line in the rig; the S31's UART1 is
still on the list.

## Putting it together: the Lab Monitor's board

What Chapter 25 takes from this chapter:

- **`lab-board`**, on both chips: `waveshare-lcd4b` with the sensor board for the S3,
  `mosaico` with the same sensor board for the S31, the carrier's panel, touch and
  codecs unchanged. `LabBoard::new(chip)`, `with_environment`, `sensors()` for direct
  access to the models, and `base()` for the harness.
- **The wiring** in `ch24-board-models-logic`: the sensor board's addresses, each
  carrier's own parts, the connector's pins, and the checks. The capstone's
  board-support crates take each carrier's description from it; they name their pins
  as esp-hal's pin types and do not repeat `start`'s check.
- **Scripted conditions** (`Conditions`, `Environment`) for a day in the lab, and the
  board's report of how often each sensor was addressed.
- **Two drivers**, the TCS34725's and the AMG8833's, tested on the host.
- **A firmware rule**: a missing sensor is reported, not fatal, so the product boots on
  esp32sim's browser page, which has the carriers but not the sensor board.

What it does not get here: the status ring that `waveshare-lcd4b` lacks, a tilt sensor
for the S3, and the heater rig, which stays an example of a board in another process.

## On a board

- **Compare the wiring with the schematic.** When the sensor board exists, check each
  address strap (the INA226's A0, the AMG8833's AD_SELECT) and each pin against
  `wiring.rs`, line by line. The model is a claim; the schematic is the fact.
- **Scan the real bus.** `ch24_lab_sensors` prints what answers. Its list on a real
  carrier should match the emulator's, part for part; a part esp32sim does not model
  (a second codec, an EEPROM) shows up as `unknown`.
- **Capture the bus.** A logic analyzer on SDA and SCL during the first samples shows
  the same transactions as the board's report counts, at the real bus's pace.
- **Watch the overshoot.** On a real heater, the probe's lag, the heater's power and
  the block's mass decide how far past the setpoint it goes. Measure it, then put the
  numbers into `lab-heater`'s constants, and the emulated runs will predict the next
  change to the thermostat.
- **Talk to the rig by hand.** A USB-to-serial adapter on GPIO 17 and 21 (its RX to
  the chip's TX) and a terminal program at 115,200 baud hold the bench computer's
  conversation. Many terminal programs end a line with `\r` alone; the terminal
  ignores `\r` and waits for `\n`, so set yours to send both.
- **Give the converter time.** The MAX31855 needs up to 100 ms for a conversion, after
  power-on and after every read. The model answers at once; the part sends the last
  frame again, or at power-on one that is not yet meaningful.
- **A frame of zeros.** A MISO line held low reads as 0.00 °C at both ends, and the
  reserved bits cannot tell it from a real frame. A probe and a cold junction both at
  exactly zero are a wiring problem until shown otherwise.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no sensor
> board, `ch24_lab_sensors` reported all five sensors missing, as it does on the plain
> carrier in esp32sim, and found none of the carrier's own parts on the bus either.
> `ch24_heater`, with no rig on its UART, never heard the probe: it printed "probe
> silent: heater off" at every half-second timeout, 40 times, and never switched the
> heater on. In the board's first runs, `ch24_thermocouple` read eight frames of 0.00 °C
> from a MISO line nothing drove: the pin read low, held there by the status LED the
> board's breakout puts on every pin. That run led to the pull-up described above, and
> with it the board reports "no converter answers" eight times, exactly as esp32sim
> does. The converter itself, the rig and the sensor board wait for the hardware.

## Common pitfalls

- **Taking time from the host.** A board that reads `Instant::now()` or sleeps in a
  thread makes every run different. Take time from `advance_to` only.
- **Updating at whatever moment the bus calls.** The S3 and the S31 call the board at
  different moments, and so does the same chip after an unrelated change. Quantize
  updates to fixed periods of emulated time.
- **Getting the clock's unit wrong.** `VirtualCycle` is CPU cycles on the S3 and
  nanoseconds on the S31. A model given the wrong rate runs about four times too fast
  or too slow; use `Chip::board_clock_hz`.
- **Expecting `advance_to` on the S3 from a board that says `uses_gpio_edges() ==
  false`.** The S3 does not call it. The Mosaico's model says `false`, and gets the
  calls only because the S31 ignores the flag.
- **Two parts at one address.** The second attached replaces the first in the
  emulator, where on a real bus both answer. Check the carrier's own parts before
  adding yours.
- **Holding a `SharedDevice` borrow while the chip runs.** The bus borrows the model
  for every byte; a second borrow panics. Change a model between runs, or through the
  board in `advance_to`.
- **A peer that answers late.** A socket peer must send, at a sync, everything it will
  say about what it has received, with later times where needed. One that waits for the
  next sync may never get one.
- **A peer that listens to every UART.** Without `"uarts"` in its `hello`, the peer
  receives every UART's bytes, the console's too, each an event it promised to answer
  within its latency. `lab-heater` asks for UART1's alone.
- **A part that answers every transaction.** A model that ignores chip select answers
  transactions meant for other parts on the bus. Follow chip select, and count what
  the part was not selected for, as `ThermocoupleBoard` does.
- **Sharing a format and trusting it.** A frame encoder shared by the driver and the
  model makes both wrong together. Test it against the datasheet's examples.
- **Floating-point functions in a model.** `exp`, `sin` and `powf` may round
  differently on another host. Integrate with sums and products, or round results
  before they reach a golden file.

## Summary

- esp32sim is a workspace of crates: cores, shared peripherals, a chip-neutral
  `Machine`, and a crate per chip with its boards. The chip never knows its board; a
  `BoardModel` interprets what happens at its pins and provides what hangs off them.
- `BoardModel` has 60 methods, all but `name` with defaults. Time comes through
  `advance_to` in the chip's unit, CPU cycles on the S3 and nanoseconds on the S31,
  and not every chip calls every hook: the S31's bus has no UART or `gpio_output_at`
  calls yet.
- A board of your own can wrap an existing one and forward to it. `LabBoard` keeps the
  carrier's model and adds five of esp-soc's sensor models to its I²C bus, through
  `SharedDevice` handles that the board, the bus and a test share.
- Pins and addresses live once, in a `no_std` crate that the firmware and the board
  model both read; the firmware checks its pins against it at start. The sensor board
  moves the INA226 to 0x41 and the AMG8833 to 0x68 to fit both carriers.
- What the sensors measure is a script in emulated time, applied at fixed 10 ms
  periods, so a run repeats exactly on both chips, and golden files per chip hold it.
- On SPI the board answers each transaction itself, in `spi_transfer`, and follows chip
  select through `gpio_changes`, which both chips deliver before the transaction. The
  bytes it returns reach memory by DMA on both chips, so the MAX31855's driver runs
  unchanged over esp-hal's `SpiDma` and `embedded-hal-bus`'s `ExclusiveDevice`.
- `--board socket:` puts a board in another process, keeping emulated time with
  `quiet_until` and `latency`. It carries UARTs and GPIOs on the S3. The chapter's
  heater rig speaks through a TMP05's pulses, timed to the microsecond, and answers a
  bench computer on UART1, whose esp-hal driver starts on the emulated S3 since
  `dbd421ae`.
- Models worth sharing go upstream with tests and evidence, after an issue. The S3's
  `REG_UPDATE` fix, #478, went that way.

## Exercises

1. **A slow drift.** Add a drift to `Environment`: a small, slow wobble of the air
   temperature around its scripted value, of the kind a door opening makes. Check that
   the run still repeats exactly.
   *Hint:* compute the wobble from emulated time with a triangle wave of sums and
   products, not `sin`. Add it in `Environment::at`, and test it on the host before
   booting a chip.

2. **A sensor that drops out.** The capstone must survive a sensor that stops
   answering in the middle of a run. Give `lab-board` a way to unplug one sensor at a
   given time, and make `ch24_lab_sensors` say so once and go on with the others.
   *Hint:* `Counted` already sits between the bus and each model. A flag in it that
   makes `start_address` return `false` is an unplugged part. The firmware needs to
   remember which sensors failed, so that it says so once, as Chapter 10's alarm
   program did for its one sensor.

3. **Notice a stuck heater.** In the stuck-heater run, the program switched the heater
   off at 45.6 °C and then watched the block heat for five more seconds. Make it
   notice: a block that keeps heating more than a few degrees past the setpoint after
   the heater went off has a heater that did not. *Hint:* remember the temperature at
   the last "off". The probe's lag makes some overshoot normal, 1.2 °C in the healthy
   run; choose a margin above that, and test both runs.

4. **A second probe.** Add a second TMP05 to the rig, on another pin, measuring the
   room, and make the thermostat print the block's rise above the room.
   *Hint:* the peer sends edges for both probes from one `sync`, each with its own
   times; keep two "next edge" times and take the earlier one as `quiet_until`.

5. **Two thermocouples.** Add a second MAX31855 on the same SPI2, with its chip select
   on GPIO 11, and read both probes in turn. Make the model answer each converter on
   its own chip select, and check that a test can tell them apart.
   *Hint:* `embedded-hal-bus`'s `ExclusiveDevice` owns the bus; two devices on one bus
   need a shared one, such as `embassy-embedded-hal`'s `SpiDevice` over a mutex
   (Chapter 11), the SPI twin of Chapter 9's shared I²C. In the model, keep a
   `Thermocouple` per chip select; two selects low at once is a bug worth an
   assertion.

6. **A model upstream.** Write esp32sim's issue for the S31's UART1: what esp-hal 1.3.0
   writes when it starts the UART, what it waits for, what the model does, and the
   smallest program that shows it.
   *Hint:* on the S31, `t14_socket` stops at "uart1: starting"; the `--profile` flag of
   esp32sim shows the loop's address. #478 is the S3's half of the same story: read its
   tests before writing yours. Before you file it, check that the newest esp32sim
   still has the gap.

7. **A setpoint from the bench.** Give the terminal a second command, `set 40.5`, that
   moves the thermostat's setpoint, answers with the new one, and refuses a setpoint
   above the cutout's 60 °C. Add it to the bench computer's schedule and check that the
   block settles near the new setpoint.
   *Hint:* parse the number in the logic crate and test it there, out of range and
   malformed included. The thermostat lives in `main`; send it the new setpoint through
   an Embassy `Signal` (Chapter 6), which keeps only the latest.
