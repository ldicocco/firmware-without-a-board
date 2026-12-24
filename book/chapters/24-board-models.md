# Chapter 24 · The Emulator as a Library: Boards of Your Own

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
/// The rate of the clock a board model sees in its `VirtualCycle`s: the S3's
/// bus counts CPU cycles at 240 MHz, the S31's gives its board nanoseconds
/// (Chapter 24).
pub const fn board_clock_hz(self) -> u64 {
    match self {
        Chip::S3 => <esp32sim_s3::S3 as esp_soc::Soc>::CPU_HZ,
        Chip::S31 => 1_000_000_000,
    }
}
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
/// A board model of your own around the chip, in place of the one esp32sim
/// builds for [`SimBuilder::board`] (Chapter 24). That board still sets the
/// memory and, on the S31, the flash part; the model decides everything
/// that is wired to the pins.
#[must_use]
pub fn board_model(mut self, model: impl esp_soc::BoardModel + 'static) -> Self {
    self.model = Some(Model(Box::new(model)));
    self
}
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
/// A part on an I²C bus: its name and its 7-bit address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: &'static str,
    pub address: u8,
}

/// The Lab Monitor's sensor board. One board for both carriers, so its
/// addresses must be free on both: the INA226's default, 0x40, is the
/// ES7210's on the Waveshare board (A0 to the supply moves it to 0x41), and
/// 0x69, the AMG8833's default, is the BMI270's on the Mosaico (AD_SELECT to
/// ground gives 0x68).
pub const AHT20: Device = Device {
    name: "aht20",
    address: 0x38,
};
pub const BMP280: Device = Device {
    name: "bmp280",
    address: 0x76,
};
pub const INA226: Device = Device {
    name: "ina226",
    address: 0x41,
};
pub const TCS34725: Device = Device {
    name: "tcs34725",
    address: 0x29,
};
pub const AMG8833: Device = Device {
    name: "amg8833",
    address: 0x68,
};

/// Every part of the sensor board.
pub const SENSORS: [Device; 5] = [AHT20, BMP280, INA226, TCS34725, AMG8833];

/// The INA226 measures the bench supply's current as the voltage across this
/// shunt resistor: 0.1 Ω, so 100 mA make 10 mV.
pub const SHUNT_MILLIOHMS: u32 = 100;
```

Each carrier is the same kind of data: the bus the connector brings out, its pins, and
the parts the carrier already has on that bus.

```rust
/// A board the sensor board plugs into: the I²C bus it brings out, and the
/// parts it already has on that bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Carrier {
    /// The board's name in esp32sim (`--board`).
    pub name: &'static str,
    /// The I²C controller the connector is on: 0 for I2C0.
    pub bus: u8,
    pub sda: u8,
    pub scl: u8,
    /// The board's own parts on that bus.
    pub own: &'static [Device],
}

/// Waveshare's ESP32-S3-Touch-LCD-4B: the I/O expander that resets the panel,
/// the touch controller and the two audio codecs share I2C0 on GPIO 47 and 48.
pub const LCD4B: Carrier = Carrier {
    name: "waveshare-lcd4b",
    bus: 0,
    sda: 47,
    scl: 48,
    own: &[
        Device {
            name: "gt911",
            address: 0x14,
        },
        Device {
            name: "es8311",
            address: 0x18,
        },
        Device {
            name: "tca9554",
            address: 0x20,
        },
        Device {
            name: "es7210",
            address: 0x40,
        },
    ],
};

/// Espressif's ESP-Mosaico: codec, magnetometers, fuel gauge, touch and IMU on
/// I2C0, on GPIO 56 and 3.
pub const MOSAICO: Carrier = Carrier {
    name: "mosaico",
    bus: 0,
    sda: 56,
    scl: 3,
    own: &[
        Device {
            name: "bmm150",
            address: 0x11,
        },
        Device {
            name: "bmm150",
            address: 0x12,
        },
        Device {
            name: "es8311",
            address: 0x19,
        },
        Device {
            name: "bq27220",
            address: 0x55,
        },
        Device {
            name: "cst9220",
            address: 0x5a,
        },
        Device {
            name: "bmi270",
            address: 0x69,
        },
    ],
};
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
#[test]
fn the_sensor_board_fits_both_carriers() {
    assert_eq!(LCD4B.conflict(), None);
    assert_eq!(MOSAICO.conflict(), None);
}

#[test]
fn the_parts_defaults_would_not() {
    // With the INA226 and the AMG8833 at their default addresses, each
    // carrier has one part that answers twice.
    let defaults = |address| match address {
        0x41 => 0x40,
        0x68 => 0x69,
        other => other,
    };
    for carrier in [LCD4B, MOSAICO] {
        let clashes = SENSORS
            .iter()
            .filter(|sensor| {
                carrier
                    .own
                    .iter()
                    .any(|own| own.address == defaults(sensor.address))
            })
            .count();
        assert_eq!(clashes, 1, "{}", carrier.name);
    }
}
```

The pins need one more step. esp-hal hands out pins as types (`GPIO47`), and a
constant in a shared crate cannot name a type that exists only for one chip. So each
chip's choice stays in the firmware crate, as a small module selected by its feature,
and the firmware checks the numbers of the pins it took against the wiring when it
starts the bus:

```rust
/// The board the sensors plug into, and its connector's pins as esp-hal names
/// them.
#[cfg(feature = "s3")]
mod pins {
    pub use ch24_board_models_logic::wiring::LCD4B as CARRIER;
    pub use esp_hal::peripherals::{GPIO47 as Sda, GPIO48 as Scl};
}
#[cfg(feature = "s31")]
mod pins {
    pub use ch24_board_models_logic::wiring::MOSAICO as CARRIER;
    pub use esp_hal::peripherals::{GPIO3 as Scl, GPIO56 as Sda};
}
pub use pins::CARRIER;

/// The sensor connector: an I²C controller and two pins.
pub struct SensorBus {
    pub i2c: I2C0<'static>,
    pub sda: pins::Sda<'static>,
    pub scl: pins::Scl<'static>,
}

/// Moves the sensor connector's controller and pins out of esp-hal's
/// `Peripherals`.
#[cfg(feature = "s3")]
#[macro_export]
macro_rules! sensor_bus {
    ($peripherals:ident) => {
        $crate::SensorBus {
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO47,
            scl: $peripherals.GPIO48,
        }
    };
}
#[cfg(feature = "s31")]
#[macro_export]
macro_rules! sensor_bus {
    ($peripherals:ident) => {
        $crate::SensorBus {
            i2c: $peripherals.I2C0,
            sda: $peripherals.GPIO56,
            scl: $peripherals.GPIO3,
        }
    };
}
```

```rust
/// Starts the sensor bus at 400 kHz, once the pins have been checked against
/// the wiring.
pub fn start(bus: SensorBus) -> Result<I2c<'static, Async>, StartError> {
    CARRIER.check_pins(bus.sda.number(), bus.scl.number())?;
    let config = i2c::master::Config::default().with_frequency(Rate::from_khz(400));
    Ok(I2c::new(bus.i2c, config)?
        .with_sda(bus.sda)
        .with_scl(bus.scl)
        .into_async())
}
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
/// The Lab Monitor's board: the carrier as esp32sim models it, every part of
/// it kept, with the sensor board's five parts added to its I²C bus.
pub struct LabBoard {
    chip: Chip,
    carrier: Carrier,
    /// esp32sim's model of the carrier, to which every call goes as well.
    inner: esp_soc::Board,
    sensors: Sensors,
    traffic: Traffic,
    /// The chip's time, in the board's clock, for the models that read it.
    clock: Arc<ImuMotion>,
    clock_hz: u64,
    environment: Environment,
    /// The last update period the sensors were brought up to date in.
    period: Option<u64>,
    /// The product's own parts, if a test asked for them.
    extras: Parts,
}
```

The carrier's model is the `esp_soc::Board` that `make_board` returns, the same one
the command line would use. Wrapping it rather than copying it means that the panel,
the touch controller, the I/O expander that resets the panel and the codecs all work
as they do on the plain carrier, and keep working when esp32sim improves them.

```rust
/// The lab board for `chip`: the Waveshare board for the S3, the Mosaico
/// for the S31, in a steady, quiet lab ([`Conditions::default`]).
pub fn new(chip: Chip) -> Result<Self, LabBoardError> {
    let (carrier, inner) = match chip {
        Chip::S3 => (LCD4B, esp32sim_s3::board::make_board(LCD4B.name)),
        Chip::S31 => (MOSAICO, esp32sim_s31::board::make_board(MOSAICO.name)),
    };
    let mut inner = inner.ok_or(LabBoardError::NoCarrier {
        chip,
        carrier: carrier.name,
    })?;
    // The carrier's own parts, as esp32sim wires them: a sensor must not
    // answer where one of them does.
    let taken: Vec<(u8, u8)> = inner
        .i2c_devices()
        .into_iter()
        .map(|(bus, address, _)| (bus, address))
        .collect();
    if let Some(sensor) = SENSORS
        .into_iter()
        .find(|sensor| taken.contains(&(carrier.bus, sensor.address)))
    {
        return Err(LabBoardError::AddressTaken {
            carrier: carrier.name,
            address: sensor.address,
            sensor: sensor.name,
        });
    }
    let clock = Arc::new(ImuMotion::default());
    let clock_hz = chip.board_clock_hz();
    let mut board = Self {
        chip,
        carrier,
        inner,
        sensors: Sensors::new(&clock, clock_hz),
        traffic: Traffic::new(),
        clock,
        clock_hz,
        environment: Environment::steady(Conditions::default()),
        period: None,
        extras: Parts::default(),
    };
    board.update(0);
    Ok(board)
}
```

`new` asks the carrier's model for its I²C devices before it adds any of its own, and
refuses a sensor whose address one of them answers at. On a real bus two parts at one
address would both acknowledge, and every read would mix their answers; in the
emulator the second would replace the first. The wiring's own test has already
checked this against the wiring's list of each carrier's parts, and a unit test of
`lab-board` checks that list against what esp32sim's models put on the bus. The error
is a plain enum with `Display` and `Error`:

```rust
/// Why there is no lab board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabBoardError {
    /// esp32sim has no board of this name for the chip.
    NoCarrier { chip: Chip, carrier: &'static str },
    /// A part of the carrier's already answers at a sensor's address.
    AddressTaken {
        carrier: &'static str,
        address: u8,
        sensor: &'static str,
    },
    /// The product adds this part to the other carrier only.
    NotOnCarrier {
        carrier: &'static str,
        part: &'static str,
    },
}

impl fmt::Display for LabBoardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCarrier { chip, carrier } => {
                write!(f, "esp32sim has no board {carrier} for the {chip}")
            }
            Self::AddressTaken {
                carrier,
                address,
                sensor,
            } => write!(
                f,
                "{carrier}: the {sensor}'s address, {address:#04x}, \
                 is taken by one of the board's own parts"
            ),
            Self::NotOnCarrier { carrier, part } => {
                write!(f, "the product has no {part} on {carrier}")
            }
        }
    }
}

impl Error for LabBoardError {}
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
/// A handle is an I²C device itself: every call goes to the model, so a board
/// model of your own can hand the bus a clone and keep one (Chapter 24).
impl<D: I2cDevice> I2cDevice for SharedDevice<D> {
    fn address(&self, configured: u8) -> u8 {
        self.0.borrow().address(configured)
    }

    fn start_address(&mut self, configured: u8, address: u8, read: bool) -> bool {
        self.0.borrow_mut().start_address(configured, address, read)
    }

    fn pins(&self) -> Option<(u8, u8)> {
        self.0.borrow().pins()
    }

    fn start(&mut self, read: bool) -> bool {
        self.0.borrow_mut().start(read)
    }

    fn write(&mut self, byte: u8) -> bool {
        self.0.borrow_mut().write(byte)
    }

    fn read(&mut self) -> u8 {
        self.0.borrow_mut().read()
    }

    fn stop(&mut self) {
        self.0.borrow_mut().stop();
    }
}
```

The board's sensors are five such handles:

```rust
/// The sensor board's parts, each a model of esp32sim's. A clone is a second
/// handle to the same models: the board hands the bus one, a test may keep
/// another, to read a model's state or to change what it measures. (Do not
/// hold a borrow while the chip runs; see `SharedDevice`.)
#[derive(Clone)]
pub struct Sensors {
    pub aht20: SharedDevice<Aht20>,
    pub bmp280: SharedDevice<Bmp280>,
    pub ina226: SharedDevice<Ina226>,
    pub tcs34725: SharedDevice<Tcs34725>,
    pub amg8833: SharedDevice<Amg8833>,
}
```

All five models come from `esp-soc/src/devices/`, the same ones that `--board custom
--device 0:0x41:ina226` puts on a bus. Two of them convert on a schedule, the INA226 and
the AMG8833, and need to know the time. They read it from an `ImuMotion`, a pair of
atomics that esp32sim's boards share with their models (its name comes from the IMUs
that were its first users); the board stores the chip's time in it, at the rate it is
told:

```rust
/// The five models. The INA226 and the AMG8833 convert on a schedule, so
/// they read the time from `clock`, which counts at `clock_hz`; the board
/// keeps it at the chip's time.
pub(crate) fn new(clock: &Arc<ImuMotion>, clock_hz: u64) -> Self {
    Self {
        aht20: SharedDevice::new(Aht20::new()),
        bmp280: SharedDevice::new(Bmp280::new()),
        ina226: SharedDevice::new(Ina226::new(Arc::clone(clock), clock_hz)),
        tcs34725: SharedDevice::new(Tcs34725::new()),
        amg8833: SharedDevice::new(Amg8833::new(Arc::clone(clock), clock_hz)),
    }
}
```

When the bus asks, the board hands it clones, each wrapped in a small `Counted` model
that counts the address phases the sensor acknowledged, for the board's report:

```rust
/// The models as the bus takes them, each at its address on the wiring
/// and counting the times the chip addresses it.
pub(crate) fn on_bus(
    &self,
    traffic: &Traffic,
) -> Vec<(Device, Box<dyn I2cDevice>)> {
    let wire = |device: Device, model: Box<dyn I2cDevice>| {
        let counter = traffic.counter(device);
        let counted: Box<dyn I2cDevice> = Box::new(Counted { model, counter });
        (device, counted)
    };
    vec![
        wire(AHT20, Box::new(self.aht20.clone())),
        wire(BMP280, Box::new(self.bmp280.clone())),
        wire(INA226, Box::new(self.ina226.clone())),
        wire(TCS34725, Box::new(self.tcs34725.clone())),
        wire(AMG8833, Box::new(self.amg8833.clone())),
    ]
}
```

```rust
/// Every call goes to the carrier's model, so the panel, the touch screen and
/// the rest work as they do on the carrier alone. The board adds to three:
/// its I²C devices, its clock, and its report. (The product's extras, which
/// Chapter 25 adds with [`LabBoard::with_extras`], take a few calls first.)
impl BoardModel for LabBoard {
    fn name(&self) -> &'static str {
        "lab-board"
    }

    fn i2c_devices(&mut self) -> Vec<(u8, u8, Box<dyn I2cDevice>)> {
        let bus = self.carrier.bus;
        let sensors = self
            .sensors
            .on_bus(&self.traffic)
            .into_iter()
            .map(|(device, model)| (bus, device.address, model));
        let tilt = self.extras.tilt.as_ref().map(|(device, motion)| {
            let model: Box<dyn I2cDevice> = Box::new(Mpu6500::new(
                MpuVariant::Mpu6500,
                Arc::clone(motion),
                self.clock_hz,
            ));
            (bus, device.address, model)
        });
        self.inner
            .i2c_devices()
            .into_iter()
            .chain(sensors)
            .chain(tilt)
            .collect()
    }

    /// The S3's model calls a board's `advance_to` only if it says it uses
    /// GPIO edges; the lab board needs the calls for its clock, whatever its
    /// carrier's model says, so this one method is not forwarded.
    fn uses_gpio_edges(&self) -> bool {
        true
    }

    fn advance_to(&mut self, cycle: VirtualCycle) {
        self.advance(cycle);
        self.inner.advance_to(cycle);
    }

    fn advance_inputs_with_clock(
        &mut self,
        cycle: VirtualCycle,
        clock: &dyn Fn(u8) -> Option<(f64, u32)>,
    ) {
        self.advance(cycle);
        self.inner.advance_inputs_with_clock(cycle, clock);
    }

    fn report(&self) -> String {
        let inner = self.inner.report();
        let lab = self.traffic.report(self.carrier.name);
        if inner.is_empty() {
            lab
        } else {
            format!("{inner}\n{lab}")
        }
    }

    // Every other method goes to the carrier's model, as the last one,
    // `guest_reset`, does; the ring's and the tilt sensor's look at the
    // product's extras first.
    fn guest_reset(&mut self, cycle: VirtualCycle, cause: u32) {
        self.inner.guest_reset(cycle, cause);
    }
}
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
/// The lab as the sensor board sees it at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conditions {
    /// The air, in °C: the AHT20, the BMP280 and the AMG8833's own board.
    pub air: f64,
    /// Relative humidity, in %: the AHT20.
    pub humidity: f64,
    /// Air pressure, in hPa: the BMP280.
    pub pressure: f64,
    /// The bench supply's voltage and current: the INA226.
    pub supply_volts: f64,
    pub supply_milliamps: f64,
    /// The light on the TCS34725, in counts of its clear channel per 2.4 ms
    /// integration cycle at a gain of 1 (at most 1,024). A lamp's light: the
    /// red, green and blue channels see 40, 35 and 25 % of it.
    pub light: u16,
    /// The surface the AMG8833 looks at, in °C: a bench, or a hot plate on it.
    pub surface: f64,
}

/// A quiet lab in the morning.
impl Default for Conditions {
    fn default() -> Self {
        Self {
            air: 21.5,
            humidity: 45.0,
            pressure: 1013.25,
            supply_volts: 12.0,
            supply_milliamps: 120.0,
            light: 400,
            surface: 21.5,
        }
    }
}
```

and how that changes over time:

```rust
/// Conditions over emulated time: points in time with the conditions there,
/// and straight lines between them. Before the first point and after the last,
/// the conditions stay as they are there.
#[derive(Clone, Debug, PartialEq)]
pub struct Environment {
    /// In order of time; the first at power-on.
    points: Vec<(Duration, Conditions)>,
}

impl Environment {
    /// The same conditions for the whole run.
    pub fn steady(conditions: Conditions) -> Self {
        Self {
            points: vec![(Duration::ZERO, conditions)],
        }
    }

    /// Changes the conditions gradually from the last point to what `change`
    /// makes of them, arriving at `at`. A point at the last one's time is a
    /// step. A point earlier than the last one is taken at the last one's time.
    #[must_use]
    pub fn then(
        mut self,
        at: Duration,
        change: impl FnOnce(Conditions) -> Conditions,
    ) -> Self {
        let &(last_at, last) = self.points.last().expect("an environment has a point");
        self.points.push((at.max(last_at), change(last)));
        self
    }

    /// Keeps the conditions as they are until `at`: the start of the next
    /// change.
    #[must_use]
    pub fn hold_until(self, at: Duration) -> Self {
        self.then(at, |conditions| conditions)
    }

    /// The conditions at `t` since power-on.
    pub fn at(&self, t: Duration) -> Conditions {
        let next = self.points.partition_point(|&(at, _)| at <= t);
        let before = next.checked_sub(1).and_then(|i| self.points.get(i));
        match (before, self.points.get(next)) {
            (Some(&(from_at, from)), Some(&(to_at, to))) => {
                let fraction =
                    (t - from_at).as_secs_f64() / (to_at - from_at).as_secs_f64();
                from.toward(&to, fraction)
            }
            (Some(&(_, last)), None) => last,
            (None, Some(&(_, first))) => first,
            (None, None) => Conditions::default(),
        }
    }
}
```

An `Environment` is a list of points in emulated time with straight lines between
them; a point at the same time as the one before it is a step. Translating conditions
into each model's units is the board's job:

```rust
/// Makes every model measure `lab`, each through its own setter and in its
/// own units. The BMP280's model takes raw counts, which [`bmp280_counts`]
/// finds for the temperature and pressure.
pub(crate) fn apply(&self, lab: &Conditions) {
    self.aht20
        .borrow_mut()
        .set_reading(lab.air as f32, lab.humidity as f32);
    let (adc_t, adc_p) = bmp280_counts(lab.air, lab.pressure);
    self.bmp280.borrow_mut().set_raw(adc_t, adc_p);
    let shunt_millivolts =
        lab.supply_milliamps * f64::from(SHUNT_MILLIOHMS) / 1000.0;
    self.ina226
        .borrow_mut()
        .set_input(lab.supply_volts, shunt_millivolts);
    let share = |percent: u32| {
        // A share of a `u16` count, so it fits one.
        u16::try_from(u32::from(lab.light) * percent / 100).unwrap_or(u16::MAX)
    };
    self.tcs34725
        .borrow_mut()
        .set_rgbc(lab.light, share(40), share(35), share(25));
    self.amg8833
        .borrow_mut()
        .set_temperatures(lab.air, lab.surface);
}
```

The BMP280 is the interesting one. Its model takes the counts its two converters would
produce, and the driver in the firmware compensates them with the part's calibration
words, a page of integer arithmetic from the datasheet. Rather than invert that
arithmetic, the board asks the model itself: it searches for the counts whose
compensation gives the temperature, then the pressure, on a scratch copy of the model.

```rust
/// The raw counts the BMP280's model must report for `celsius` and
/// `hectopascals`. The model takes counts, as the sensor's converter makes
/// them, and the firmware's driver turns them back into a temperature and a
/// pressure with the calibration in the part. So the board asks the model
/// itself: it searches for the counts whose compensation gives the value,
/// temperature first, since the pressure's compensation depends on it.
pub(crate) fn bmp280_counts(celsius: f64, hectopascals: f64) -> (u32, u32) {
    let mut scratch = Bmp280::new();
    let mut compensate = |adc_t: u32, adc_p: u32| {
        scratch.set_raw(adc_t, adc_p);
        // Register 0xF4: one sample of each, forced mode, which publishes it.
        scratch.start(false);
        scratch.write(0xf4);
        scratch.write(0x25);
        scratch.compensate()
    };
    // Hundredths of a degree, and pascals in 1/256 (the datasheet's Q24.8).
    let centi = (celsius * 100.0).round() as i64;
    let q24_8 = (hectopascals * 100.0 * 256.0).round() as i64;
    // The temperature grows with its count, the pressure falls with its own.
    let adc_t = search(|adc_t| i64::from(compensate(adc_t, 0).0) >= centi);
    let adc_p = search(|adc_p| i64::from(compensate(adc_t, adc_p).1) <= q24_8);
    (adc_t, adc_p)
}

/// The smallest 20-bit count for which `reached` holds, if it holds from
/// there on (and the largest count if it never does).
fn search(mut reached: impl FnMut(u32) -> bool) -> u32 {
    let (mut low, mut high) = (0, 0x000f_ffff);
    while low < high {
        let middle = low + (high - low) / 2;
        if reached(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}
```

Forty steps of binary search per update, on a model that costs nothing to run. The
unit test checks that 25.08 °C and 1006.53 hPa, among others, come back within a
hundredth of a degree and two pascals.

### Time

The board brings the sensors up to date in `advance_to`:

```rust
/// Brings the sensors up to date with the environment at `now`, once per
/// update period, with the conditions at the period's start.
fn update(&mut self, now: VirtualCycle) {
    let step = self.clock_hz / UPDATES_PER_SECOND;
    let period = now / step;
    if self.period.replace(period) == Some(period) {
        return;
    }
    let nanos =
        u128::from(period * step) * 1_000_000_000 / u128::from(self.clock_hz);
    let since_power_on =
        Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX));
    self.sensors.apply(&self.environment.at(since_power_on));
}

/// The chip's time has reached `now`: the models read it from the clock,
/// and the sensors follow the environment.
fn advance(&mut self, now: VirtualCycle) {
    self.clock.cycle.store(now, Ordering::Relaxed);
    if let Some((_, motion)) = &self.extras.tilt {
        motion.cycle.store(now, Ordering::Relaxed);
    }
    self.update(now);
}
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
#[test]
fn the_lab_sensors_follow_an_afternoon_on_both_chips() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch24-board-models", "ch24_lab_sensors")?;
        let board = LabBoard::new(chip)?.with_environment(afternoon());
        // Handles to the five models, kept by the test.
        let sensors = board.sensors();
        let mut sim = Sim::builder(&firmware)
            .board(board.base()) // the carrier's memory: flash, PSRAM
            .board_model(board)
            .boot()?;
        sim.run_until_console("ch24_lab_sensors: done", seconds(20))?;
        // The firmware started one conversion of the AHT20 per sample.
        assert_eq!(sensors.aht20.borrow().conversions, 12);
        golden::check(
            &golden_file("ch24_lab_sensors_afternoon", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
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
let mut i2c = match ch24_board_models::start(sensor_bus!(peripherals)) {
    Ok(i2c) => i2c,
    Err(error) => panic!("sensor bus: {error}"),
};
// The board's own parts come out of reset first.
Timer::after_millis(20).await;
for address in scan(&mut i2c).await {
    let name = CARRIER.name_of(address).unwrap_or("unknown");
    println!("bus: {address:#04x} {name}");
}
let bus: &'static Bus = BUS.init(Mutex::new(i2c));
let mut sensors = start_sensors(bus).await;
if sensors.none() {
    println!("no sensors: is the sensor board plugged in?");
    println!("ch24_lab_sensors: done");
    return;
}
```

The scan reads one byte from every address and names what answers from the wiring.
Then each sensor is started, and the program keeps the ones that answered:

```rust
/// The sensors that answered when the program started. A missing one is
/// `None`: the program reads what is there instead of stopping.
struct Sensors {
    aht20: Option<Aht20<Device, Delay>>,
    bmp280: Option<BME280<Device>>,
    ina226: Option<INA226<Device>>,
    tcs34725: Option<Tcs34725<Device>>,
    amg8833: Option<Amg8833<Device>>,
}

/// Says whether the part at `address` answered, and keeps it if it did.
fn found<T, E>(name: &str, address: u8, started: Result<T, E>) -> Option<T> {
    let state = if started.is_ok() { "ready" } else { "missing" };
    println!("{name} at {address:#04x}: {state}");
    started.ok()
}

async fn start_sensors(bus: &'static Bus) -> Sensors {
    let device = || I2cDevice::new(bus);
    let aht20 = Aht20::new(device(), AHT20.address, Delay).await;
    let mut bmp280 = BME280::new(device(), BMP280.address);
    let bmp280 = bmp280.init().await.map(|()| bmp280);
    let mut ina226 = INA226::new(device(), INA226.address);
    let shunt_ohms = f64::from(SHUNT_MILLIOHMS) / 1000.0;
    let ina226 = ina226
        .callibrate(shunt_ohms, MAX_AMPS)
        .await
        .map(|()| ina226);
    let mut tcs34725 = Tcs34725::new(device());
    let tcs34725 = tcs34725.start(&mut Delay).await.map(|()| tcs34725);
    let mut amg8833 = Amg8833::new(device(), AMG8833.address);
    let amg8833 = amg8833.start().await.map(|()| amg8833);
    Sensors {
        aht20: found(AHT20.name, AHT20.address, aht20),
        bmp280: found(BMP280.name, BMP280.address, bmp280),
        ina226: found(INA226.name, INA226.address, ina226),
        tcs34725: found(TCS34725.name, TCS34725.address, tcs34725),
        amg8833: found(AMG8833.name, AMG8833.address, amg8833),
    }
}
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
/// Reads every sensor that is there, prints the sample on one line, and
/// returns Chapter 17's readings (zero where a sensor is missing; its alarm
/// has no limit) and the hottest pixel the camera sees.
async fn sample(
    sensors: &mut Sensors,
    minute: Minute,
) -> (Readings, Option<Temperature>) {
    let mut readings = Readings::new(minute, [0; 4]);
    let mut hottest = None;
    let mut line: String<160> = String::new();
    let _ = write!(line, "{minute}");
    if let Some(aht20) = &mut sensors.aht20
        && let Ok(measured) = aht20.measure().await
    {
        readings[Quantity::Temperature] = centi(f64::from(measured.temperature.0));
        readings[Quantity::Humidity] =
            centi(f64::from(measured.relative_humidity.value()));
        for quantity in [Quantity::Temperature, Quantity::Humidity] {
            let _ = write!(line, " {}", quantity.show(readings[quantity]));
        }
    }
    if let Some(bmp280) = &mut sensors.bmp280
        && let Ok(measured) = bmp280.read_measurement(Delay).await
    {
        // Pascals are hundredths of a hectopascal.
        readings[Quantity::Pressure] =
            i32::try_from(measured.pressure_pa()).unwrap_or(0);
        let _ = write!(
            line,
            " {}",
            Quantity::Pressure.show(readings[Quantity::Pressure])
        );
    }
    if let Some(ina226) = &mut sensors.ina226
        && let Ok(Some(amps)) = ina226.current_amps().await
    {
        // Hundredths of a milliamp.
        readings[Quantity::Current] = centi(amps * 1000.0);
        let _ = write!(
            line,
            " {}",
            Quantity::Current.show(readings[Quantity::Current])
        );
    }
    if let Some(tcs34725) = &mut sensors.tcs34725
        && let Ok(light) = tcs34725.rgbc().await
    {
        let _ = write!(line, ", light {}", light.clear);
    }
    if let Some(amg8833) = &mut sensors.amg8833
        && let Ok(frame) = amg8833.frame().await
    {
        hottest = Some(frame.hottest());
        let _ = write!(line, ", surface {}", frame.hottest());
    }
    println!("{line}");
    (readings, hottest)
}
```

and the loop checks Chapter 17's alarms, a limit only for the sensors that answered,
and Chapter 6's threshold on the hottest pixel of the thermal camera:

```rust
let mut alarms: Alarms<8> = Alarms::new(
    [
        sensors.aht20.is_some().then_some(TOO_WARM),
        None,
        None,
        sensors.ina226.is_some().then_some(TOO_MUCH_CURRENT),
    ],
    true,
);
// Chapter 6's threshold: a surface above 60 °C, cleared below 50 °C.
let mut hot_surface =
    Threshold::new(Temperature::from_centi(6000), Temperature::from_centi(5000))
        .expect("the limits are in order");
let mut ticker = Ticker::every(PERIOD);
let mut minute = Minute::default();
for _ in 0..SAMPLES {
    ticker.next().await;
    let (readings, hottest) = sample(&mut sensors, minute).await;
    for event in alarms.check(&readings) {
        println!("{event}");
    }
    if let Some(transition) = hottest.and_then(|t| hot_surface.update(t)) {
        println!("hot surface {transition}");
    }
    minute = minute.next();
}
```

## Golden tests on a custom board

The test that runs `ch24_lab_sensors` on `lab-board` scripts an afternoon in the lab,
compressed to a second of emulated time per minute of the program's clock:

```rust
/// An afternoon in the lab, a second of emulated time for each of the
/// program's minutes: the air warms from 21.5 to 29.5 °C and the sun comes
/// round between 2 s and 6 s, a hot plate under the camera goes on at 6 s and
/// off at 9 s, and the bench supply draws 650 mA from 7 s to 9 s.
fn afternoon() -> Environment {
    Environment::steady(Conditions::default())
        .hold_until(seconds(2))
        .then(seconds(6), |lab| Conditions {
            air: 29.5,
            humidity: 38.0,
            light: 700,
            ..lab
        })
        .then(seconds(6), |lab| Conditions {
            surface: 72.0,
            ..lab
        })
        .hold_until(seconds(7))
        .then(seconds(7), |lab| Conditions {
            supply_milliamps: 650.0,
            ..lab
        })
        .hold_until(seconds(9))
        .then(seconds(9), |lab| Conditions {
            supply_milliamps: 120.0,
            surface: 24.0,
            ..lab
        })
}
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
/// The lab board is the carrier and more: Chapter 15's gestures, which use the
/// carrier's panel and touch controller and nothing of the sensor board's, run
/// on it as they run on the carrier, line for line.
#[test]
fn the_carriers_panel_and_touch_still_work_on_the_lab_board()
-> Result<(), Box<dyn Error>> {
    let script = paths::firmware_dir().join("ch15-touch/scripts/gestures.txt");
    let script = fs::read_to_string(script)?;
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch15-touch", "ch15_gestures")?;
        let board = LabBoard::new(chip)?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .script(script.as_str())
            .boot()?;
        sim.run_until_console("ch15_gestures: done", seconds(20))?;
        golden::check(
            &golden::firmware_file("ch15-touch", "ch15_gestures", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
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
/// D31..D18: the probe's temperature, 14 bits, two's complement, in quarters
/// of a degree.
const PROBE_SHIFT: u32 = 18;
const PROBE_MIN: i32 = -(1 << 13);
const PROBE_MAX: i32 = (1 << 13) - 1;
/// D15..D4: the cold junction's temperature, 12 bits, two's complement, in
/// sixteenths of a degree.
const JUNCTION_SHIFT: u32 = 4;
const JUNCTION_MIN: i32 = -(1 << 11);
const JUNCTION_MAX: i32 = (1 << 11) - 1;
/// D16: one of the faults below is present.
const FAULT: u32 = 1 << 16;
/// D17 and D3 are always 0. All ones, the level of a MISO line that nothing
/// drives against its pull-up, has both set.
const RESERVED: u32 = 1 << 17 | 1 << 3;

/// What the converter found wrong with the thermocouple: D0, D1 and D2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// OC: no thermocouple, or a broken one.
    Open,
    /// SCG: a thermocouple wire touches ground.
    ShortToGround,
    /// SCV: a thermocouple wire touches the supply.
    ShortToSupply,
}

impl Fault {
    const ALL: [Self; 3] = [Self::Open, Self::ShortToGround, Self::ShortToSupply];

    const fn bit(self) -> u32 {
        match self {
            Self::Open => 1 << 0,
            Self::ShortToGround => 1 << 1,
            Self::ShortToSupply => 1 << 2,
        }
    }
}
```

Decoding is a `TryFrom<[u8; 4]>`. Each temperature field sits at the top of a 16-bit
word, so reading the word as an `i16` and shifting it right keeps the sign, with no
masks and no sign extension by hand:

```rust
/// Why a frame holds no temperature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoReading {
    /// Not a frame a MAX31855 sends: a reserved bit is set, or the fault bit
    /// names no fault. Most likely nothing drove the line.
    NoConverter,
    /// The converter answered, and found the thermocouple faulty.
    Fault(Fault),
}

impl TryFrom<[u8; 4]> for Reading {
    type Error = NoReading;

    fn try_from(frame: [u8; 4]) -> Result<Self, NoReading> {
        let bits = u32::from_be_bytes(frame);
        if bits & RESERVED != 0 {
            return Err(NoReading::NoConverter);
        }
        if bits & FAULT != 0 {
            // The first fault the frame names.
            return Err(Fault::ALL
                .into_iter()
                .find(|fault| bits & fault.bit() != 0)
                .map_or(NoReading::NoConverter, NoReading::Fault));
        }
        // Each field is the top of a 16-bit word: shifting the word as an
        // `i16` keeps its sign.
        let [d31, d23, d15, d7] = frame;
        Ok(Self {
            probe: i32::from(i16::from_be_bytes([d31, d23]) >> 2),
            junction: i32::from(i16::from_be_bytes([d15, d7]) >> 4),
        })
    }
}
```

The board model will need the other direction, a frame for given temperatures, and it
takes it from the same module:

```rust
impl Reading {
    /// The frame a converter sends for this reading, with `fault` if the
    /// thermocouple has one: for a board model that plays the part.
    pub fn frame(self, fault: Option<Fault>) -> [u8; 4] {
        let probe = (self.probe.cast_unsigned() & 0x3fff) << PROBE_SHIFT;
        let junction = (self.junction.cast_unsigned() & 0x0fff) << JUNCTION_SHIFT;
        let fault = fault.map_or(0, |fault| FAULT | fault.bit());
        (probe | junction | fault).to_be_bytes()
    }
}
```

Sharing the format between the driver and the model is the wiring's idea again, with a
catch: a mistake in shared code is a mistake both sides agree on, and no test between
them finds it. So the host test checks both directions against the datasheet's own
examples, which neither side wrote:

```rust
/// The datasheet's probe examples: hundredths of a degree, and the 14 bits of
/// D31..D18 that stand for them.
const PROBE: [(i32, u32); 8] = [
    (160_000, 0b01_1001_0000_0000),
    (100_000, 0b00_1111_1010_0000),
    (10_075, 0b00_0001_1001_0011),
    (2500, 0b00_0000_0110_0100),
    (0, 0),
    (-25, 0b11_1111_1111_1111),
    (-100, 0b11_1111_1111_1100),
    (-25_000, 0b11_1100_0001_1000),
];

/// The cold junction's: the 12 bits of D15..D4. A sixteenth of a degree is
/// finer than a hundredth, so 100.5625 °C is 100.56, and -0.0625 is -0.06.
const JUNCTION: [(i32, u32); 8] = [
    (12_700, 0b0111_1111_0000),
    (10_056, 0b0110_0100_1001),
    (2500, 0b0001_1001_0000),
    (0, 0),
    (-6, 0b1111_1111_1111),
    (-100, 0b1111_1111_0000),
    (-2000, 0b1110_1100_0000),
    (-5500, 0b1100_1001_0000),
];

#[test]
fn the_datasheets_examples_decode_and_encode() {
    for (centi, bits) in PROBE {
        let frame = (bits << 18).to_be_bytes();
        let reading = Reading::try_from(frame).unwrap();
        assert_eq!(reading.probe(), celsius(centi), "{bits:#016b}");
        assert_eq!(
            Reading::nearest(celsius(centi), celsius(0)).frame(None),
            frame
        );
    }
    for (centi, bits) in JUNCTION {
        let frame = (bits << 4).to_be_bytes();
        let reading = Reading::try_from(frame).unwrap();
        assert_eq!(reading.junction(), celsius(centi), "{bits:#014b}");
        assert_eq!(
            Reading::nearest(celsius(0), celsius(centi)).frame(None),
            frame
        );
    }
}
```

The driver is small: one read of four bytes inside one transaction, on any
`SpiDevice`. The device owns chip select, so the driver never touches it:

```rust
/// The MAX31855 on its own chip select: any `SpiDevice`, which owns the select
/// line and wraps each read in a transaction.
pub struct Max31855<SPI> {
    spi: SPI,
}

impl<SPI: SpiDevice> Max31855<SPI> {
    pub fn new(spi: SPI) -> Self {
        Self { spi }
    }

    /// The last conversion: one 32-bit read, no command.
    pub async fn read(&mut self) -> Result<Reading, Error<SPI::Error>> {
        let mut frame = [0; 4];
        self.spi.read(&mut frame).await.map_err(Error::Bus)?;
        Ok(Reading::try_from(frame)?)
    }

    /// The device back, for a test to check what the driver did.
    pub fn release(self) -> SPI {
        self.spi
    }
}
```

`cargo +stable test -p ch24-board-models-logic` runs it against a mock device, as
Chapter 10 did for I²C, with the expected transactions listed byte for byte.

### SPI2 with DMA on both chips

The pins go in the shared wiring, like the sensors' addresses. The converter has no
MOSI, and its chip select is a GPIO that the firmware drives, which is what will let a
board model see it:

```rust
/// A part on an SPI bus: the GP-SPI controller (2 for SPI2, as esp32sim
/// numbers them) and its pins. Chip select is a GPIO the firmware drives
/// itself, so a board model sees it change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiPart {
    pub name: &'static str,
    pub host: u8,
    pub sclk: u8,
    pub miso: u8,
    pub cs: u8,
}

/// The thermocouple board (both chips): a bare module with a MAX31855 on SPI2.
/// The converter only sends, so there is no MOSI.
pub const MAX31855: SpiPart = SpiPart {
    name: "max31855",
    host: 2,
    sclk: 12,
    miso: 13,
    cs: 10,
};

impl SpiPart {
    /// Checks the pins a program took against the part's wiring.
    pub fn check_pins(&self, sclk: u8, miso: u8, cs: u8) -> Result<(), PinMismatch> {
        check(
            self.name,
            [
                ("SCLK", self.sclk, sclk),
                ("MISO", self.miso, miso),
                ("CS", self.cs, cs),
            ],
        )
    }
}
```

The firmware starts SPI2 as Chapter 11 did, with a DMA channel and its buffers, but
for reading: `with_miso` instead of `with_mosi`. `ExclusiveDevice` from
`embedded-hal-bus` puts the bus and the chip-select pin together into the `SpiDevice`
the driver takes, with `embassy-time`'s `Delay` for its async side. Only the DMA
channel differs between the chips: `SpiDmaChannel` is the S3's `DMA_CH0` or the S31's
`DMA_AXI_CH0`, a type alias per chip feature, so the code that starts the bus is the
same for both:

```rust
/// The converter on its own chip select, over SPI2 with DMA.
pub type Thermocouple =
    Max31855<ExclusiveDevice<SpiDma<'static, Async>, Output<'static>, Delay>>;

/// Starts SPI2 with DMA for the MAX31855, once the pins have been checked
/// against the wiring. The part clocks out at up to 5 MHz and is read in
/// mode 0; it has no MOSI.
pub fn start_thermocouple(
    parts: ThermocoupleParts,
) -> Result<Thermocouple, StartError> {
    MAX31855.check_pins(parts.sclk.number(), parts.miso.number(), parts.cs.number())?;
    let config = spi::master::Config::default()
        .with_frequency(Rate::from_mhz(4))
        .with_mode(Mode::_0);
    // MISO with its pull-up, so that a missing converter reads as all ones. A
    // frozen signal keeps it: `with_miso` would set the pin up without a pull.
    let miso = Input::new(parts.miso, InputConfig::default().with_pull(Pull::Up));
    let bus = Spi::new(parts.spi, config)?
        .with_sck(parts.sclk)
        .with_miso(miso.peripheral_input())
        .with_dma(parts.dma)
        // A frame is four bytes; the buffers hold the DMA's copies.
        .with_buffers(esp_hal::dma_rx_buffer!(32)?, esp_hal::dma_tx_buffer!(32)?)
        .into_async();
    let cs = Output::new(parts.cs, Level::High, OutputConfig::default());
    // Setting a GPIO cannot fail: the device's error is `Infallible`.
    let Ok(device) = ExclusiveDevice::new(bus, cs, Delay);
    Ok(Max31855::new(device))
}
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
let mut ticker = Ticker::every(PERIOD);
for n in 1..=READINGS {
    ticker.next().await;
    match converter.read().await {
        Ok(reading) => println!("reading {n}: {reading}"),
        Err(error) => println!("reading {n}: {error}"),
    }
}
```

From the command line, on `none`, nothing answers:

```sh
$ tools/fw.py s3 run -p ch24-board-models --bin ch24_thermocouple -- \
    --exit-on "ch24_thermocouple: done" --max-seconds 10
```

```text
ch24_thermocouple: on the esp32s3
thermocouple: MAX31855 on SPI2 with DMA, SCLK GPIO 12, MISO GPIO 13, CS GPIO 10
reading 1: no converter answers
reading 2: no converter answers
reading 3: no converter answers
reading 4: no converter answers
reading 5: no converter answers
reading 6: no converter answers
reading 7: no converter answers
reading 8: no converter answers
ch24_thermocouple: done
```

That is already a result. The DMA channel moved four bytes of 0xFF from SPI2 into the
buffer, which started out as zeros, and the driver told a line that nobody drives from
a frame. The S31 prints the same eight lines.

### The board model

The model keeps the converter's state behind a handle, as `Sensors` does for the I²C
parts, so a test can change what the probe measures while the chip runs:

```rust
/// What the converter measures, and what the chip asked of it. A clone is a
/// second handle to the same converter: the board keeps one, a test another.
#[derive(Clone)]
pub struct Thermocouple(Rc<RefCell<Converter>>);

struct Converter {
    reading: Reading,
    fault: Option<Fault>,
    /// Frames sent: transactions with chip select low.
    frames: u32,
    /// Transactions on the converter's bus with chip select high, which it
    /// did not see.
    missed: u32,
}

impl Thermocouple {
    /// The probe's tip and the cold junction at these temperatures, to the
    /// converter's resolution.
    pub fn measure(&self, probe: Temperature, junction: Temperature) {
        self.0.borrow_mut().reading = Reading::nearest(probe, junction);
    }

    /// A fault on the thermocouple's wires, or `None` to clear it.
    pub fn fail(&self, fault: Option<Fault>) {
        self.0.borrow_mut().fault = fault;
    }

    /// The frames the converter has sent.
    pub fn frames(&self) -> u32 {
        self.0.borrow().frames
    }

    /// The transactions on its bus it did not take part in.
    pub fn missed(&self) -> u32 {
        self.0.borrow().missed
    }
}
```

The board itself uses two hooks. `gpio_changes` follows chip select. `spi_transfer`
answers each transaction: with the converter's frame while chip select is low, with
ones otherwise, as the trait's default does for a board with nothing on MISO:

```rust
/// The board: the converter, at the pins of the shared wiring.
pub struct ThermocoupleBoard {
    part: SpiPart,
    /// Chip select is low.
    selected: bool,
    converter: Thermocouple,
}

impl ThermocoupleBoard {
    /// The board on a bench at 23 °C: the probe's tip and the cold junction
    /// at the same temperature, no fault.
    pub fn new() -> Self {
        let room = Temperature::from_centi(2300);
        let converter = Thermocouple(Rc::new(RefCell::new(Converter {
            reading: Reading::nearest(room, room),
            fault: None,
            frames: 0,
            missed: 0,
        })));
        Self {
            part: MAX31855,
            selected: false,
            converter,
        }
    }

    /// A handle to the converter, for a test to keep.
    pub fn converter(&self) -> Thermocouple {
        self.converter.clone()
    }
}

impl Default for ThermocoupleBoard {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardModel for ThermocoupleBoard {
    fn name(&self) -> &'static str {
        "thermocouple"
    }

    /// Chip select is a GPIO: both chips deliver its changes when the firmware
    /// writes the register, and the S3 delivers any still pending before it
    /// hands the board a transaction.
    fn gpio_changes(&mut self, changes: &[(u8, bool)]) {
        if let Some(&(_, level)) =
            changes.iter().rev().find(|(pin, _)| *pin == self.part.cs)
        {
            self.selected = !level;
        }
    }

    /// The converter drives MISO only while selected; otherwise the line
    /// stays high. Past the frame's four bytes the model sends ones.
    fn spi_transfer(&mut self, host: u8, _tx: &[u8], rx_len: usize) -> Vec<u8> {
        let mut converter = self.converter.0.borrow_mut();
        if host != self.part.host {
            return vec![0xff; rx_len];
        }
        if !self.selected {
            converter.missed += 1;
            return vec![0xff; rx_len];
        }
        converter.frames += 1;
        let frame = converter.reading.frame(converter.fault);
        frame
            .into_iter()
            .chain(iter::repeat(0xff))
            .take(rx_len)
            .collect()
    }
}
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
/// The probe goes into a hot-air stream after the second reading, comes
/// unplugged after the fourth, and is back after the sixth.
#[test]
fn the_thermocouple_is_read_by_dma_on_both_chips() -> Result<(), Box<dyn Error>> {
    let celsius = Temperature::from_centi;
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch24-board-models", "ch24_thermocouple")?;
        let board = ThermocoupleBoard::new();
        let converter = board.converter();
        let mut sim = Sim::builder(&firmware)
            .board(Board::None) // a bare module: the flash, nothing else
            .board_model(board)
            .boot()?;
        sim.run_until_console("reading 2:", seconds(5))?;
        converter.measure(celsius(41_225), celsius(2456));
        sim.run_until_console("reading 4:", seconds(2))?;
        converter.fail(Some(max31855::Fault::Open));
        sim.run_until_console("reading 6:", seconds(2))?;
        converter.fail(None);
        converter.measure(celsius(39_850), celsius(2512));
        sim.run_until_console("ch24_thermocouple: done", seconds(2))?;
        // Eight reads, each a transaction with chip select low.
        assert_eq!((converter.frames(), converter.missed()), (8, 0));
        golden::check(
            &golden_file("ch24_thermocouple_probe", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
```

```text
ch24_thermocouple: on the esp32s3
thermocouple: MAX31855 on SPI2 with DMA, SCLK GPIO 12, MISO GPIO 13, CS GPIO 10
reading 1: probe 23.00 °C, cold junction 23.00 °C
reading 2: probe 23.00 °C, cold junction 23.00 °C
reading 3: probe 412.25 °C, cold junction 24.56 °C
reading 4: probe 412.25 °C, cold junction 24.56 °C
reading 5: the thermocouple is open: unplugged or broken
reading 6: the thermocouple is open: unplugged or broken
reading 7: probe 398.50 °C, cold junction 25.12 °C
reading 8: probe 398.50 °C, cold junction 25.12 °C
ch24_thermocouple: done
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
/// The heater rig of the socket board (S3): a TMP05 probe whose pulses come
/// in on one pin, a heater the chip switches through a MOSFET, a thermal
/// cutout, a switch on the heater block that opens when it overheats, and a
/// serial line to a bench computer on UART1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaterRig {
    /// The probe's output.
    pub probe: u8,
    /// The heater's gate, on while high.
    pub heater: u8,
    /// The cutout: closed, it holds the line low; open, the chip's pull-up
    /// takes it high.
    pub cutout: u8,
    /// UART1's TX: the chip's answers, to the bench computer.
    pub terminal_tx: u8,
    /// UART1's RX: the bench computer's commands.
    pub terminal_rx: u8,
}

pub const HEATER_RIG: HeaterRig = HeaterRig {
    probe: 18,
    heater: 5,
    cutout: 6,
    terminal_tx: 17,
    terminal_rx: 21,
};

/// The serial line's speed, on both ends.
pub const TERMINAL_BAUD: u32 = 115_200;

impl HeaterRig {
    /// Checks the pins a program took, `taken`, against the rig's wiring.
    pub fn check_pins(&self, taken: &HeaterRig) -> Result<(), PinMismatch> {
        check(
            "heater rig",
            [
                ("the probe", self.probe, taken.probe),
                ("the heater", self.heater, taken.heater),
                ("the cutout", self.cutout, taken.cutout),
                ("the terminal's TX", self.terminal_tx, taken.terminal_tx),
                ("the terminal's RX", self.terminal_rx, taken.terminal_rx),
            ],
        )
    }
}
```

The firmware decodes a period with the datasheet's formula, in integers and rounded to
a hundredth of a degree:

```rust
/// The TMP05's transfer function, from its datasheet: the temperature in °C
/// is `OFFSET - SLOPE * TH / TL`.
pub const TMP05_OFFSET: i64 = 421;
pub const TMP05_SLOPE: i64 = 751;

/// The range the TMP05 measures, in hundredths of a degree: −40 to 150 °C.
const RANGE: core::ops::RangeInclusive<i64> = -4000..=15_000;

/// A pulse that is no TMP05 reading: a line stuck high or low gives no pulse
/// at all, and noise gives one outside the part's range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfRange {
    pub high_micros: u64,
    pub low_micros: u64,
}

impl fmt::Display for OutOfRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a pulse no TMP05 sends: {} us high, {} us low",
            self.high_micros, self.low_micros
        )
    }
}

impl core::error::Error for OutOfRange {}

/// The temperature one period of the TMP05's output stands for: high for
/// `high_micros`, then low for `low_micros`.
pub fn tmp05(high_micros: u64, low_micros: u64) -> Result<Temperature, OutOfRange> {
    let error = OutOfRange {
        high_micros,
        low_micros,
    };
    let (Ok(high), Ok(low)) = (i64::try_from(high_micros), i64::try_from(low_micros))
    else {
        return Err(error);
    };
    if low == 0 {
        return Err(error);
    }
    // In hundredths, rounded to the nearest: 100 * (421 - 751 * TH / TL).
    let scaled = TMP05_SLOPE * 100 * high;
    let centi = TMP05_OFFSET * 100 - (scaled + low / 2) / low;
    if !RANGE.contains(&centi) {
        return Err(error);
    }
    i32::try_from(centi)
        .map(Temperature::from_centi)
        .map_err(|_| error)
}
```

`ch24_heater` holds the block at 45 °C with an on-off thermostat: Chapter 6's
`Threshold` turned around, so that its "too hot" switches the heater off, and its
hysteresis keeps the heater from switching at every reading near the setpoint.

```rust
/// An on-off thermostat: Chapter 6's alarm with hysteresis, turned around. The
/// alarm's "too hot" is the heater's "off", and the gap between the limits
/// keeps the heater from switching on every reading near the setpoint.
#[derive(Clone, Debug)]
pub struct Thermostat {
    too_hot: Threshold,
}

impl Thermostat {
    /// Heats until the temperature rises above `off_above`, and starts again
    /// once it falls below `on_below`.
    pub fn new(
        on_below: Temperature,
        off_above: Temperature,
    ) -> Result<Self, InvalidLimits> {
        Threshold::new(off_above, on_below).map(|too_hot| Self { too_hot })
    }

    /// Whether the heater should be on now.
    pub fn heating(&self) -> bool {
        !self.too_hot.is_raised()
    }

    /// Feeds a reading; the heater's new state if it changes.
    pub fn update(&mut self, temperature: Temperature) -> Option<bool> {
        self.too_hot
            .update(temperature)
            .map(|transition| transition == Transition::Cleared)
    }
}
```

A task times the probe's pulses with GPIO edge interrupts and Embassy's `Instant`, at
a microsecond's resolution, and sends each period's temperature to `main`:

```rust
/// Times the probe's pulses and passes the readings on: one a period, from
/// the rising edge that starts it to the next.
#[embassy_executor::task]
async fn probe(mut line: Input<'static>) {
    // The probe runs whether or not anyone listens: start at a period's start.
    line.wait_for_rising_edge().await;
    let mut rose = Instant::now();
    loop {
        line.wait_for_falling_edge().await;
        let fell = Instant::now();
        line.wait_for_rising_edge().await;
        let next = Instant::now();
        match tmp05((fell - rose).as_micros(), (next - fell).as_micros()) {
            Ok(temperature) => READINGS.send(temperature).await,
            Err(error) => println!("probe: {error}"),
        }
        rose = next;
    }
}
```

`main` switches the heater, never heats without a reading for half a second, and stops
at once if the cutout opens. A silent probe switches the heater off but leaves the
thermostat as it was, so the first reading after it switches the heater on again if
the block still needs heat, as the first reading of the run does:

```rust
let mut thermostat =
    Thermostat::new(Temperature::from_centi(4450), Temperature::from_centi(4550))
        .expect("the limits are in order");
let start = Instant::now();
let mut heating_since: Option<Instant> = None;
let mut heated = Duration::from_ticks(0);
let mut switches = 0;
let mut readings = 0u32;
while start.elapsed() < RUN {
    let Ok(temperature) = with_timeout(SILENT, READINGS.receive()).await else {
        // Never heat blind. The thermostat keeps its state, so the heater
        // goes on again at the next reading if the block still needs heat.
        rig.heater.set_low();
        if let Some(since) = heating_since.take() {
            heated += Instant::now() - since;
            switches += 1;
        }
        println!("probe silent: heater off");
        continue;
    };
    if rig.cutout.is_high() {
        rig.heater.set_low();
        println!("cutout open at {temperature}: heater off");
        break;
    }
    // A heater that is off while the thermostat wants heat goes on: at the
    // first reading if the block is cold, and after a silent probe.
    let switched = thermostat
        .update(temperature)
        .or((heating_since.is_none() && thermostat.heating()).then_some(true));
    let now = Instant::now();
    let at = Seconds((now - start).as_millis());
    match switched {
        Some(true) => {
            rig.heater.set_high();
            heating_since = Some(now);
            switches += 1;
            println!("{at}: heater on at {temperature}");
        }
        Some(false) => {
            rig.heater.set_low();
            if let Some(since) = heating_since.take() {
                heated += now - since;
            }
            switches += 1;
            println!("{at}: heater off at {temperature}");
        }
        None if readings.is_multiple_of(10) => println!("{at}: {temperature}"),
        None => {}
    }
    let heating = heating_since.is_some();
    STATUS.lock(|status| {
        status.set(Some(Status {
            temperature,
            heating,
        }))
    });
    readings += 1;
}
rig.heater.set_low();
if let Some(since) = heating_since {
    heated += Instant::now() - since;
}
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
/// The longest command line the terminal takes, without its line ending.
pub const LINE: usize = 32;

/// What a bench computer can ask the rig over its serial line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// The latest reading and the heater's state.
    Status,
}

/// A line that is no command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineError {
    Unknown,
    TooLong,
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "unknown command",
            Self::TooLong => "line too long",
        })
    }
}

impl core::error::Error for LineError {}

/// The terminal's side of the serial line: gathers bytes into lines, one
/// command a line, and ends each line at `\n` (a `\r` before it is ignored).
#[derive(Clone, Debug, Default)]
pub struct Terminal {
    line: heapless::String<LINE>,
    overflowed: bool,
}

impl Terminal {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one byte; at the end of a line, the command it held. An empty
    /// line is no command and gets no answer.
    pub fn push(&mut self, byte: u8) -> Option<Result<Command, LineError>> {
        match byte {
            b'\r' => None,
            b'\n' => {
                let command = match (self.overflowed, self.line.trim()) {
                    (true, _) => Some(Err(LineError::TooLong)),
                    (false, "") => None,
                    (false, "status") => Some(Ok(Command::Status)),
                    (false, _) => Some(Err(LineError::Unknown)),
                };
                self.line.clear();
                self.overflowed = false;
                command
            }
            _ => {
                // Bytes past the limit are dropped; the line is refused whole.
                self.overflowed |= self.line.push(char::from(byte)).is_err();
                None
            }
        }
    }
}

/// The rig's state, as the terminal reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub temperature: Temperature,
    pub heating: bool,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let heater = if self.heating { "on" } else { "off" };
        write!(f, "{}, heater {heater}", self.temperature)
    }
}
```

The firmware starts UART1 with the rest of the rig, at 115,200 baud and otherwise
esp-hal's defaults (eight data bits, no parity, one stop bit), and a task answers on
it. `read_async` returns as soon as the buffer is full or the line has gone quiet for
the UART's receive timeout (by esp-hal's default, ten characters' time), with however
few bytes have come; `write_all` comes from embedded-io-async's `Write` trait, as for
Chapter 18's sockets, and writes an answer to its end:

```rust
/// Answers the bench computer on UART1: one line for each command line.
#[embassy_executor::task]
async fn terminal(mut uart: Uart<'static, Async>) {
    let mut terminal = Terminal::new();
    let mut received = [0; 16];
    loop {
        let count = match uart.read_async(&mut received).await {
            Ok(count) => count,
            Err(error) => {
                println!("terminal: {error}");
                continue;
            }
        };
        for command in received[..count].iter().filter_map(|&b| terminal.push(b)) {
            let mut answer = heapless::String::<64>::new();
            // 64 bytes hold every answer, so the writes cannot run out of room.
            let _ = match command {
                Ok(Command::Status) => match STATUS.lock(Cell::get) {
                    Some(status) => writeln!(answer, "{status}"),
                    None => writeln!(answer, "no reading yet"),
                },
                Err(error) => writeln!(answer, "error: {error}"),
            };
            if let Err(error) = uart.write_all(answer.as_bytes()).await {
                println!("terminal: {error}");
            }
        }
    }
}
```

### The peer

`lab-heater` is a host crate, a library with a small binary. The block is a thermal
model: the heater's power flows in, a loss proportional to the difference with the
room flows out, and the probe follows the block with a lag of half a second.

```rust
/// The room, in °C.
pub const AMBIENT: f64 = 22.0;
/// The block's heat capacity, in joules per kelvin: about 11 g of aluminum.
pub const HEAT_CAPACITY: f64 = 10.0;
/// The heater's power while it is on, in watts.
pub const HEATER_WATTS: f64 = 30.0;
/// What the block loses to the room, in watts per kelvin above it.
pub const LOSS: f64 = 0.15;
/// How slowly the probe follows the block: the time constant of its lag.
pub const PROBE_LAG: Duration = Duration::from_millis(500);
/// The cutout opens when the block reaches this, in °C, and stays open.
pub const CUTOUT: f64 = 60.0;
/// The model's time step: 1 ms.
pub const STEP: Duration = Duration::from_millis(1);
```

```rust
/// The block's state. Time is emulated time since power-on; the model moves
/// in steps of [`STEP`], with sums and products only, so a run repeats to the
/// last bit on any host.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    now: Duration,
    /// The block's temperature and the probe's, in °C.
    block: f64,
    probe: f64,
    /// What the chip drives on the heater's gate.
    gate: bool,
    cutout_open: bool,
    fault: Fault,
}

impl Block {
    /// A block at room temperature, heater off, cutout closed.
    pub fn new(fault: Fault) -> Self {
        Self {
            now: Duration::ZERO,
            block: AMBIENT,
            probe: AMBIENT,
            gate: false,
            cutout_open: false,
            fault,
        }
    }

    /// What is wrong with the rig.
    pub fn fault(&self) -> Fault {
        self.fault
    }

    /// Whether the heater heats: its gate is on (or its MOSFET is stuck), and
    /// the cutout is closed.
    pub fn heating(&self) -> bool {
        (self.gate || self.fault == Fault::StuckOn) && !self.cutout_open
    }

    /// Runs the model up to `t`, in whole steps.
    pub fn run_until(&mut self, t: Duration) {
        let dt = STEP.as_secs_f64();
        let lag = PROBE_LAG.as_secs_f64();
        while self.now + STEP <= t {
            let power = if self.heating() { HEATER_WATTS } else { 0.0 };
            let flow = power - LOSS * (self.block - AMBIENT);
            self.block += flow / HEAT_CAPACITY * dt;
            self.probe += (self.block - self.probe) / lag * dt;
            self.now += STEP;
        }
    }

    /// The chip drives the heater's gate from `t` on.
    pub fn set_gate(&mut self, t: Duration, on: bool) {
        self.run_until(t);
        self.gate = on;
    }

    /// Opens the cutout if the block has reached [`CUTOUT`]; true if it
    /// opened now.
    pub fn check_cutout(&mut self) -> bool {
        let opens = !self.cutout_open && self.block >= CUTOUT;
        self.cutout_open |= opens;
        opens
    }

    /// What the probe reads, in °C.
    pub fn probe(&self) -> f64 {
        self.probe
    }

    /// The block's own temperature, in °C.
    pub fn temperature(&self) -> f64 {
        self.block
    }
}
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
/// The rig speaks first at once, to drive its lines. It watches the
/// heater's gate and listens to UART1, but answers nothing the chip does,
/// so it names no latency: what the gate does shows in the probe's next
/// edge, and the bench computer sends its commands at times of its own,
/// both of which the rig names anyway.
fn hello(&self, hello: &Value) -> Result<Value, PeerError> {
    if hello["version"].as_u64() != Some(VERSION) {
        return Err(PeerError::Protocol(format!(
            "the emulator speaks version {}, the rig {VERSION}",
            hello["version"]
        )));
    }
    Ok(json!({
        "type": "hello",
        "version": VERSION,
        "name": "lab-heater",
        "quiet_until": 0,
        "latency": null,
        "uarts": [TERMINAL_PORT],
        "gpio": [HEATER_RIG.heater],
    }))
}
```

The bench computer is a schedule in the same crate: three requests for the status, and
one command the rig does not know.

```rust
/// The UART the bench computer's line reaches on the chip.
pub const TERMINAL_PORT: u8 = 1;

/// What the bench computer sends the rig over the serial line, and when: the
/// rig's status three times, and once a command the rig does not know.
pub const BENCH: [(Duration, &str); 4] = [
    (Duration::from_secs(5), "status\n"),
    (Duration::from_secs(10), "status\n"),
    (Duration::from_millis(12_500), "temp?\n"),
    (Duration::from_secs(15), "status\n"),
];
```

At each sync the rig sends every edge due by then, each stamped with its own time, and
every command due by then as `uart_rx`: bytes on the line into GPIO 21 at 115,200 baud,
the first starting at the command's time. Its `quiet_until` is the earlier of the next
edge and the next command. Before each edge it runs the block up to the edge's time,
applying the heater's changes at the times the chip made them:

```rust
/// Emulated time has reached `now`: every edge of the probe's output due
/// by then, each stamped with its own time; the cutout, checked at the
/// start of each period; and when the rig will speak next.
fn sync(&mut self, now: Duration) -> Vec<Value> {
    self.summary.syncs += 1;
    let mut out = Vec::new();
    if !self.started {
        // The cutout is closed and holds its line low; so is the probe's.
        out.push(drive(now, HEATER_RIG.cutout, false));
        out.push(drive(now, HEATER_RIG.probe, false));
        self.started = true;
    }
    while self.next_edge <= now {
        let at = self.next_edge;
        self.follow_gate(at);
        if self.rising
            && let Some(end) = self.silent_until(at)
        {
            // A silent probe leaves its line low until it reads again.
            self.next_edge = end;
            continue;
        }
        if self.rising {
            if self.block.check_cutout() {
                // Open, it lets the chip's pull-up take the line high.
                out.push(json!({"type": "release", "t": nanos(at),
                                "pin": HEATER_RIG.cutout}));
                self.summary.cutout_opened = Some(at);
            }
            self.next_edge = at + high_time(self.block.probe());
            self.summary.readings += 1;
        } else {
            self.next_edge = at + LOW_TIME;
        }
        out.push(drive(at, HEATER_RIG.probe, self.rising));
        self.rising = !self.rising;
    }
    while let Some(&(at, command)) = BENCH.get(self.sent)
        && at <= now
    {
        out.push(json!({"type": "uart_rx", "t": nanos(at),
                        "pin": HEATER_RIG.terminal_rx, "baud": TERMINAL_BAUD,
                        "data": hex(command.as_bytes())}));
        self.sent += 1;
    }
    self.follow_gate(now);
    let next_command = BENCH.get(self.sent).map(|&(at, _)| at);
    let quiet_until =
        next_command.map_or(self.next_edge, |at| at.min(self.next_edge));
    out.push(json!({"type": "done", "quiet_until": nanos(quiet_until)}));
    out
}
```

```rust
/// The TMP05's high time at `celsius`: its transfer function, `T = 421 - 751
/// * TH / TL`, solved for TH, to the nanosecond.
pub fn high_time(celsius: f64) -> Duration {
    let ratio = (TMP05_OFFSET as f64 - celsius) / TMP05_SLOPE as f64;
    let nanos = (LOW_TIME.as_nanos() as f64 * ratio).round();
    // The part's range, -40 to 150 °C, gives high times of 47 to 27 ms.
    Duration::from_nanos(nanos as u64)
}
```

What the chip writes on UART1 comes back as `uart_tx`, with the time its first byte
went into the TX FIFO (`t`) and the time its last one did (`t_end`). The rig keeps the
bytes until a line ends, and the line with the time it ended:

```rust
/// The chip wrote to UART1: part of an answer, or the end of one.
fn uart_tx(&mut self, message: &Value) -> Result<(), PeerError> {
    let written = time(message, "t_end")?;
    let data = message["data"]
        .as_str()
        .ok_or_else(|| PeerError::Protocol("uart_tx without data".into()))?;
    for byte in unhex(data)? {
        if byte == b'\n' {
            let answer = String::from_utf8_lossy(&self.line).into_owned();
            self.summary.answers.push((written, answer));
            self.line.clear();
        } else {
            self.line.push(byte);
        }
    }
    Ok(())
}
```

The peer and the firmware share the TMP05's constants from the logic crate, and the
heater's pins from the wiring, so the two sides of the socket cannot disagree about
them either. `serve` reads lines, hands each to the rig, and writes its answers:

```rust
/// Serves one run: reads the emulator's messages from `input`, one a line,
/// and writes the rig's answers to `output`, until the emulator stops or
/// closes the connection.
pub fn serve(
    input: impl BufRead,
    mut output: impl Write,
    rig: &mut Rig,
) -> Result<(), PeerError> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = serde_json::from_str(&line)?;
        let Some(answer) = rig.handle(&message)? else {
            break;
        };
        for reply in &answer {
            serde_json::to_writer(&mut output, reply)?;
            output.write_all(b"\n")?;
        }
        if !answer.is_empty() {
            output.flush()?;
        }
    }
    Ok(())
}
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
ch24_heater: on the esp32s3
0.1 s: heater on at 22.00 °C
1.2 s: 23.82 °C
2.4 s: 27.07 °C
3.5 s: 30.41 °C
4.7 s: 33.69 °C
5.9 s: 36.92 °C
7.0 s: 40.08 °C
8.1 s: 43.18 °C
9.1 s: heater off at 45.60 °C
9.3 s: 46.17 °C
10.4 s: 46.82 °C
11.6 s: 46.51 °C
12.7 s: 46.10 °C
13.8 s: 45.69 °C
15.0 s: 45.29 °C
16.1 s: 44.90 °C
17.3 s: 44.51 °C
17.4 s: heater on at 44.46 °C
18.4 s: heater off at 45.60 °C
19.5 s: 46.62 °C
ch24_heater: done, 175 readings, heater on 49 % of the time, 4 switches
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
/// A socket for one run's peer, in the system's temporary folder, and the
/// peer serving its rig from a thread. The thread hands the rig back when
/// the run is over, so the test can look at what the rig saw.
fn heater_peer(name: &str, fault: Fault) -> io::Result<(PathBuf, JoinHandle<Rig>)> {
    let socket = env::temp_dir().join(format!("ch24-{name}-{}.sock", process::id()));
    // A socket left from an interrupted run would refuse the bind.
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let peer = thread::spawn(move || {
        let mut rig = Rig::new(fault);
        let (stream, _) = listener.accept().expect("esp32sim connects");
        let input = BufReader::new(stream.try_clone().expect("a second handle"));
        serve(input, stream, &mut rig).expect("the run follows the protocol");
        rig
    });
    Ok((socket, peer))
}
```

```rust
/// The heater program on the S3 with its rig in another process, reached
/// through esp32sim's socket board as the command line reaches it.
#[test]
fn the_thermostat_holds_the_block_near_45_degrees() -> Result<(), Box<dyn Error>> {
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "ch24-board-models", "ch24_heater")?;
    let (socket, peer) = heater_peer("heater", Fault::None)?;
    let board = SocketBoard::connect(
        &Endpoint::Unix(socket.clone()),
        chip.soc_name(),
        chip.board_clock_hz(),
    )?;
    let mut sim = Sim::builder(&firmware).board_model(board).boot()?;
    sim.run_until_console("ch24_heater: done", seconds(30))?;
    let lines = sim.program_lines();
    // The end of the run: the board tells the peer to stop.
    drop(sim);
    let rig = peer.join().map_err(|_| "the peer panicked")?;
    fs::remove_file(socket)?;

    // The rig saw every switch the program reports, and nothing opened the
    // cutout.
    let switches = lines.iter().filter(|l| l.contains(": heater o")).count();
    assert_eq!(rig.summary().gate.len(), switches);
    assert_eq!(rig.summary().cutout_opened, None);
    // After the first time it reaches 45.5 °C, the block stays within 2 °C.
    let block = rig.block().temperature();
    assert!((43.5..47.5).contains(&block), "{block}");
    golden::check(&golden_file("ch24_heater", chip), &lines)?;
    // The bench computer got an answer to each command within 2 ms: a
    // command's seven bytes take 0.6 ms on the line at 115,200 baud, and the
    // UART's receive timeout 0.9 ms more.
    let answers = &rig.summary().answers;
    let said: Vec<&str> = answers.iter().map(|(_, line)| line.as_str()).collect();
    assert_eq!(
        said,
        [
            "34.34 °C, heater on",
            "46.76 °C, heater off",
            "error: unknown command",
            "45.33 °C, heater off",
        ]
    );
    for (&(asked, _), &(answered, _)) in BENCH.iter().zip(answers) {
        assert!(answered - asked < Duration::from_millis(2), "{answered:?}");
    }
    Ok(())
}
```

The console is the same as the command line's, line for line, and the test checks it
against the same lines. It also checks what only the peer knows: the rig saw as many
gate changes as the program reports switches, the block itself, not the probe, ends
within the band, and the bench computer got the four answers it should have, each
within 2 ms of its command.

A second test breaks the rig. With `Fault::StuckOn` the heater's MOSFET has failed
short, and the heater stays on whatever the chip says:

```rust
/// A heater whose MOSFET fails short: the program switches it off at 45.5 °C,
/// the block heats on, and the cutout opens at 60 °C, which the program sees.
#[test]
fn a_stuck_heater_trips_the_cutout() -> Result<(), Box<dyn Error>> {
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "ch24-board-models", "ch24_heater")?;
    let (socket, peer) = heater_peer("stuck", Fault::StuckOn)?;
    let board = SocketBoard::connect(
        &Endpoint::Unix(socket.clone()),
        chip.soc_name(),
        chip.board_clock_hz(),
    )?;
    let mut sim = Sim::builder(&firmware).board_model(board).boot()?;
    let opened = sim.run_until_console("cutout open at", seconds(30))?;
    sim.run_until_console("ch24_heater: done", seconds(1))?;
    let lines = sim.program_lines();
    drop(sim);
    let rig = peer.join().map_err(|_| "the peer panicked")?;
    fs::remove_file(socket)?;

    let tripped = rig
        .summary()
        .cutout_opened
        .ok_or("the cutout stayed closed")?;
    // The program looks at the cutout with each reading; the edge that opened
    // it ended a period, so it sees it almost at once.
    assert!(opened > tripped && opened - tripped < Duration::from_millis(200));
    golden::check(&golden_file("ch24_heater_stuck", chip), &lines)?;
    Ok(())
}
```

```text
8.1 s: 43.50 °C
8.9 s: heater off at 45.63 °C
9.3 s: 46.53 °C
10.4 s: 49.50 °C
11.6 s: 52.41 °C
12.7 s: 55.26 °C
13.8 s: 58.06 °C
cutout open at 58.61 °C: heater off
ch24_heater: done, 122 readings, heater on 62 % of the time, 2 switches
```

The cutout opened when the block reached 60 °C, at 14.096 s, at the start of a period
of the probe. The same edge ended the period before, so a reading arrived with it,
and the program, which looks at the cutout with every reading, saw it within a
millisecond, while the lagging probe still said 58.61 °C. It is a test that
would be hard to run on a bench, where the fault means a burnt heater.

A third test takes the probe away. With `Fault::ProbeSilent` the probe sends nothing
from 3 s to 4 s, as a loose connector would, and its line stays low:

```rust
/// A probe that goes quiet for a second while the block heats: the program
/// switches the heater off, on again once readings come back, and the block
/// still reaches its setpoint.
#[test]
fn a_silent_probe_stops_the_heater_until_it_reads_again() -> Result<(), Box<dyn Error>>
{
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "ch24-board-models", "ch24_heater")?;
    let (socket, peer) = heater_peer("silent", Fault::ProbeSilent)?;
    let board = SocketBoard::connect(
        &Endpoint::Unix(socket.clone()),
        chip.soc_name(),
        chip.board_clock_hz(),
    )?;
    let mut sim = Sim::builder(&firmware).board_model(board).boot()?;
    sim.run_until_console("ch24_heater: done", seconds(30))?;
    let lines = sim.program_lines();
    drop(sim);
    let rig = peer.join().map_err(|_| "the peer panicked")?;
    fs::remove_file(socket)?;

    // The gate went low during the silence and high again after it.
    let gate = &rig.summary().gate;
    let off = gate
        .iter()
        .position(|&(at, on)| !on && SILENCE.contains(&at))
        .ok_or("the heater stayed on while the probe was silent")?;
    let (back_on, _) = gate[off..]
        .iter()
        .find(|&&(_, on)| on)
        .ok_or("the heater never came back on")?;
    assert!(*back_on > SILENCE.end, "{back_on:?}");
    // The thermostat went on to switch the heater off at its setpoint.
    assert!(
        lines.iter().any(|l| l.contains("heater off at 45.")),
        "{lines:?}"
    );
    golden::check(&golden_file("ch24_heater_silent", chip), &lines)?;
    Ok(())
}
```

```text
2.4 s: 27.07 °C
probe silent: heater off
probe silent: heater off
probe: a pulse no TMP05 sends: 39696 us high, 1047597 us low
4.1 s: heater on at 31.14 °C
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
