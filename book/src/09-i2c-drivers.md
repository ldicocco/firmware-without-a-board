# I²C and Sensor Drivers

Most sensors you connect to a microcontroller speak I²C. It needs two wires, a clock and
a data line, shared by every device on the bus, and each device answers to its own 7-bit
address. A thermometer, a pressure sensor, a current monitor and an IMU can all sit on
the same two pins. That economy has a price. The protocol is slow, one misbehaving
device can hold the whole bus, and every device has its own register map that you learn
from its datasheet.

A driver is the code that turns that register map into a Rust API. You call
`temperature()` instead of "write 0x00, read two bytes, shift right by four, multiply by
0.0625". In this chapter you write one from a datasheet, for Texas Instruments' TMP102,
the way the Rust embedded ecosystem expects:

- generic over the `I2c` trait of `embedded-hal-async`
- registers and settings as types
- an error type that implements `Display` and `core::error::Error`

Because it is generic, the same driver runs on the S3, on the S31, on a bus shared with
other sensors and against a mock on the host (Chapter 10).

For the other sensors you use crates from crates.io, as you would in practice, and the
chapter shows how to choose them. One candidate looked right and failed on one of the
book's two toolchains. Then four drivers share one bus, each in its own task. On the
S31 the chapter reads the ESP-Mosaico's own sensors: a fuel gauge through a crate, and
an accelerometer and a magnetometer through two small drivers of the chapter's own.

None of this needs hardware. esp32sim's `custom` board lets you wire any of nearly
fifty modeled I²C parts onto an S3 from the command line, and the Mosaico's sensors are
part of its board model.

**In this chapter you will learn:**

- how I²C works: addresses, ACK and NACK, reads, writes and the repeated start
- how to use esp-hal's I²C master, blocking and async, and the `embedded-hal` traits it
  implements
- how to write a driver from a datasheet: registers as types, conversions, an error type
  that works with `?`, and an async API generic over the bus
- how to choose driver crates, and what to check before you depend on one
- how to put several drivers on one bus
- how to wire devices onto esp32sim's `custom` board, and move the Mosaico with
  `--imu-motion`

## The I²C protocol

An I²C bus has two lines, SDA for data and SCL for the clock. Neither is ever driven
high. Every device, the controller included, can only pull a line low or let it go, and
a pull-up resistor (a few kΩ, often on the sensor's breakout board) brings a released
line back up. That is what lets any device on the bus answer, and it is also why a bus
without pull-ups does not work at all.

The controller (the ESP32, here) drives the clock and starts every exchange. A
transaction looks like this:

1. **Start.** The controller pulls SDA low while SCL is high. Every device starts
   listening.
2. **Address.** The controller clocks out eight bits: the 7-bit address and one bit for
   the direction, 0 to write and 1 to read. For the TMP102 at 0x48, that byte is 0x90
   to write and 0x91 to read.
3. **Acknowledge.** On a ninth clock the controller releases SDA. The device with that
   address pulls it low: an ACK. If no device does, the line stays high: a NACK, and the
   controller knows nobody is there.
4. **Data.** Bytes follow, eight bits each, and the receiver acknowledges each one. When
   the controller reads, it is the receiver: it ACKs every byte after which it wants
   more and NACKs the last one, which tells the device to stop sending.
5. **Stop.** The controller lets SDA rise while SCL is high, and the bus is free.

Data changes only while SCL is low. A change of SDA while SCL is high is a start or a
stop, which is how every device can tell the framing from the data.

Seven bits make 128 addresses, but 0x00 to 0x07 and 0x78 to 0x7F are reserved by the
specification, which leaves 0x08 to 0x77 for devices. A part's address is fixed by its
manufacturer, sometimes with one or two pins that select among a few: the TMP102 has
four addresses, chosen by what its ADD0 pin is wired to.

### Registers and the repeated start

Most sensors present their state as registers, and an exchange with them has two
halves: tell the device which register you mean, then read it. The TMP102 keeps a
*pointer register* for this. You write one byte, the pointer, and every read after that
starts at the register it names. Reading the temperature is therefore a write of 0x00
followed by a read of two bytes.

The two halves could be two transactions, with a stop between them. Most drivers join
them with a *repeated start* instead. After the pointer byte the controller sends a
second start without a stop, then the address with the read bit. The bus is never free
between the halves, so no other controller or task can slip in and move the pointer.
In `embedded-hal` this is `write_read`, the method a register-based driver uses most.
Here is a temperature read at the level of bytes:

| Who | Bytes | Meaning |
| --- | --- | --- |
| controller | start, 0x90 | address 0x48, write |
| TMP102 | ACK | here |
| controller | 0x00 | the pointer: the temperature register |
| TMP102 | ACK | |
| controller | repeated start, 0x91 | address 0x48, read |
| TMP102 | ACK, 0x19 | the temperature's high byte |
| controller | ACK | more, please |
| TMP102 | 0x00 | the low byte |
| controller | NACK, stop | enough; the bus is free |

### Speed, stretching and a stuck bus

The common speeds are 100 kHz (standard mode) and 400 kHz (fast mode). Each byte takes
nine clocks, so at 400 kHz the read above, five bytes with its two starts, takes about
0.12 ms; at 100 kHz, about half a millisecond. That is slow next to SPI (Chapter 11),
but a sensor read a few times a second does not notice.

A device that needs more time can hold SCL low after a byte. This is *clock stretching*,
and the controller waits until the device lets go. A device that never lets go of SDA,
typically because the controller was reset in the middle of a read and the device is
still waiting to send the rest of a byte, leaves the bus *stuck*: every transaction
fails until the device is clocked out of its state or powered off. You will meet that
one on a board, not in the emulator.

## esp-hal's I²C master

esp-hal's driver is `esp_hal::i2c::master::I2c`. You make it from a peripheral and a
configuration, attach two pins, and choose blocking or async:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_tmp102.rs:bus}}
```

`Config::default()` runs at 100 kHz. `with_frequency` changes that, and `I2c::new`
returns a `Result` because a configuration can be wrong:
`ConfigError::FrequencyOutOfRange` for a frequency the controller cannot produce,
`TimeoutTooLong` for a bus timeout it cannot count. The pins go through the GPIO matrix,
so any pin that can be an output works for either line. Given a pin singleton such as
`peripherals.GPIO8`, esp-hal makes it an open-drain output with its input enabled, which
is what an I²C line is, and turns on the chip's internal pull-up. That pull-up is weak,
tens of kΩ, enough for a short bus at a low speed and no substitute for the resistors on
a breakout. To configure a pin differently, pass a `Flex` pin you have configured
yourself, and esp-hal leaves it as it is.

The driver starts in blocking mode, with `write`, `read`, `write_read` and
`transaction`. `into_async()` adds the async versions, `write_async`, `read_async`,
`write_read_async` and `transaction_async`, which wait for the controller's interrupt
instead of spinning. In both modes `I2c` implements the `I2c` trait of `embedded-hal`
1.0, and in async mode also the one of `embedded-hal-async` 1.0. Those traits are why
driver crates work with esp-hal without knowing it exists. A driver asks for "something
that implements `embedded_hal_async::i2c::I2c`", and esp-hal's `I2c<'_, Async>` is one
such thing, `embassy-embedded-hal`'s shared-bus device is another, and a mock is a
third.

When a transaction fails, esp-hal returns its own `Error` enum. The variants you will
meet are `AcknowledgeCheckFailed`, with a reason (`Address`, `Data` or `Unknown`),
`Timeout` and `ArbitrationLost`. Through the trait, every HAL's error also has a
`kind()` that maps it to `embedded-hal`'s `ErrorKind`, the same on every chip, and
`ErrorKind` implements `Display`. The driver below uses that to print bus errors without
knowing whose bus it is on.

> [!NOTE]
> **Changed in esp-hal 1.x:** Older code passes the pins, a frequency and the clocks to
> `I2C::new(peripheral, sda, scl, 100.kHz(), &clocks)`. In 1.x the type is spelled
> `I2c`, `new` takes a `Config` and can fail, and the pins are attached with
> `with_sda` and `with_scl`. Appendix C has the table.

> [!NOTE]
> **Emulator:** esp32sim's I²C controllers report an acknowledged transfer the way
> silicon does since its pull request #282 (October 2026). Before that, every esp-hal
> write failed with an acknowledge error. Trial T2 confirmed that the fix covers the
> S31's controller too. `--debug i2c` prints every start, byte written and byte read,
> which is the first thing to turn on when a driver and a device disagree.

## Writing a driver from a datasheet: the TMP102

Open the TMP102's datasheet (TI's SBOS397) at its register map. The pointer register
selects one of four registers: the temperature, a configuration, and a low and a high
limit for the alert output. Every register is two bytes, most significant first. The
temperature is a 12-bit two's-complement number, left-justified, in steps of 0.0625 °C.
In *extended mode* it is 13 bits, for temperatures above 128 °C, and bit 0 of the
register says which format you are looking at.

Everything the driver does follows from that page. The work is to make the page hard to
misuse: a register is an enum, not a `u8`; the configuration is a struct with named
fields; a reading is a type, not a raw `i16`. The driver lives in its own crate,
`ch09-tmp102`, which depends on nothing but `embedded-hal-async`:

```toml
{{#include ../../code/firmware/ch09-tmp102/Cargo.toml}}
```

No chip features and no esp-hal: the crate builds for both chips and for the host, and
its tests run with `cargo +stable test -p ch09-tmp102`.

### Addresses and registers as types

The TMP102 answers at one of four addresses. An enum named after the wiring makes the
other 124 impossible to construct, and `From` turns it into the byte the bus needs:

```rust
{{#include ../../code/firmware/ch09-tmp102/src/lib.rs:address}}
```

The registers get the same treatment, without `pub`: only the driver selects registers.

```rust
{{#include ../../code/firmware/ch09-tmp102/src/lib.rs:register}}
```

A `match` in a `From` impl, rather than `#[repr(u8)]` and `as u8`, keeps the numbers
next to their names and makes the conversion a trait any generic code can use.

### A temperature type

The datasheet's unit is a sixteenth of a degree, so the type stores exactly that. It
converts to `f32` for whoever wants floating point, and prints exactly, without
rounding:

```rust
{{#include ../../code/firmware/ch09-tmp102/src/lib.rs:temperature}}
```

`decode` is the datasheet's format in two lines. The register is reinterpreted as
signed (`u16::cast_signed`, which says what it does, where `as i16` would say nothing),
and shifted right by four or by three. A right shift of a signed integer is
arithmetic: the sign bit is copied in from the left, so 0xE700, which is -25 °C,
becomes -400 sixteenths and not a large positive number. `encode` goes the other way
for the limits and returns an `Option`: a limit the current format cannot hold is not
encoded at all.

`from_celsius` is a `const fn`, so that programs can write limits as constants. That
forces one `as`, because `i16::from` cannot be called in a `const fn` yet; the comment
says why the cast is safe.

### The configuration as a struct

The configuration register packs nine fields into sixteen bits:

| Bits | Field | Meaning |
| --- | --- | --- |
| 15 | OS | one-shot: start a conversion in shutdown; reads 1 when it is done |
| 14–13 | R1, R0 | resolution, read-only, always 11 (12 bits) |
| 12–11 | F1, F0 | fault queue: 1, 2, 4 or 6 conversions in a row before the alert changes |
| 10 | POL | polarity of the ALERT pin |
| 9 | TM | comparator or interrupt mode |
| 8 | SD | shutdown |
| 7–6 | CR1, CR0 | conversion rate: 0.25, 1, 4 or 8 Hz |
| 5 | AL | alert, read-only |
| 4 | EM | extended mode |

In Rust it becomes a struct with a field for each of them but the fixed resolution, an
enum for every field that is not a plain flag, and a conversion each way between the
struct and the register's `u16`:

```rust
{{#include ../../code/firmware/ch09-tmp102/src/lib.rs:configuration}}
```

Every bit pattern is a valid configuration, since each two-bit field has four meanings
and each enum four variants, so decoding is `From<u16>` and cannot fail. A register
with gaps in its values would get `TryFrom` and an error instead. On the way back, the
two-bit enums have a `From` of their own, a `match` like the registers', so encoding
needs no `as`. It writes the read-only bits as they would read back, so a round trip
changes nothing, which one of the tests checks.

The AL bit needs a second look. It does not say "alert": it reads as the inverse of POL
while the alert is active. With the default POL of 0, AL reads 1 normally and 0 during
an alert. The struct hides that and offers `alert: bool`, computed as `bit(5) ==
bit(10)`. This is the kind of detail a driver exists for: the datasheet explains it
once, in a sentence, and every caller of a raw register would have to get it right.

`Default` decodes 0x60A0, the value the datasheet gives for power-up: continuous
conversions at 4 Hz in comparator mode, with no alert.

### An error type that works with `?`

```rust
{{#include ../../code/firmware/ch09-tmp102/src/lib.rs:error}}
```

The bus's error type is a parameter, `E`, because the driver does not know whose bus it
is on: esp-hal's `Error` on a bus of its own, `I2cDeviceError<Error>` on a shared one,
something else on the host. `Display` and `core::error::Error` require
`E: embedded_hal_async::i2c::Error`, the trait every bus error implements, and use its
`kind()`. The `From` impl lets `?` wrap a bus error in `Error::Bus`, so the driver's
methods never write `map_err`.

You might expect `impl<E> From<E> for Error<E>` to collide with the standard library's
`impl<T> From<T> for T`. It does not: they would overlap only if `E` were `Error<E>`,
and no type is its own parameter, so the compiler accepts it. The `embedded-aht20` crate
used below does the same.

### The driver

The driver owns its bus, remembers its address and the format of its limits, and has
two private helpers that are the only code touching the bus:

```rust
{{#include ../../code/firmware/ch09-tmp102/src/lib.rs:driver}}
```

`I2C: I2c` is the whole contract. Any type that implements the async trait can be the
bus. `release` ends the driver and hands the bus back, the usual way for a driver that
owns its bus to let go of it.

The public API is a handful of async methods:

```rust
{{#include ../../code/firmware/ch09-tmp102/src/lib.rs:api}}
```

Three details are worth reading twice:

- `limits` needs to know the format, because the limit registers have no format bit of
  their own. The driver remembers what it last wrote or read in `extended`.
- `set_limits` encodes both limits before it writes either. A high limit out of range
  must not leave a new low limit behind with the old high one.
- `one_shot` writes the configuration twice. The datasheet starts a one-shot conversion
  with OS only in shutdown, so the driver shuts down first and sets OS second. Then it
  waits the longest conversion time the datasheet gives, 35 ms (26 ms is typical), and
  checks OS. The delay is a parameter of type `DelayNs` from `embedded-hal-async`, which
  `embassy_time::Delay` implements. While it waits, other tasks and other drivers on
  the bus run.

The driver is async only. Several crates on crates.io keep a blocking and an async API
in one source with the `maybe-async-cfg` crate, `embedded-aht20` and `ina226` among
them. Every program in this book is async, so the book's own drivers do not pay for that
macro machinery.

### Tests on the host

The conversions are pure functions of bytes, so they can be tested without a bus:

```rust
{{#include ../../code/firmware/ch09-tmp102/src/lib.rs:tests}}
```

The values come from the datasheet's own examples: 0x1900 is 25 °C, 0xE700 is -25 °C,
and 150 °C needs the 13-bit format. The crate is `no_std`, except under `cfg(test)`,
where the tests use `format!` from the standard library. Chapter 10 adds the other half,
the driver's methods against a mock bus that expects exact bytes, and
`tools/run_examples.py --tests` runs these tests with every chip-independent crate's.

## `ch09_tmp102`: the driver against the model

The first program reads the configuration and four temperatures, sets two pairs of
limits, switches to the extended format, converts once in shutdown, and finally points
a second driver at an address where nothing answers. It needs a TMP102 at 0x48 on
I2C0, which the `custom` board provides:

```sh
tools/fw.py s3 run -p ch09-i2c-drivers --bin ch09_tmp102 -- --board custom \
    --device 0:0x48:tmp102 --max-seconds 5
```

The start of the program, after the bus you saw above:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_tmp102.rs:read}}
```

```text
{{#include ../../code/firmware/ch09-i2c-drivers/golden/ch09_tmp102-s3.txt:1:6}}
```

(Emulated, esp32sim 0.5.0, as every run in this chapter.) The configuration is the
power-up default, field by field, through the derived `Debug`. The temperature is 25 °C
because that is what esp32sim's TMP102 model measures until someone changes it. The
model has a setter for that, but no command-line flag, and Chapter 10's tests use it
through the emulator's library.

### The alert

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_tmp102.rs:alert}}
```

```text
{{#include ../../code/firmware/ch09-i2c-drivers/golden/ch09_tmp102-s3.txt:7:8}}
```

With a high limit of 24 °C, the 25 °C the sensor measures is over it, and the alert
starts. With limits of 26 and 30 °C, the temperature is below the low limit, and in
comparator mode that ends the alert. On a board the ALERT pin would follow, low while
active with the default polarity, and a task could wait for it with Chapter 5's
`wait_for_falling_edge()`. Here the program reads the AL bit through the driver's
`alert` field.

### The extended format and `?`

The 12-bit format ends at 127.9375 °C. A high limit of 200 °C does not fit it, and
the driver says so before it touches the bus. In the extended format it fits. The
switch takes three steps that can each fail, so the program puts them in a function
that returns the driver's `Result` and lets `?` do the plumbing:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_tmp102.rs:extended_limits}}
```

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_tmp102.rs:extended}}
```

```text
{{#include ../../code/firmware/ch09-i2c-drivers/golden/ch09_tmp102-s3.txt:9:10}}
```

The first line is the `Display` of `Error::OutOfRange`. The function is generic over
`I2C: I2c` like the driver, and its error type, `Error<I2C::Error>`, is the driver's.
`Configuration { extended: true, ..config }` changes one field and keeps the rest of
what the device reported.

### One-shot, and a device that is not there

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_tmp102.rs:one_shot}}
```

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_tmp102.rs:missing}}
```

```text
{{#include ../../code/firmware/ch09-i2c-drivers/golden/ch09_tmp102-s3.txt:11:14}}
```

After the one-shot the TMP102 stays in shutdown, and OS reads 1: the conversion is done.
A TMP102 that reads rarely this way draws at most 1 µA between conversions, against
about 10 µA converting four times a second, which matters on a battery (Chapter 23).

The last two lines are the same error printed two ways. `Display` gives the portable
`ErrorKind`, worded by `embedded-hal`; `Debug` shows esp-hal's own variant inside the
driver's. Nothing at 0x49 pulled SDA low after the address byte, so esp-hal reports
`AcknowledgeCheckFailed(Address)`, and the driver wraps it in `Bus`. The emulator's
trace shows the same thing from the other side. Run the program again with
`--debug i2c`, and every exchange appears; the temperature read is the transaction of
the table above:

```text
[i2c] start addr 0x48 read=false
[i2c]   write 0x00
[i2c] start addr 0x48 read=true
[i2c]   read  0x19
[i2c]   read  0x00
temperature: 25.0000 °C
```

The trace ends with `start addr 0x49 read=false` and nothing after it: the address
byte, unanswered.

## Driver crates for the others

For the AHT20, the BMP280 and the INA226 you do not write drivers; you choose them.
crates.io has several for each, and they differ in ways that matter. What to check,
in order:

1. **`embedded-hal` 1.0.** Many crates still implement 0.2's traits, which esp-hal 1.x
   no longer provides (Appendix C). The crate's `Cargo.toml` says which.
2. **Async.** A blocking driver works in an async program but stops the executor for
   the whole transaction and for every wait in it, 80 ms for an AHT20 measurement.
   Look for an `async` feature, or for `embedded-hal-async` among the dependencies.
3. **Stable Rust, on every toolchain you use.** Read the crate's `lib.rs` for
   `#![feature(...)]`, including under `cfg_attr`.
4. **`no_std` without an allocator**, unless you want one (Chapter 8).
5. **The license.** MIT or Apache-2.0 is the norm. A copyleft license such as the AGPL
   applies to your firmware once you link the crate.
6. **The code.** A driver is usually a few hundred lines. Read the parts that convert
   values and the parts that wait, and compare them with the datasheet.

The book's choices, pinned in the workspace:

```toml
{{#include ../../code/firmware/ch09-i2c-drivers/Cargo.toml:driver_deps}}
```

- `embedded-aht20` 0.3.1, with its `async` feature: it checks the sensor's calibration
  bit at start-up, which Chapter 6's preview skipped, and the CRC of every measurement.
- `edrv-bme280` 0.1.1, for the BMP280 (the BME280 without humidity): async on stable
  Rust, integer compensation, and a forced conversion that it waits for before reading.
- `ina226` 0.3.0, with its `async` feature, for the bench supply's voltage and current.
- `bq27220-async` 0.1.0, for the Mosaico's fuel gauge, later in this chapter. Only
  the S31's program uses it, so it is optional and the crate's `s31` feature turns it
  on.

The first choice for the BMP280 was the `bme280` crate, 0.5.1, the most downloaded. Its
`async` feature turns on `type_alias_impl_trait` and `impl_trait_in_assoc_type`, two
unstable language features. Espressif's toolchain for the S3, `esp-1.100`, accepts
unstable features (it has to, for `-Zbuild-std`), so the crate built and ran there. The
S31's stable Rust refused it:

```text
error[E0554]: `#![feature]` may not be used on the stable release channel
```

Check 3 exists because of that. Another candidate, `aht20-async`, is licensed under the
AGPL, which check 5 rules out.

### Every crate has its own conventions

The crates agree on `embedded-hal-async` and on little else:

| Crate | Values | Errors | Calibration |
| --- | --- | --- | --- |
| `ch09-tmp102` | sixteenths of a degree, as an integer type | `Display` and `Error` | none |
| `embedded-aht20` | `f32` in wrapper types from `weather-utils` | `Debug` only | checked in `new` |
| `edrv-bme280` | hundredths of a degree and of a pascal, as integers, with `f32` getters | `Debug` only | read in `init` |
| `ina226` | `f64`, and `Option` for current and power | the bus's error, unwrapped | `callibrate` (sic), or no current |

None of this is wrong, but it means that the code around the drivers translates. The
error types without `Display` are printed with `{:?}` in this chapter; Exercise 4 gives
the program an error type of its own. A project that uses many sensors usually ends up
with a small trait of its own, such as "a thermometer gives a `Temperature`", and an
adapter per crate. The Lab Monitor has a fixed set of five sensors, so it gathers their
drivers into one struct instead, with a field per sensor: Chapter 24's sensor board,
which Chapter 25 builds on.

## One bus, several drivers

Chapter 6 previewed this: the bus in an async `Mutex`, and one
`embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice` per driver, which locks the
mutex for each transaction. `I2cDevice` implements the `I2c` trait, so every driver in
this chapter takes one as its bus without knowing that the bus is shared.

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_env_sensors.rs:share}}
```

Each sensor has a task. The AHT20's:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_env_sensors.rs:hygrometer}}
```

The BMP280's and the INA226's follow the same pattern:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_env_sensors.rs:barometer}}
```

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_env_sensors.rs:power_monitor}}
```

The INA226 measures current as a voltage across a shunt resistor, here 0.1 Ω. Its
current register only makes sense after the program writes a calibration value derived
from the shunt and from the largest current expected, which is what `callibrate` does;
until then, the crate returns `None` for the current. Wire four sensors and run it:

```sh
tools/fw.py s3 run -p ch09-i2c-drivers --bin ch09_env_sensors -- --board custom \
    --device 0:0x48:tmp102 --device 0:0x38:aht20 --device 0:0x76:bmp280 \
    --device 0:0x40:ina226 --max-seconds 5
```

```text
{{#include ../../code/firmware/ch09-i2c-drivers/golden/ch09_env_sensors-s3.txt}}
```

The times show the bus being shared, not held. All four tasks wake at 500 ms. The TMP102
and the INA226 need one or two transactions each and report at once. The BMP280 starts
a conversion, waits about 10 ms for it and reports at 511 ms. The AHT20 starts its
measurement, waits the 80 ms its datasheet asks for, and reports at 581 ms. During those
waits the drivers hold no lock, because `I2cDevice` locks the mutex for one transaction
and releases it when the transaction ends. A driver that kept the bus for a whole
measurement would have delayed everyone else by 80 ms.

### One task per sensor, or one for all

`ch09_env_sensors` gives each sensor a task, which keeps each sensor's timing and errors
to itself: a sensor that fails ends its own task, and the others go on. The cost is one
task pool each (Chapter 8): from 544 to 624 bytes per task in this program on the S3,
mostly the driver and the futures of its transactions.

The alternative is one task that reads all sensors in turn, which the Mosaico program
below uses. It costs one pool, reads the sensors in a fixed order, and makes a
consistent snapshot easy, at the price of one slow sensor delaying the rest. For
sensors read at the same rate and shown together, one task is simpler. For sensors with
different rates or different failure modes, a task each is.

### Addresses that collide

Two devices on one bus must not share an address. The parts with address pins give you
a choice: the INA226 has two, and sixteen addresses from 0x40 to 0x4F. Parts without
them do not: the SHT21 and HTU21D humidity sensors answer only at 0x40, so a Lab Monitor
with an SHT21 must strap its INA226 elsewhere. When two parts cannot be separated, the
answer is a second bus (the S3 and the S31 have two I²C controllers) or an I²C
multiplexer. esp32sim refuses the conflict at the command line:

```text
--device: another device already answers on bus 0 at address 0x48
```

## Wiring devices in the emulator

On a bench you would solder headers and run jumper wires. On esp32sim's `custom`
board you name the devices on the command line: `--board custom --device 0:0x48:tmp102`
puts a TMP102 at 0x48 on the S3's first I²C controller, and every further `--device`
adds another part. The spec is `BUS:ADDR:MODEL`:

- `BUS` is 0 or 1, esp-hal's `I2C0` or `I2C1`.
- `ADDR` is an address from 0x08 to 0x77.
- `MODEL` is a part from esp32sim's catalog: thermometers, pressure sensors, humidity
  sensors, IMUs, magnetometers, a thermal camera, a color sensor, a keyboard and an OLED
  among them.

The models behave as their datasheets say, closely enough that unmodified Arduino
libraries from Adafruit and SparkFun run against them. Appendix E lists them with their
addresses.

The devices attach to the controller, not to pins. `ch09_tmp102` with SDA and SCL moved
to GPIO 1 and 2 reads the same TMP102, because the model sees the controller's
transactions, whatever pins the GPIO matrix routes them to. A device on bus 1 is not on
`I2C0`, and a program that addresses it there gets a NACK, as it does for a device not
wired at all.

The models measure fixed values, chosen to look like a lab bench: 25 °C on every
thermometer, 50 % relative humidity on the AHT20, 1006.53 hPa on the BMP280, and on the
INA226 a 5 V bus and 10 mV across the shunt (100 mA through 0.1 Ω). They are constant
because nothing outside the program changes them. The emulator's library can, as
Chapter 10's tests do. The motion sensors are the exception: `--imu-motion 1` plays a
30-second script of handling (rest, a swing and a lean, three shakes, a flip and back)
into every IMU and magnetometer on the board, and on the `custom` board it makes the
AHT20's readings drift too. It runs on guest time, so it gives the same samples at
every polling rate and on every computer.

The `custom` board is an S3 board. On the S31, the devices are the ones on the
Mosaico's board model.

## On the S31: the Mosaico's sensors

The ESP-Mosaico has one I²C bus, I2C0, on GPIO 56 (SDA) and GPIO 3 (SCL), shared by
everything on it. The S31 program starts by asking who is there. A one-byte read of
every address is a harmless way to scan, since a device that is not there simply NACKs:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_mosaico_sensors.rs:scan}}
```

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_mosaico_sensors.rs:bus}}
```

```sh
tools/fw.py s31 run -p ch09-i2c-drivers --bin ch09_mosaico_sensors -- --board mosaico \
    --imu-motion 1 --max-seconds 30
```

```text
{{#include ../../code/firmware/ch09-i2c-drivers/golden/ch09_mosaico_sensors-s31.txt:1:3}}
```

Six devices: two BMM150 magnetometers at 0x11 and 0x12, the ES8311 audio codec at
0x19, the BQ27220 fuel gauge at 0x55, the CST9220 touch controller at 0x5A (Chapter 15)
and the BMI270 IMU at 0x69. A scan is a fine first program on any new board, as long as
nothing on the bus misreads a one-byte read as a command. Some parts do, which is why
tools such as Linux's `i2cdetect` offer both reads and zero-length writes.

> [!NOTE]
> **S31:** This program grew out of Trial T2's I²C part. esp-hal 1.3.0's I²C master
> works on the emulated S31 exactly as on the S3, including the acknowledge error for a
> missing device. The same trial reads the S31's random number generator, whose emulated
> words change from call to call but repeat from run to run, which Chapter 19 takes up.

### The fuel gauge, through a crate

The BQ27220 measures a battery's voltage, current and temperature and estimates its
charge. `bq27220-async` reads all of its standard registers in one 56-byte transaction,
so the values come from one snapshot and the bus is taken once:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_mosaico_sensors.rs:gauge}}
```

The emulator's battery is synthetic: 3.9 V, 80 %, at rest. The crate's documentation
adds one thing a board will hold you to: the gauge's reference manual asks hosts not to
read it more than twice a second.

### Two small drivers

There is no async crate for the BMI270 (the `bmi2` crate is blocking) and none at all
for the BMM150, so the chapter's crate, `ch09-i2c-drivers`, has a small driver for each
in its library. They follow the TMP102's pattern: generic over `I2c`, an error type with
`Display` and `From`, registers named after the datasheet. Each does one job only.

The BMI270 driver checks the chip ID (0x24), turns the advanced power saving off,
switches the accelerometer on, and reads the range to know how many counts make a g.
Bosch's full initialization also uploads an 8 KiB configuration file into the sensor
for its built-in features (step counting, gesture detection). The driver skips it,
because it reads raw accelerations only. esp32sim's model gives raw data without the
file. On a board, check that yours does too, or follow Bosch's sequence.

The BMM150 has more to teach. Its raw readings are not microtesla. Every part is
calibrated at the factory, the calibration (*trim*) values sit in registers 0x5D to
0x71, and Bosch's driver combines them with a resistance it measures alongside the field
(RHALL) in a few lines of floating-point arithmetic. A Rust driver for it is a port of
that arithmetic. The trims come in one 21-byte read and become a struct through `From`:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bmm150.rs:trim}}
```

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bmm150.rs:field}}
```

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bmm150.rs:compensate}}
```

The raw values are 13, 13, 15 and 14 bits wide, each in the top bits of a little-endian
pair. The same trick as the TMP102's, a shift of the signed value, extracts them with
their signs. `u8::cast_signed` turns the trim bytes that are signed into `i8` without
an `as`. Each compensation returns `None` for the value Bosch reserves for an overflow,
and `ok_or` turns that into the driver's error. The formulas themselves are Bosch's,
step for step, which is the right way to port a vendor's calibration: rename nothing
inside them, and compare with the original line by line.

### Following the motion

One task reads both sensors in turn every 1.5 s, through the script's swing, its first
shake at 10 s and its flip from 13 s:

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_mosaico_sensors.rs:motion}}
```

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_mosaico_sensors.rs:sensors}}
```

```text
{{#include ../../code/firmware/ch09-i2c-drivers/golden/ch09_mosaico_sensors-s31.txt:4:}}
```

The components change as the board turns; the lengths do not. Gravity is 1 g however
the board is held, except at 10.5 s, in the middle of the first shake, when the
accelerometer also feels the hand. The Earth-like field the emulator sets, (20, 0, -40)
µT, has a length of 44.7 µT, and the compensated readings stay within 0.3 µT of 45.0
whatever the attitude. That the magnitude holds still while every component moves is a
better check of the compensation than any single value: a wrong trim would stretch one
axis, and the length would wobble as the board turned. The x component reads 20.2
rather than 20.0 because one count of the BMM150 is about 0.3 µT, and the model rounds
the raw value away from zero.

On stable Rust, `f32::sqrt` and the other math functions come from the standard library,
not from `core`, so a `no_std` program needs them from a crate. The program takes
`sqrtf` from `libm`, a pure-Rust port of the C math library. The first version used the
`micromath` crate, which was already in the build as a dependency of `weather-utils`.
Its `sqrt` is a fast approximation, and it printed |B| as 47.7 µT, 6 % off, for a field
whose length the program was meant to check. For a check that compares readings, use
exact arithmetic.

## The Lab Monitor

The Lab Monitor's sensors start here: temperature and humidity from the AHT20, pressure
from the BMP280, the bench supply's voltage and current from the INA226, and the TMP102
on the probe. On the Mosaico, tilt and heading come from the BMI270 and the BMM150.

Chapter 6's pipeline began with a simulated sensor. `ch09_env_sensors` shows the step
that replaces it: its thermometer task turns the driver's reading into the pipeline's
`Temperature` and `Reading`.

```rust
{{#include ../../code/firmware/ch09-i2c-drivers/src/bin/ch09_env_sensors.rs:to_pipeline}}
```

Chapter 6's `sampler` changes in two lines. It takes a `Tmp102<Device>` instead of a
`SimulatedSensor`, and its `value: sensor.read(at_ms)` becomes a `match` on
`tmp102.temperature().await`, which sends the converted value and logs an error. The
filter, the checker and the reporter do not change, which was the point of building the
pipeline from tasks and messages. The conversion from sixteenths to hundredths rounds
toward zero, so 25.0625 °C becomes 25.06 °C. The pipeline's alarms work in hundredths
anyway.

## On a board

For the S3 programs, you need breakouts for the TMP102, AHT20, BMP280 and INA226. Wire
SDA to GPIO 8 and SCL to GPIO 9, power every breakout from 3.3 V, and connect the
grounds. Check three things before you suspect the code:

- **Pull-ups.** Most breakouts carry 10 kΩ or 4.7 kΩ resistors to 3.3 V on both lines.
  Four breakouts in parallel make about 2.5 kΩ (with 10 kΩ each), which is still fine.
  Bare sensors without resistors leave only the ESP32's weak internal pull-ups, and a
  bus that works at 100 kHz on a short cable and fails at 400 kHz is the usual
  symptom.
- **Addresses.** Breakouts often strap their address pins to a default that differs from
  the part's datasheet example. The scan from the Mosaico program, with the pins
  changed, finds them.
- **Wire length and speed.** Long jumpers add capacitance, and the edges get slow. If
  transactions fail at 400 kHz and not at 100 kHz, the wires are too long or the
  pull-ups too weak.

Real sensors give real readings. Each sensor disagrees with the others by a few tenths
of a degree, and they drift as the board warms up: the TMP102's resolution is
0.0625 °C, but its accuracy is closer to half a degree. Humidity sensors warm
themselves a little when they measure often, so read the AHT20 every few seconds, not
every few milliseconds. The INA226's current depends on your shunt's real resistance,
so measure it, or calibrate against a multimeter. None of this exists in the models.

When a bus hangs, a logic analyzer on SDA and SCL decodes the transactions in a few
minutes, and is the cheapest instrument that pays for itself in embedded work. A stuck
SDA after a reset is the usual culprit. Power-cycle the sensors, or clock SCL nine times
before the first transaction.

On a Mosaico, `ch09_mosaico_sensors` runs as it is. Turn the board over in your hand
instead of trusting the script, and watch |a| and |B|: if |B| changes as you turn the
board, a magnet or a ferrous screw nearby is adding a field of its own. That is
*hard-iron* distortion, which a real compass calibrates out.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no
> breakouts wired, every sensor failed the way this section describes for one that does
> not answer. `ch09_tmp102` stopped at its first transaction with a panic, "no TMP102 at
> 0x48: I²C bus: The device did not acknowledge its address", and `ch09_env_sensors`
> reported an acknowledge error for each of its four sensors and finished. The readings,
> the pull-ups and the bus speed wait for the breakouts.

## Common pitfalls

- **A register as a bare `u8`.** Name it. An enum costs nothing at run time and makes a
  wrong register a compile error.
- **Losing the sign.** A 12-bit two's-complement value shifted as a `u16` turns -25 °C
  into 4071 °C. Make the value signed first, then shift.
- **A blocking driver in an async program.** It works and stalls everything else for
  the duration of its waits. Check for an `async` feature first.
- **An unstable feature in a dependency.** The S3's toolchain accepts it and stable Rust
  does not. Build both chips before you commit to a crate.
- **Holding the bus across a wait.** Lock per transaction (`I2cDevice` does), never for
  a whole measurement.
- **Two parts at one address.** The INA226 and the SHT21 both like 0x40. Strap one
  elsewhere, or use the second controller.
- **Trusting a driver's arithmetic without a check.** Calibration values overflow (see
  Exercise 3), approximations creep in (`micromath`), and a fixed reading hides both.
  Check quantities that must not change, such as a field's length or gravity's.
- **Expecting changing readings from the models.** The emulator's thermometers stay at
  25 °C. Motion sensors move with `--imu-motion 1`, which also makes the `custom`
  board's AHT20 drift; the rest change only through the emulator's library (Chapter 10).
- **Scanning a bus with a part that reacts to reads.** Most parts ignore a stray
  one-byte read. When yours does not, scan with zero-length writes or not at all.

## Summary

- I²C is two open-drain lines with pull-ups. The controller sends a start, an address
  byte with a direction bit, and data bytes that are each acknowledged, then a stop. A
  NACK after the address means nobody is there.
- Register-based sensors take a pointer and then a read, joined by a repeated start:
  `write_read` in `embedded-hal`.
- esp-hal's `I2c::new(peripheral, Config)` returns a `Result`. The pins attach with
  `with_sda` and `with_scl`, and `into_async()` adds the async methods. `I2c`
  implements the `embedded-hal` and `embedded-hal-async` traits, which is what driver
  crates take.
- A driver written from a datasheet turns registers into types: addresses and registers
  as enums with `From`, a value type in the datasheet's unit, a configuration struct
  with `From<u16>` both ways, and an error enum generic over the bus error, with
  `Display`, `core::error::Error` and `From` for `?`.
- Choose crates by their traits (`embedded-hal` 1.0, async), by whether they build on
  every toolchain you use, by their license, and by reading their code. Expect each to
  have its own units and error conventions.
- `I2cDevice` shares one bus between drivers and locks it per transaction, so a sensor
  that waits does not block the others.
- esp32sim's `custom` board wires I²C models with `--device BUS:ADDR:MODEL`; they attach
  to the controller, measure fixed values, and follow `--imu-motion 1` when they sense
  motion (the AHT20 drifts with it too). On the S31, the Mosaico's BMI270, BMM150s and
  BQ27220 are on I2C0.

## Exercises

1. **The extended format on the wire.** After `ch09_tmp102` switches to the extended
   format, the one-shot reads the temperature register once. Predict the two bytes
   that read returns for 25 °C, then run the program with `--debug i2c` and find them in
   the trace.
   *Hint:* 25 °C is 400 sixteenths. In the extended format the value is shifted left by
   three instead of four, and bit 0 is set.

2. **A second thermometer.** Give `ch09_env_sensors` a second TMP102, with ADD0 wired to
   SDA, and a second thermometer task. Which three things must change: in the program,
   in the task's declaration, and on the command line? What happens if you give both
   TMP102s the same address on the command line?
   *Hint:* `#[embassy_executor::task]` makes a pool of one task, so the second call of
   the task function returns `Err(SpawnError::Busy)` until you raise its `pool_size`.
   The task needs the address as a parameter.

3. **A calibration that overflows.** Set `MAX_AMPS` in `ch09_env_sensors` to 0.05,
   50 mA, while 100 mA flow. Predict what a correct INA226 driver should report: the
   current register saturates at its largest value. Run it. Then compute the
   calibration value the crate writes, 0.00512 / (current LSB × R), with a current LSB
   of `MAX_AMPS` / 2¹⁵, and explain the 2.3 mA it prints.
   *Hint:* the calibration register has fifteen bits; the sixteenth is not stored, by
   the part or by the model. The crate does not check.

4. **One error type.** The crates' errors have no `Display`. Give `ch09_env_sensors` an
   enum `SensorError<E>` with a variant per crate and one for a bare bus error, with a
   `From` impl for each, and a `Display` that prints bus errors through `kind()`,
   wherever they come from. Rewrite the BMP280's set-up and first reading as one async
   function that uses `?`, and run the program without the `--device` for the BMP280.
   *Hint:* `embedded_aht20::Error<E>` and `edrv_bme280::Error<E>` both have a
   bus variant you can match on, and `E` needs the bound
   `embedded_hal_async::i2c::Error` for `kind()`. The shared bus's error is esp-hal's
   wrapped once more, so `Debug` prints `I2c(AcknowledgeCheckFailed(Address))`.

5. **Tilt.** In `ch09_mosaico_sensors`, print the angle between the board's
   acceleration and the direction it has at rest, (0, -1, 0) g in the script's frame,
   in whole degrees. Predict the angle at rest and while the board is upside down, and
   check your prediction against the run.
   *Hint:* the angle is `acosf(-y / |a|)`, with `libm::acosf` and `f32::to_degrees`. At
   15 s and 19.5 s the board is close to upside down.
