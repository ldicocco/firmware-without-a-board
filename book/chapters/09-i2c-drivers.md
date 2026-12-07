# Chapter 9 · I²C and Sensor Drivers

> [!NOTE]
> **Sketch, 7 December 2026.** Part II, second chapter. Builds on Chapter 3 (owned
> peripherals and pins), Chapter 5 (async waiting), Chapter 6 (the pipeline and the shared
> bus preview) and Chapter 7 (`--debug i2c`). Chips: S3 yes, on `custom`; S31 waits for
> T2 (esp-hal's I²C against the Mosaico's devices). Boards: `custom` with `--device`
> (S3), `mosaico` (S31). Crates: `esp-hal` 1.2.3 (`i2c::master`), `embedded-hal` 1.0,
> `embedded-hal-async` 1.0, `embassy-embedded-hal` 0.6.0, driver crates for the AHT20,
> BMP280, INA226, BMI270, BMM150 and BQ27220 (to choose; none is pinned yet). Trials: T2.
> Plan: Sections 4.5, 9, 10 and 11 (Chapter 9).

Most sensors you will connect to a microcontroller speak I²C: two wires, a clock and a
data line, shared by every device on the bus, each device answering to its own 7-bit
address. A temperature sensor, a pressure sensor, a current monitor and an IMU can all
sit on the same two pins. That economy has a price: the protocol is slow, a stuck device
can hold the whole bus, and every device has its own register map that you learn from
its datasheet.

A driver is the code that turns that register map into a Rust API: `temperature()`
instead of "write 0x00, read two bytes, shift right by four, multiply by 0.0625". In this
chapter you write one from the datasheet, for the TI TMP102, and you write it the way
the Rust embedded ecosystem expects: generic over the `embedded-hal-async` `I2c` trait,
with its registers as types and an error type that implements `Display` and
`core::error::Error`. Because it is generic, the same driver runs on the S3, on the S31,
against a mock in a host test (Chapter 10) and against esp32sim's model of the chip.

For the other sensors you use existing crates, which is what you would do in practice,
and you put several drivers on one bus. The emulator's `custom` board lets you wire any
of nearly 40 modeled I²C devices onto an S3 from the command line, so the chapter can
use sensors you do not own.

**In this chapter you will learn:**
- how I²C works: addresses, ACK and NACK, reads, writes and the repeated start
- how to use esp-hal's I²C master, blocking and async, and the `embedded-hal` traits it
  implements
- how to write a driver from a datasheet: registers as types, conversions, errors with
  `Display` and `core::error::Error`, and an async API generic over the bus
- how to choose and use driver crates, and put several drivers on one bus
- how to wire devices onto esp32sim's `custom` board, and drive IMUs with `--imu-motion`
- what runs on the Mosaico's I²C bus on the S31

## The I²C protocol

Plan:
- Open-drain lines and pull-ups; the controller drives the clock; a transaction is a
  start, an address byte with the read/write bit, data bytes each acknowledged, a stop.
- ACK and NACK: a missing device NACKs its address; a device may NACK data.
- The repeated start: write a register pointer, then read without releasing the bus
  (`write_read`). Why most sensors need it.
- Speeds (100 kHz, 400 kHz), clock stretching, and what a stuck bus looks like.
- A transaction drawn as a timing diagram (Graphviz or a table of bits).

## esp-hal's I²C master

Plan:
- `esp_hal::i2c::master::I2c::new(peripherals.I2C0, Config::default())` returns a
  `Result` (`ConfigError`), then `.with_sda(pin)` and `.with_scl(pin)`;
  `Config::default().with_frequency(Rate::from_khz(400))`.
- Blocking `write`, `read`, `write_read`; `into_async()` for `write_async`,
  `read_async`, `write_read_async`; the `embedded-hal` and `embedded-hal-async` `I2c`
  traits on top. The error enum and what an acknowledge failure looks like.
- **Changed in esp-hal 1.x:** pins are attached with builder methods after `new`, and the
  configuration is a `Config` value; older code passed pins and a frequency to `new`.
- **Emulator:** the S3's I²C controller model reports an acknowledged transfer as silicon
  does since esp32sim #282 (October 2026); before that, every esp-hal write failed with
  an acknowledge error. `--debug i2c` prints each transaction.

## Writing a driver from a datasheet: the TMP102

Draft: Open the TMP102 datasheet (TI SBOS397) at its register map and you find four
registers behind a pointer: the temperature, a configuration, and a low and a high
threshold. You write the pointer, then read or write two bytes. The temperature is a
12-bit two's-complement number, left-justified, in steps of 0.0625 °C, or 13 bits in
extended mode. Everything a driver does follows from that page, and the work is to make
the page impossible to misuse: a register is an enum, not a `u8`; the configuration is a
struct with named fields that converts to and from its two bytes; a reading is a type
with units, not a raw `i16`.

Plan:
- Registers as an enum with `From<Register> for u8`; the configuration as a struct with
  conversions (`From<u16>`/`TryFrom<u16>`); `try_from` and lossless conversions rather
  than `as`.
- The temperature conversion with its edge cases (negative values, extended mode),
  tested on the host in Chapter 10.
- An error type: the bus error wrapped, plus driver errors (an unexpected value), with
  `Display`, `core::error::Error` and `From` for `?`.
- The API: `Tmp102<I2C>` generic over `embedded_hal_async::i2c::I2c`, constructed with
  an address type that allows only 0x48–0x4B; `temperature().await`, `set_config`,
  thresholds, shutdown and one-shot conversion; `release()` to give the bus back.
- A blocking twin, or not: the chapter decides whether to show `maybe-async` patterns or
  keep async only.
- **Emulator:** esp32sim's TMP102 model has the four registers, normal and extended
  formats, and a pointer that persists across transactions; conversions complete at once,
  and it measures 25 °C unless the host sets another temperature (the model has a
  setter, used from Chapter 10's harness).

## Driver crates for the others

Plan:
- How to choose a crate: `embedded-hal` 1.0 (not 0.2), async support, `no_std`, no
  allocator, maintenance, license. Check each candidate's version and traits before
  writing (none is in the lock file yet).
- AHT20 (temperature and humidity, CRC-checked frame), BMP280 (pressure, integer
  compensation), INA226 (bus voltage, current and power).
- If no suitable async crate exists for one of them, the chapter writes a short driver of
  its own, or uses a blocking crate in a task and says what that costs.

## One bus, several drivers

Plan:
- Chapter 6's preview made real: the async I²C in an `embassy_sync::mutex::Mutex` with
  `CriticalSectionRawMutex`, one `I2cDevice` from `embassy-embedded-hal` per driver, one
  task per sensor, or one task reading all of them in turn. Which to prefer and why.
- Addresses that collide: the INA226 answers from 0x40 to 0x4F and the SHT21/HTU21D at
  0x40, so a Lab Monitor with both must strap the INA226 elsewhere. The emulator refuses
  two devices on one (bus, address).

## Wiring devices in the emulator

Draft: On a real bench you would solder headers and run jumper wires. On esp32sim's
`custom` board you name the devices on the command line: `--board custom --device
0:0x48:tmp102` puts a TMP102 at address 0x48 on the S3's I2C0, and every further
`--device` adds another part. The spec is `BUS:ADDR:MODEL`, with bus 0 or 1, an address
from 0x08 to 0x77, and a model from esp32sim's catalog: thermometers, pressure sensors,
humidity sensors, IMUs, magnetometers, a thermal camera, a color sensor, a keyboard and
an OLED among them. The devices behave as their datasheets say, closely enough that
unmodified Arduino libraries from Adafruit and SparkFun run against them.

Plan:
- The models this book uses and their addresses: `tmp102` (0x48–0x4B), `aht20` (0x38),
  `bmp280` (0x76 or 0x77), `ina226` (0x40–0x4F), and later `tcs34725` (0x29), `amg8833`
  (0x68 or 0x69), `bmi270`, `bmm150`, `cardkb2` (0x5F), `sh1106` (0x3C or 0x3D).
- `--imu-motion 1` plays a shared 30 s script (tilt, flip, shake) on guest time into the
  IMUs and magnetometers on the board; deterministic, whatever the driver's polling rate.
- `--debug i2c` to see each transaction; a NACK for a device not wired.
- How the bus number maps to esp-hal's `I2C0` and `I2C1`, and whether the pins matter to
  the model (check: the devices attach to the controller, so any pins routed through the
  GPIO matrix should work).

## On the S31: the Mosaico's sensors

Plan:
- The Mosaico's I2C0 on SDA 56 and SCL 3 carries the CST9220 touch controller (0x5A), the
  BMI270 IMU (0x69), two BMM150 magnetometers (0x11, 0x12), the BQ27220 fuel gauge
  (0x55) and the ES8311 codec (0x19), per esp32sim's `docs/boards.md`.
- The example reads the BMI270, both BMM150 (heading, with `--imu-motion 1` turning the
  board and the Earth-like field with it) and the BQ27220's synthetic battery.
- **S31:** the `custom` board is S3-only, so on the S31 only the Mosaico's devices exist.
  Whether esp-hal 1.2.3's I²C master runs against the S31's I²C model is Trial T2.
  ESP-IDF's driver already does (the `mosaico-demo` compass reads the BMM150).

## The examples

Plan:
- `ch09_tmp102` (S3, `--board custom --device 0:0x48:tmp102`): the driver of this
  chapter, reading, configuring thresholds, and shutting down.
- `ch09_env_sensors` (S3): AHT20, BMP280 and INA226 on one bus, feeding Chapter 6's
  pipeline in place of the simulated sensor.
- `ch09_mosaico_sensors` (S31, `--board mosaico --imu-motion 1`): BMI270, BMM150 and
  BQ27220 (per T2).

## The Lab Monitor

Plan: the Lab Monitor's sensor drivers start here (`lab-drivers` later collects them):
temperature and humidity, pressure, the bench supply's current and voltage, and on the
Mosaico tilt and heading.

## On a board

Plan: pull-ups (most breakouts have them), wire length and speed, a logic analyzer for a
bus that hangs, and addresses set by strapping pins. A sensor's real noise and
self-heating, which the emulator's models do not have.

> [!IMPORTANT]
> **Open questions.** T2: esp-hal 1.2.3's I²C master on the emulated S31 against the
> Mosaico's devices (does the RESP_REC fix of #282 cover the S31's controller?), and
> which flash size `--board mosaico` needs with `fw.py`'s `--flash-mb 4`. Choose and pin
> driver crates for the AHT20, BMP280, INA226, BMI270, BMM150 and BQ27220, or decide to
> write some. Check whether the `custom` board's I²C devices depend on the pins the
> firmware routes. Decide async-only or async and blocking for the TMP102 driver. Check
> the TMP102's register details against SBOS397 when writing, not from memory. Whether a
> script can change a model's readings from the CLI (it appears not; the library can).
