# Chapter 3 · Pins, Peripherals and Ownership

Every Rust programmer has written a program in which two parts of the code wanted the
same thing at the same time, and the compiler said no. On a desktop that thing is a
`Vec` or a file handle. On a microcontroller it is a pin, a timer or a serial port, and
sharing one by accident is worse than a crash: two drivers that write the same
registers do not fail, they make the hardware do something neither of them meant. A
pin that one part of your program set up as an output and another part reconfigured as
an input simply stops driving its LED, and nothing tells you why.

esp-hal answers this with the tool Rust already gives you: ownership. `esp_hal::init`
returns one value per peripheral and per pin, and it returns them only once. To make a
pin an output, you move it into an `Output` driver, and from then on no other code can
reconfigure it, because no other code has it. The compiler, not a code review, rules
out the bug.

This chapter rebuilds the blinky you know on top of that idea, on both chips, and then
reads a button the simple way: in a loop, as fast as the core can spin. Both work. Both
also keep the core busy every cycle of the run, and the emulator lets you count those
cycles. Keep that cost in mind; Chapters 4 and 5 are about removing it.

**In this chapter you will learn:**

- why `esp_hal::init` hands out every peripheral exactly once, and what moving a pin
  means
- how drivers take ownership of pins, and how `reborrow` lends a pin for a while
  instead
- GPIO output and input in esp-hal 1.x: `Output`, `Input`, their configurations,
  pulls, drive strength, and `Flex` for a pin that is both
- how to read a board's pinout and keep it in one module of named pins
- what busy waiting with `Delay` costs, measured in the emulator
- how to poll a button and debounce it by hand
- how to press buttons from an esp32sim script, and how to watch a pin with `--vcd`
  and `--buslog`

## One value per peripheral

Start where `ch01_hello` left off. Its first line in `main` called `esp_hal::init` and
threw the result away. This chapter's program keeps it:

```rust
let peripherals =
    esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
let mut pins = board::Pins::from(peripherals);
```

`esp_hal::init` configures the CPU clock, turns off the watchdog timers the ROM and the
bootloader left running, sets up the time base that `Instant::now()` reads, and returns
a `Peripherals` struct. That struct has one public field per peripheral of the chip,
named as in Espressif's reference manual: `GPIO0` to `GPIO48` on the S3 (there is no
GPIO 22 to 25), `GPIO0` to `GPIO61` on the S31 (without 29 and 41), `IO_MUX`,
`TIMG0`, `SYSTIMER`, `UART0`, `I2C0`, `SPI2` and many more. Each field has its own
type, with the same name as the field.

What is in one of those values? Nothing at all. esp-hal generates every peripheral type
from the same macro, and stripped of attributes and methods, each looks like this:

```rust
// The shape esp-hal 1.2.3 generates for every peripheral (src/peripherals/mod.rs).
pub struct GPIO21<'a> {
    _marker: core::marker::PhantomData<&'a mut ()>,
}
```

A `GPIO21` is a zero-sized value. It costs no memory, and moving it costs no
instruction. Its whole job is to exist once, so that the code holding it is the only
code that can use GPIO 21, and its type says which pin it is. The type implements
neither `Copy` nor `Clone`, so a value can move but never multiply. The lifetime
parameter `'a`, with the `PhantomData<&'a mut ()>`, lets a value stand for an exclusive
borrow of the pin that ends when `'a` does, which `reborrow` uses later in this
chapter. The fields of `Peripherals` are all `'static`: they own their peripheral for
the rest of the program.

Uniqueness is enforced at run time too. `esp_hal::init` calls an internal
`Peripherals::take()`, which sets a flag the first time and panics with `init called
more than once!` the second time. So there is one `Peripherals` per program, and one
`GPIO21` in it.

### Why a singleton

The hardware exists once, so its handle should too. If any function could conjure a
`GPIO21` whenever it liked, two of them could configure the pin at the same time: one
as an output for an LED, the other as an input for a button. Each driver would be
correct on its own, and the program would be wrong. By making the handle a value that
exists once and can only move, esp-hal turns "who may touch this pin?" into "who owns
this value?", a question the compiler answers for you.

You have met the same idea on a desktop. A `File` is a handle to a resource the
operating system tracks, and a `MutexGuard` proves that you hold a lock. Here no
operating system tracks anything: the value is the only record, and the type system
is the only enforcement. That is enough, because the compiler sees the whole program.

### Moving fields out

Taking a peripheral out of `Peripherals` is an ordinary partial move. This program
keeps the pins it needs in a small struct of its own, built by a `From` conversion
that moves two fields out (the S3's version; the S31's comes later in the chapter):

```rust
impl From<Peripherals> for Pins {
    fn from(peripherals: Peripherals) -> Self {
        Self {
            indicator: peripherals.GPIO21.into(),
            button: peripherals.GPIO17.into(),
        }
    }
}
```

`peripherals.GPIO21` moves the pin out of the struct, and `.into()` turns it into an
`AnyPin`, which comes up again in a moment. The other fields stay where they are; had
the function needed `TIMG0` too, it could move that out as well. When `from` returns,
whatever is left of `peripherals` is dropped. Dropping a zero-sized value does nothing
at run time, but the values are gone: no safe code can get them back. A program that
needs a peripheral takes it at the start, where you can see it.

Try to use a pin twice, and the compiler stops you with the error you know from
`String`s and `Vec`s. Here is what it said when the author added two such lines to
this chapter's program, on purpose (an excerpt of a real build for the S31):

```text
error[E0382]: use of moved value: `peripherals.GPIO8`
    |     let mut pins = board::Pins::from(peripherals);
    |                                      ----------- value moved here
    |     let _led = Output::new(peripherals.GPIO8, Level::Low, OutputConfig::default());
    |                            ^^^^^^^^^^^^^^^^^ value used here after move

error[E0382]: use of moved value: `pins.button`
    |     let button = Input::new(pins.button, InputConfig::default().with_pull(Pull::Up));
    |                             ----------- value moved here
    |     let _again = Input::new(pins.button, InputConfig::default());
    |                             ^^^^^^^^^^^ value used here after move
```

The first error is the board struct doing its job: `GPIO8` went into `Pins` together
with the whole `Peripherals` value, so `main` cannot also make it an output. The second
is a pin that already belongs to a driver.

There is an escape hatch. Every peripheral type, and `Peripherals` itself, has an
`unsafe fn steal()` that creates a value out of thin air, and its safety contract says
what you would expect: the caller must ensure that only one instance is used at a time.
Drivers inside esp-hal use it where they must; the book's programs never do.

## Drivers that consume pins

A *driver* in esp-hal is a struct that holds the peripherals it uses and offers the
operations that make sense for them. The GPIO output driver's constructor has this
signature in esp-hal 1.2.3:

```rust
impl<'d> Output<'d> {
    pub fn new(pin: impl OutputPin + 'd, initial_level: Level, config: OutputConfig) -> Self
}
```

It takes the pin by value, so the pin is gone from the caller. It accepts any type that
implements `OutputPin`, which every GPIO that can drive a level does, and `AnyPin` too.
The `'d` ties the driver to the pin's lifetime: an `Output<'static>` made from a
`'static` pin lives as long as you like, while an `Output` made from a borrowed pin
must be gone before the borrow ends. The constructor sets the output level before it
enables the output driver, so the pin never shows a level you did not ask for.

What you get back has `set_high`, `set_low`, `set_level`, `toggle`, and
`output_level`, which reads back the level you set. The input driver, `Input`, has
`is_high`, `is_low` and `level`, which read the pin. Neither has the other's methods.
There is no way to call `set_high` on a pin you never made an output, and no way to
make a pin an output twice, because the first `Output::new` took it.

That is the idea behind the word *typestate*: what you may do with a value depends on
its type, and the type changes when the value moves. A `GPIO21` can become an `Output`
or an `Input`; an `Output` can toggle; an `Input` can be read. Each step consumes the
previous value, so the old view of the pin cannot linger.

### `AnyPin`: one type for every pin

Each pin has its own type, `GPIO17`, `GPIO21` and so on, which is precise but awkward
when you want to store "the indicator pin" in a struct whose pin differs between two
boards. `AnyPin` erases the number from the type: `peripherals.GPIO21.into()` (or
`.degrade()`) gives an `AnyPin<'static>` that remembers the number at run time. In
esp-hal 1.2.3 an `AnyPin` is one byte, the pin's number, plus the same lifetime marker,
and `Output`, `Input` and `Flex` wrap one each. A pin driver is one byte of RAM.

> [!NOTE]
> **Changed in esp-hal 1.x:** Older tutorials create an `Io` from `peripherals.GPIO`
> and `peripherals.IO_MUX`, take pins from `io.pins`, and change their mode with
> methods such as `into_push_pull_output()`, with the mode as a type parameter of the
> pin. In 1.x a pin goes straight into `Output::new` or `Input::new`, the
> configuration is a value (`OutputConfig`, `InputConfig`), and `Io::new` takes only
> `IO_MUX`, for GPIO interrupts (Chapter 4).

## Lending a pin with `reborrow`

Moving is not the only option. Sometimes you want a driver for a while and the pin back
afterward: to test a pin at start-up, to bit-bang a reset sequence before handing the
pin to a peripheral, or to switch a pin between two roles. Every peripheral type has a
method for that, and so does `AnyPin`:

```rust
pub fn reborrow(&mut self) -> GPIO21<'_>
```

It takes `&mut self` and returns a new value of the same type whose lifetime is the
borrow's. You pass that to a driver; the driver's lifetime parameter becomes the
borrow's; and while the driver exists, the borrow checker treats the original as
mutably borrowed, so nobody can move it or reborrow it again. When the driver is
dropped, the borrow ends and the pin is yours again. It is the same mechanism as
passing `&mut v` to a function instead of `v`, with the borrow carried inside a value.

The chapter's program uses it once, for a start-up check of the indicator pin:

```rust
/// Drives `pin` high, then low, and reads each level back through the pad's
/// input buffer. On a board, a pin shorted to ground or to the supply fails.
fn reads_back(pin: AnyPin<'_>, delay: &Delay) -> bool {
    let mut flex = Flex::new(pin);
    flex.set_input_enable(true);
    flex.set_output_enable(true);
    [Level::High, Level::Low].into_iter().all(|level| {
        flex.set_level(level);
        delay.delay_micros(1);
        flex.level() == level
    })
}
```

```rust
let delay = Delay::new();
let state = if reads_back(pins.indicator.reborrow(), &delay) {
    "reads back"
} else {
    "does not read back"
};
println!("indicator, {}: {state}", board::INDICATOR);
```

`reads_back` takes an `AnyPin<'_>`: any pin, for some borrow.
`pins.indicator.reborrow()` lends it the indicator pin; when `reads_back` returns,
`flex` is dropped, the borrow ends, and the next lines move `pins.indicator` into an
`Output` for good. Had you kept a `Flex` on the reborrowed pin alive and then tried
that move, the compiler would have refused with error E0505, "cannot move out of
`pins.indicator` because it is borrowed".

The check itself drives the pin high, waits a microsecond, reads the pad, and does the
same for low. On a board, a pin shorted to ground or to the supply, or one that another
circuit holds, fails it. That needs a pin that is an output and an input at once,
which is what `Flex` is for.

One thing dropping a driver does *not* do is reset the pin. esp-hal 1.2.3's GPIO
drivers have no `Drop` implementation, so after `reads_back` returns, GPIO 21 is still
an output driving low. The next driver that takes the pin configures it from scratch:
every GPIO constructor starts by putting the pin in a known state.

## Output, input and everything between

### `OutputConfig`: drive mode, drive strength, pull

An output's configuration is a small value with three fields, built from
`OutputConfig::default()` with `with_*` methods:

| Field | Default | Choices |
| --- | --- | --- |
| drive mode | `DriveMode::PushPull` | `PushPull`, `OpenDrain` |
| drive strength | `DriveStrength::_20mA` | `_5mA`, `_10mA`, `_20mA`, `_40mA` |
| pull | `Pull::None` | `None`, `Up`, `Down` |

*Push-pull* drives the pin both ways: to the supply for high, to ground for low. It is
what an LED or a transistor's gate wants. *Open drain* drives only low and lets go for
high, so the level is whatever the rest of the circuit pulls it to. Several open-drain
outputs can share one wire, and any of them can pull it low without fighting the
others; I²C's two lines work that way (Chapter 9).

*Drive strength* sets how strongly the pad's output transistors drive the pin, which
esp-hal names by the approximate current each setting delivers. It is not a current
limit. An LED still needs a series resistor to set its current; a stronger setting
gives faster edges, a weaker one gentler edges with less ringing and less noise. In
the registers, it is a two-bit field of the pin's IO_MUX register. This program asks
for 10 mA, which is plenty for an indicator:

```rust
let output_config =
    OutputConfig::default().with_drive_strength(DriveStrength::_10mA);
let mut indicator = Output::new(pins.indicator, Level::Low, output_config);
let button = Input::new(pins.button, InputConfig::default().with_pull(Pull::Up));
```

The *pull* is a resistor inside the chip, between the pin and the supply (pull-up) or
ground (pull-down), and it matters for inputs, which come next.

### `InputConfig` and pulls

An input reads a voltage and turns it into a `Level`. The question is what it reads
when nothing drives the pin. Picture the usual button: one side on the pin, the other
on ground. Pressed, it connects the pin to ground, and the pin reads low. Released, it
connects the pin to nothing at all. A pin connected to nothing *floats*: its voltage
drifts with leakage and with whatever couples into the wire, and it may read high, low,
or change while you watch.

A pull-up fixes that. With a resistor of some tens of kilohms to the supply, a
released button reads high; a pressed one wins against the weak resistor and reads
low. That is why such a button is *active low*, and why both of this chapter's buttons
are configured with `InputConfig::default().with_pull(Pull::Up)`. If the board has a
pull-up of its own, the internal one sits in parallel with it and does no harm.

> [!NOTE]
> **Emulator:** esp32sim cannot model a floating pin, so each chip's model picks a
> fixed answer. On the S3, an input nothing drives reads high unless it has a
> pull-down. On the S31 it reads its pull: high with a pull-up, and low without one.
> The `mosaico` board drives its two keys high while they are released, as the real
> board's pull-ups do, so the S31 program would work there even without `Pull::Up`.
> On `--board none` it would not; Exercise 1 shows the difference.

### `Level` and `bool`

`Level` is an enum with two variants, `High` and `Low`, and esp-hal implements the
standard conversions both ways: `Level::from(true)` is `High`, `bool::from(Level::Low)`
is `false`, and `!level` inverts it. This program compares levels with a constant from
the board module, `board::PRESSED`, so that "is the button pressed?" reads as exactly
that, `button.level() == board::PRESSED`, whatever the board's wiring.

### `Flex`: a pin that is both

`Flex` is the driver with every switch exposed. `Flex::new(pin)` puts the pin in a
known state, with its output driver and input buffer off; you then turn each of them on
or off separately (`set_input_enable`, `set_output_enable`), configure each side
(`apply_input_config`, `apply_output_config`), and use both sides' methods:
`set_level` and `toggle`, `level` and `is_high`. `Output::into_flex` and
`Input::into_flex` turn a driver into a `Flex` without giving the pin up. `Flex` is
the tool for pins that change direction: a bidirectional data line you bit-bang, an
open-drain bus whose level you need to read back, or the self-test above. It is
behind esp-hal's `unstable` feature, which the book turns on for every crate.

Notice that `reads_back` enables the input buffer explicitly. An `Output` leaves the
input buffer off, and it offers `output_level`, the level you set, rather than a
`level` that reads the pad.

> [!NOTE]
> **Emulator:** The two chips' GPIO models differ in one more way. The S31's model
> reads a pin only while its input buffer is enabled: remove
> `flex.set_input_enable(true)` from `reads_back`, and the S31 prints `does not read
> back`. The S3's model returns the pad's level whatever the input enable says, so the
> same mistake passes there and would fail on silicon. Neither model has electrical
> behavior: drive strength is two bits of a register to them, not a current.

## Board pins as named constants

A program that says `GPIO17` in the middle of its logic works on one board. Move it to
another board, or to the other chip, and you hunt for numbers. The book keeps every
board difference in one place, a `board` module per chip, so that the rest of the
program says *the indicator* and *the button*.

### Reading a pinout

To write that module you read the board's pinout. For a real board it comes from the
vendor's schematic or from its board-support package; for an emulated board, from
esp32sim's model of it, which documents where each fact came from. Ask four
questions of every pin you use:

1. **What is on it?** A button, an LED, a display's data line, or nothing.
2. **Which level means "on"?** Active low or active high.
3. **What pulls it, and where?** A resistor on the board, or nothing, in which case
   you enable the chip's internal pull.
4. **Is it special to the chip?** Strapping pins, the flash and PSRAM pins, the USB
   and JTAG pins, and the console's UART pins all have a job before or besides yours.

esp-hal answers the fourth question in its documentation: the pin types with a role
carry a warning ("This pin is a strapping pin, it determines how the chip boots"), and
the same list is in its chip metadata. On the S3, the strapping pins are GPIO 0, 3, 45
and 46; GPIO 19 and 20 are the USB port; 26 to 32 may serve the flash and PSRAM, and 33
to 37 an octal PSRAM; 39 to 42 are the JTAG pins and 43 and 44 UART0. On the S31 the
strapping pins are GPIO 27, 28, 36 to 40, 60 and 61.

### `atech14` on the S3

esp32sim's `atech14` models the Atech 14-port kit that runs Chapter 1's Pocket Synth.
Its documentation (`docs/boards.md`) gives the wiring: two buttons on GPIO 17 and 16,
active low; a rotary encoder on GPIO 5, 4 and 9; a 12-LED ring on GPIO 8 and two 3×3
light grids on GPIO 6 and 43; a small display on GPIO 1, 2, 40 and 41; an amplifier on
GPIO 10, 12 and 13.

There is a catch for a blinky: every LED on this board is a WS2812, a "smart" LED with
its own controller that takes colors as a stream of precisely timed pulses. Setting
its data pin high does not light anything. The S3 drives such LEDs with its RMT
peripheral, which is Chapter 12's subject. So this chapter's indicator is a pin the
board model leaves unconnected, and you watch it in the emulator's outputs instead of
on an LED. GPIO 21 qualifies: no device uses it, and it has none of the roles above.

```rust
/// The ESP32-S3 on esp32sim's `atech14`, the Atech 14-port board.
#[cfg(feature = "s3")]
mod board {
    use esp_hal::gpio::{AnyPin, Level};
    use esp_hal::peripherals::Peripherals;

    pub const NAME: &str = "atech14";
    /// The board's LEDs are WS2812s, which need a timed bit stream rather
    /// than a level (Chapter 12), so the indicator is a pin the board model
    /// leaves unconnected. Watch it with esp32sim's `--vcd` or `--buslog`.
    pub const INDICATOR: &str = "GPIO 21, a free pin";
    /// Button 1 on GPIO 17 is active low: the pin reads low while pressed.
    pub const PRESSED: Level = Level::Low;

    /// The pins this program uses, taken out of the peripherals.
    pub struct Pins {
        pub indicator: AnyPin<'static>,
        pub button: AnyPin<'static>,
    }

    impl From<Peripherals> for Pins {
        fn from(peripherals: Peripherals) -> Self {
            Self {
                indicator: peripherals.GPIO21.into(),
                button: peripherals.GPIO17.into(),
            }
        }
    }
}
```

### `mosaico` on the S31

esp32sim's `mosaico` models Espressif's ESP-Mosaico v1.2, with the wiring taken from
Espressif's board-support package for it (`esp_mosaico.h` in esp-mosaico-bsp). It has
two keys, the AI key on GPIO 7 and the Boot key on GPIO 61, both active low, and a
vibration motor on GPIO 8 that runs while the pin is high. The Boot key sits on a
strapping pin, as boot keys on Espressif's boards do: held during a reset, it changes
how the chip boots, usually into the mode that waits for a firmware download. A key
with that side effect is a poor general-purpose button, which is why this program uses
the AI key. The motor is the visible output: esp32sim's board report counts how often
it started and how long it ran.

```rust
/// The ESP32-S31 on esp32sim's `mosaico`, Espressif's ESP-Mosaico v1.2.
#[cfg(feature = "s31")]
mod board {
    use esp_hal::gpio::{AnyPin, Level};
    use esp_hal::peripherals::Peripherals;

    pub const NAME: &str = "mosaico";
    /// The vibration motor runs while GPIO 8 is high.
    pub const INDICATOR: &str = "the motor on GPIO 8";
    /// The AI key on GPIO 7 is active low: the pin reads low while pressed.
    pub const PRESSED: Level = Level::Low;

    /// The pins this program uses, taken out of the peripherals.
    pub struct Pins {
        pub indicator: AnyPin<'static>,
        pub button: AnyPin<'static>,
    }

    impl From<Peripherals> for Pins {
        fn from(peripherals: Peripherals) -> Self {
            Self {
                indicator: peripherals.GPIO8.into(),
                button: peripherals.GPIO7.into(),
            }
        }
    }
}
```

The two modules have the same items with the same types, so `main` compiles for both
without a single `cfg`. When the book builds board-support crates for the capstone in
Chapter 25, they grow from this shape.

## The blinky, rebuilt

The program's constants come first; the blinky uses one of them, and the polling loop
later uses the rest:

```rust
/// How long the indicator stays on, and off, in both parts of the program.
const BLINK: Duration = Duration::from_millis(250);
/// How often the polling loop feeds the button's level to the debouncer.
const SAMPLE: Duration = Duration::from_millis(1);
/// Samples in a row that must disagree with the debounced state to change it.
const STABLE_SAMPLES: u8 = 5;
/// The polling loop ends when this many presses have been released.
const PRESSES: u32 = 3;
```

And here is the blinky, six toggles a quarter of a second apart:

```rust
let start = Instant::now();
let mut seen = 0;
for _ in 0..6 {
    indicator.toggle();
    let level = indicator.output_level();
    println!("{:>5} ms  indicator {level:?}", start.elapsed().as_millis());
    delay.delay(BLINK);
    if button.level() == board::PRESSED {
        seen += 1;
    }
}
println!("blinky: saw the button pressed {seen} times");
```

Apart from the button, which the next section explains, this is the blinky you have
written before: toggle, print, wait, repeat. `{level:?}` prints the `Level` with its
derived `Debug`, `High` or `Low`. `delay.delay(BLINK)` waits 250 ms.

### How `Delay` waits

`Delay` lives in `esp_hal::delay`, one of the modules behind the `unstable` feature.
Its implementation in esp-hal 1.2.3 is three lines:

```rust
pub fn delay(&self, delay: Duration) {
    let start = Instant::now();

    while start.elapsed() < delay {}
}
```

`Instant::now()` reads the counter of the system timer, SYSTIMER, on both chips, and
esp-hal converts it to microseconds. So `delay` reads the timer, compares, and reads
it again, as fast as the core can, until enough time has passed. `delay_millis`,
`delay_micros` and `delay_nanos` call it with a `Duration` (nanoseconds are rounded up
to whole microseconds), and `Delay` also implements embedded-hal's `DelayNs` trait, so
drivers written against that trait (Chapter 9) can wait with it.

### Watching the pin

On the S31, the indicator is the Mosaico's motor, and esp32sim's board report at the
end of the run says what it did:

```text
[emu] mosaico: motor off, 8 starts, 1750 ms on; PWR_SW released
```

On the S3 the indicator is an unconnected pin, and the emulator gives you three ways
to watch it. The board report counts the output edges the board saw (`gpio events
16`, at the end of the `[emu] tft:` line). `--vcd FILE` writes every GPIO edge as a
waveform, which GTKWave or PulseView display as traces. And `--buslog FILE` writes the
same edges as text, with long idle stretches folded. Here is the beginning of the S3
run's bus log:

```text
# buslog: t=seconds since reset, g<pin>^=high g<pin>v=low
# 30 gpio edges
0.006015  g21^
0.006016  g21v
0.006035  g21^
... 0.250s idle ...
0.256048  g21v
0.300000  g17v
... 0.100s idle ...
0.400000  g17^
... 0.106s idle ...
0.506060  g21^
```

The first two edges are `reads_back` driving GPIO 21 high and low, within a
microsecond of each other. The third is the blinky's first toggle, 6 ms after power-on, and from there
the toggles are 250 ms apart. The `g17` lines are the button, pressed by the
emulator's script, which the chapter comes to shortly. Notice that the button went
down at 0.300 s and up at 0.400 s, between two of the blinky's looks at it.

## What busy waiting costs

At the end of every run, esp32sim prints what the cores did. Here is the S3's line for
this chapter's program:

```text
[emu] stop: Halted — core0 889061275 + core1 0 insns in 4.1s wall = 217.6 Minsn/s; emulated 3.704s (889061376 cycles); 195 exceptions, 0 interrupts
```

In 3.704 seconds of emulated time, core 0 ran 889,061,275 instructions in 889,061,376
cycles. In this run esp32sim counted one cycle per instruction, so those two numbers
say that the core executed an instruction on all but about a hundred of the
3.7 seconds' cycles. It was never idle: while the program waited for 250 ms to pass, it
was reading the timer. The S31's run says the same at its own clock rate: 1,185,480,704
instructions in 1,185,480,704 cycles, in 3.705 seconds at 320 MHz.

Compare a program that waits differently. Trial T1's Embassy program, in
`code/firmware/trials/t1-embassy`, runs two tasks that wake on timers for 600 ms and
lets the core sleep in between. Its S3 run ended with this line:

```text
[emu] stop: Halted — core0 1591763 + core1 0 insns in 0.0s wall = 67.3 Minsn/s; emulated 0.606s (145555638 cycles); 184 exceptions, 23 interrupts
```

1.6 million instructions in 145.6 million cycles: the core was busy for about one
cycle in 91, and asleep, waiting for an interrupt, the rest of the time. That
difference is what Chapter 5 is about.

Why does a busy core matter, if the program is correct? For three reasons.

- **Nothing else runs.** The core that spins in `delay` cannot read a sensor, answer
  the serial port or watch a button. Everything the program does must fit between
  delays, and anything that happens during one waits until it ends, or is missed.
- **Latency.** A press during a 250 ms delay is seen up to 250 ms late, if at all.
  The blinky looks at the button once per delay, and the script's 100 ms press fell
  between two looks: `blinky: saw the button pressed 0 times`.
- **Power.** A core that executes instructions draws current. A core that waits for
  an interrupt stops executing and draws less, and a chip whose cores all wait can
  enter light sleep (Chapter 23). A battery-powered device that busy-waits empties its
  battery doing nothing.

> [!NOTE]
> **Emulator:** esp32sim counts instructions and cycles, not watts. It shows you how
> much work a program does, and whether a core ever waits, but not the current a
> board would draw. For that you need a board and a meter (Chapter 26).

The emulator also shows the cost in its own way: emulating a busy core takes wall
time. This run needed about four seconds of the author's laptop for 3.7 emulated
seconds; T1's sleeping program finished its 0.6 seconds in about two hundredths of
one.

## Polling a button

The cure for missed presses is to look more often, and the simplest way to look more
often is not to wait at all: a loop that reads the button on every pass, as fast as
the core goes. The blinky must keep blinking, though, so the loop cannot sleep for
250 ms either. It has to juggle: each pass checks whether something is due, does it if
it is, and goes round again.

A deadline that repeats is the helper that makes this readable:

```rust
/// A deadline that repeats every `period`: one per activity of a loop that
/// does several things.
struct Periodic {
    next: Instant,
    period: Duration,
}

impl Periodic {
    fn new(period: Duration) -> Self {
        Self {
            next: Instant::now() + period,
            period,
        }
    }

    /// Whether the deadline has passed; if it has, the next one is set.
    fn due(&mut self, now: Instant) -> bool {
        let due = now >= self.next;
        if due {
            self.next += self.period;
        }
        due
    }
}
```

`Periodic::due` compares the current time with the next deadline and, when it has
passed, moves the deadline one period further. Adding the period to the old deadline,
rather than to `now`, keeps the rhythm even when a pass comes late: the average period
stays exact. The loop then has one `Periodic` per activity:

```rust
let mut blink = Periodic::new(BLINK);
let mut sample = Periodic::new(SAMPLE);
let mut debouncer = Debouncer::new(STABLE_SAMPLES);
let polling = Instant::now();
let (mut passes, mut raw_presses, mut presses) = (0u32, 0u32, 0u32);
let mut last = button.level();
let mut pressed_at = polling;
while presses < PRESSES || debouncer.pressed {
    passes += 1;
    let now = Instant::now();
    let level = button.level();
    if level != last && level == board::PRESSED {
        raw_presses += 1;
    }
    last = level;
    if blink.due(now) {
        indicator.toggle();
    }
    if !sample.due(now) {
        continue;
    }
    let at = (now - start).as_millis();
    match debouncer.update(level == board::PRESSED) {
        Some(Edge::Pressed) => {
            presses += 1;
            pressed_at = now;
            println!("{at:>5} ms  press {presses}");
        }
        Some(Edge::Released) => {
            let held = (now - pressed_at).as_millis();
            println!("{at:>5} ms  release {presses}, held {held} ms");
        }
        None => {}
    }
}
```

Each pass reads the time and the button, counts *raw* presses (every change of the
pin to the pressed level), toggles the indicator when the blink is due, and, once a
millisecond, feeds the button's state to a debouncer and reports what it says. The loop
ends when three presses have come and gone. Then the program reports what the loop
cost:

```rust
let ms = polling.elapsed().as_millis();
println!("polling: {passes} passes of the loop in {ms} ms");
println!("polling: {raw_presses} presses seen raw, {presses} debounced");
println!("ch03_blinky_button: done");
```

On the S3 the loop went round 6,819,309 times in 2,198 ms, about 3,100 times a
millisecond, to take one sample per millisecond. On the S31, 15,766,067 times in
2,201 ms. Nearly every pass does nothing but read a timer and a pin and find nothing
due. That is polling: correct, responsive to a millisecond, and as expensive as
`Delay`, because it never stops either.

> [!NOTE]
> **S31:** The S31 makes more passes for two reasons: its core runs at 320 MHz instead
> of 240 MHz, and one pass of this loop takes fewer instructions on it, about 45
> against about 77 on the S3. Both numbers come from the emulator, which charges one
> cycle per instruction; on silicon, caches and pipelines change the counts, and the
> pass count is the one line of the program's output you should not expect a board to
> repeat.

### Bounce

The program counts two kinds of presses, and they disagree: `6 presses seen raw, 3
debounced`. The difference is *bounce*. A mechanical switch closes with two pieces of
metal meeting, and they do not meet once: they touch, spring apart, touch again,
several times within a few milliseconds, before they settle. Opening is no cleaner.
To a program that reads the pin millions of times a second, one press looks like a
burst of presses and releases.

A program that counts every falling edge counts each bounce as a press. That is the
raw count. A program that toggles a light on every press might toggle it three times
and leave it as it was, and the user would press again, harder.

### A debouncer

*Debouncing* means believing a change only when it has lasted. This chapter's
debouncer samples the button once a millisecond and changes its state only when five
samples in a row disagree with it:

```rust
/// A change of a debounced button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Pressed,
    Released,
}

/// Debounces a contact from regular samples: its state changes only after
/// `threshold` samples in a row disagree with it.
struct Debouncer {
    pressed: bool,
    run: u8,
    threshold: u8,
}

impl Debouncer {
    const fn new(threshold: u8) -> Self {
        Self {
            pressed: false,
            run: 0,
            threshold,
        }
    }

    /// Takes one sample; returns the change it completes, if any.
    fn update(&mut self, pressed: bool) -> Option<Edge> {
        if pressed == self.pressed {
            self.run = 0;
            return None;
        }
        self.run += 1;
        if self.run < self.threshold {
            return None;
        }
        self.run = 0;
        self.pressed = pressed;
        Some(if pressed {
            Edge::Pressed
        } else {
            Edge::Released
        })
    }
}
```

`update` takes one sample, `true` for pressed. A sample that agrees with the current
state resets the run of disagreeing samples; one that disagrees extends it; when the
run reaches the threshold, the state flips and `update` returns the change as an
`Edge`. While a contact bounces, the samples keep changing, the run keeps starting
over, and nothing is reported. Five milliseconds after the contact settles, the
debouncer reports one press. The price is that delay: every press and every release is
reported five sampling periods after it settles.

The debouncer is pure logic. It owns no pin, reads no clock and prints nothing; it
takes a `bool` and returns an `Option<Edge>`. That makes it easy to reason about and
easy to test without hardware, by feeding it a sequence of samples and checking what
comes out. Chapter 10 does exactly that with logic like this, in crates that build
and test on your computer.

Other debouncers exist. Some sample less often and require two equal samples; some
integrate, counting up while pressed and down while released, and switch at the ends
of a range; some react to the first edge at once and then ignore the pin for a while.
The run-length one above is simple, and its delay is easy to state.

## Pressing buttons in the emulator

A board model's buttons are pressed by a script, a text file of actions at emulated
times, given to esp32sim with `--script FILE`. This is the one the chapter's runs
use, `code/firmware/ch03-pins/scripts/presses.txt`:

```text
# Button presses for ch03_blinky_button, at emulated seconds after power-on.
# `btn1` is button 1 on `atech14` (GPIO 17) and the AI key on `mosaico` (GPIO 7).

# During the Delay blinky: a 100 ms press the program never sees.
0.300  press btn1 100

# A clean press of 150 ms.
2.000  press btn1 150

# A bouncing press: the contact closes and opens a few times, 2 ms apart,
# before it stays closed, and bounces again when it opens.
2.600  gpio btn1 0
2.602  gpio btn1 1
2.604  gpio btn1 0
2.606  gpio btn1 1
2.608  gpio btn1 0
2.800  gpio btn1 1
2.802  gpio btn1 0
2.804  gpio btn1 1

# A long press of 400 ms.
3.300  press btn1 400
```

Each line is a time in seconds since power-on, a command and its arguments; `#`
starts a comment. `press PIN MS` holds a button down for MS milliseconds; `release
PIN` lets it go; `gpio PIN 0|1` drives a pin low or high, which is how the script
writes a bouncing contact by hand. A pin is a GPIO number or a name the board gives
it, and `btn1` is a name both boards know: button 1, GPIO 17, on `atech14`, and the AI
key, GPIO 7, on `mosaico` (where `ai` works too). So one script serves both chips.

esp32sim prints each action as it applies it, on its standard error:

```text
[script] t=2.600s Gpio(17, false)
[script] t=2.602s Gpio(17, true)
[script] t=2.604s Gpio(17, false)
```

Because a script acts at emulated times, a run with input is as reproducible as one
without: the same script and the same image give the same output, down to the pass
count.

> [!NOTE]
> **Emulator:** A `press` in esp32sim is two clean edges, one down and one up. Real
> contacts bounce, and the emulator's do only if your script says so, as the second
> press in this script does. A debouncer that never sees bounce in the emulator is
> untested; write the bounce in.

The script's file name is relative to the directory you start esp32sim from. Every
command in the book runs from the root of the book's repository, and so do
`tools/fw.py` and `tools/run_examples.py`, which pass the path through unchanged.

## Putting it together: `ch03_blinky_button`

Here is the complete run, on each chip, from the root of the repository:

```sh
tools/fw.py s3 run -p ch03-pins --bin ch03_blinky_button -- --board atech14 \
    --script code/firmware/ch03-pins/scripts/presses.txt \
    --exit-on "ch03_blinky_button: done" --max-seconds 6
tools/fw.py s31 run -p ch03-pins --bin ch03_blinky_button -- --board mosaico \
    --script code/firmware/ch03-pins/scripts/presses.txt \
    --exit-on "ch03_blinky_button: done" --max-seconds 6
```

`--board atech14` and `--board mosaico` replace the bare board `fw.py` chooses when
you name none. For `mosaico`, `fw.py` also leaves out its `--flash-mb 4`: esp32sim
gives that board the Mosaico's 16 MiB flash chip, and the 4 MiB image boots from it as
it would from the real one. Add `--vcd ch03.vcd` or `--buslog ch03.txt` to see the
pins.

The program's console on the S3, from the golden file the book's examples runner
checks every run against (emulated, esp32sim at revision `09d66784`, the S3 image
built with `esp-1.98`):

```text
ch03_blinky_button on the esp32s3 (atech14)
indicator, GPIO 21, a free pin: reads back
    0 ms  indicator High
  250 ms  indicator Low
  500 ms  indicator High
  750 ms  indicator Low
 1000 ms  indicator High
 1250 ms  indicator Low
blinky: saw the button pressed 0 times
 1998 ms  press 1
 2148 ms  release 1, held 150 ms
 2606 ms  press 2
 2802 ms  release 2, held 196 ms
 3298 ms  press 3
 3698 ms  release 3, held 400 ms
polling: 6819309 passes of the loop in 2198 ms
polling: 6 presses seen raw, 3 debounced
ch03_blinky_button: done
```

Read it from the top. The indicator passed its check. The blinky toggled six times,
250 ms apart, and missed the script's first press, which came and went between two of
its looks. Then the polling loop saw all three presses. The first, a clean 150 ms
press, was reported 5 ms after it began, as the debouncer promises, and released
150 ms later. The second bounced twice on the way down and once on the way up; the
debouncer reported it once, 5 ms after the last bounce, and its "held 196 ms" is
measured between the two debounced edges, which each came 5 ms after the contact
settled. The third was a long press of 400 ms. The raw count of six is one for each
clean press, three for the bouncing press's closures, and one more for the bounce on
its release.

The S31's output has the same lines, with times 3 ms later (the S31 starts its
program sooner after power-on, so the script's presses fall later in the program's
own time) and its own pass count. Both chips' golden files are in
`code/firmware/ch03-pins/golden/`. The program's first line, which listings leave out,
tells `tools/run_examples.py` how to run it on each chip:

```rust
// harness: emulate exit-on="ch03_blinky_button: done" max-seconds=6 args="--script code/firmware/ch03-pins/scripts/presses.txt" args-s3="--board atech14" args-s31="--board mosaico"
```

`args` go to esp32sim on both chips; `args-s3` and `args-s31` only on the one named.

> [!NOTE]
> **S31:** Everything in this chapter runs on the S31, in esp32sim's `mosaico`
> board. esp-hal 1.2.3's GPIO driver, `Delay` and `Instant` work on it as on the S3,
> and the program is the same source; only its board module differs.

## On a board

If you have an ESP32-S3 board, look up two things in its documentation first: where
its LED is, and what kind it is. Many S3 development boards, Espressif's own
ESP32-S3-DevKitC-1 among them, carry an addressable RGB LED rather than a plain one,
and it will not light from a GPIO level any more than the Atech's ring does. For this
chapter, wire an LED with a series resistor (a few hundred ohms for 3.3 V) from a free
pin to ground, put that pin in the S3's board module, and keep the rest. A button
from another free pin to ground, with `Pull::Up`, completes the setup. Avoid the
strapping pins for both: a button held on one while the board resets changes how the
chip boots.

Then watch the debouncer at work. A real button bounces without being told to, so
`presses seen raw` will usually be higher than the debounced count, and by how much
depends on the switch. If presses get lost or doubled, change `STABLE_SAMPLES`: some
switches bounce for longer than 5 ms, especially worn or cheap ones.

Never drive a motor, a relay or a long LED strip from a pin directly. A pin can
deliver some milliamps, the datasheet gives limits per pin and for the whole chip, and
a motor's coil also kicks back a voltage spike when it turns off. Boards put a
transistor or a driver chip between the pin and the load. esp32sim's `mosaico` model
assumes such a driver on GPIO 8, with a pull-down that keeps the motor off while the
pin is not driven (the Mosaico's schematic is not public). On an ESP-Mosaico the S31
program should run its motor in the same rhythm as the emulator's report counts.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no LED
> or button wired, `ch03_blinky_button` toggled GPIO 21 every 250 ms, as in esp32sim,
> at most a millisecond later, and read the level back. No button was pressed, so the
> blinky saw 0 presses and the polling loop waited for three presses that never came,
> where the emulator's script gave them. The breakout board
> the module sat on has a status LED on every GPIO, which showed the indicator; it also
> loads every pin, so a pin with nothing else on it is not floating there.

## Common pitfalls

- **A pin used twice.** The compiler stops you with "use of moved value". The fix is
  not a clone (pins do not implement `Clone`), but a decision about which part of the
  program owns the pin, or a `reborrow` for a part that needs it only for a while.
- **`init` called twice.** The second call panics with `init called more than once!`.
  Call it once, at the top of `main`, and pass what you took from it to the code that
  needs it.
- **A floating input.** An input with no pull and nothing driving it reads whatever it
  likes on a board, and a fixed value in the emulator that differs between the chips.
  Configure a pull for every button.
- **Reading an output with `Output`.** `output_level` returns what you set, not what
  the pad shows. To read the pad, enable its input buffer with `Flex`.
- **An LED that is not a GPIO LED.** WS2812-style LEDs ignore a static level. Check
  the board's pinout before you spend an hour on a blinky.
- **A script that cannot find its pins.** `btn1` exists only on a board that names it;
  with `--board none`, esp32sim stops at the script with `bad pin btn1`. Use a GPIO
  number there, or pass the board.
- **A script path from the wrong directory.** esp32sim opens the script relative to
  where you started it. Run from the repository's root.

## Summary

- `esp_hal::init` returns `Peripherals`, one zero-sized, `'static` value per
  peripheral and per pin, and panics if called again. Owning a value is the right to
  use that piece of hardware.
- Taking a pin is a partial move out of `Peripherals`; whatever is not taken is
  dropped and cannot come back without `unsafe fn steal()`, which the book never
  uses.
- Drivers consume pins: `Output::new(pin, Level, OutputConfig)`, `Input::new(pin,
  InputConfig)`, `Flex::new(pin)`. The driver's type says what you may do with the
  pin. `reborrow()` lends a pin to a driver for a scope instead, and dropping a driver
  leaves the pin as it was.
- `OutputConfig` sets push-pull or open drain, a drive strength (not a current limit)
  and a pull; `InputConfig` sets the pull an active-low button needs. `Level` converts
  to and from `bool`.
- Board differences belong in one module per board, with named pins and the active
  level, built from a pinout read with four questions: what is on the pin, which level
  is on, what pulls it, and whether the chip uses it for something else.
- `Delay` spins on `Instant::now()`. A polling loop spins too. In the emulator both
  show as one instruction per cycle, where Trial T1's sleeping program ran one in 91.
- Mechanical contacts bounce; a debouncer believes a change only after it has lasted,
  and it is pure logic you can test anywhere.
- esp32sim's scripts press buttons at emulated times (`press`, `release`, `gpio`), and
  `--vcd`, `--buslog` and the board report show what the pins did.

## Exercises

1. **Without the pull-up.** Change `Pull::Up` to `Pull::None` in the button's
   `InputConfig` and run the program on both chips on a bare board, without a script:
   `tools/fw.py s31 run -p ch03-pins --bin ch03_blinky_button -- --max-seconds 2`, and
   the same with `s3`. What does the blinky report on each chip, and why? Then run the
   S31 on `--board mosaico` with the script, and explain why it works there.
   *Hint:* this chapter's first Emulator note says what each chip's model reads from a
   pin that nothing drives.

2. **A debouncer that trusts too quickly.** Set `STABLE_SAMPLES` to 1 and run the
   chapter's script on either chip. How many presses does the program report, how long
   was each "held", and why does the program end sooner? Predict the answer from the
   script before you run it.
   *Hint:* the bouncing press's edges are 2 ms apart, and the debouncer samples every
   millisecond.

3. **The shortest press the blinky sees.** The blinky missed a 100 ms press. Change the
   first `press` line of a copy of the script to find the shortest press it is sure to
   see, wherever the press falls. Run it with `--script` pointing at your copy.
   *Hint:* how often does the blinky look at the button?

4. **Read the waveform.** Run the S3 program with `--vcd ch03.vcd` and `--buslog
   ch03.txt`, and open the VCD in GTKWave or PulseView, or read the bus log. Measure
   the blink period and the bouncing press. Then find the place where GPIO 21 stays low
   for 500 ms instead of 250, and explain it from the code.
   *Hint:* look at what `Periodic::new` sets the first deadline to, and at the level
   the blinky leaves the indicator in.

5. **The second button.** Add the board's second button to both board modules (button
   2 on GPIO 16 on `atech14`, the Boot key on GPIO 61 on `mosaico`) and count its
   presses with a second `Debouncer`. Extend a copy of the script with `press btn2
   150` lines. Is there anything about GPIO 61 that would worry you on a real board?
   *Hint:* `btn2` is the second button's name on both boards; the S31's strapping pins
   are listed in "Reading a pinout".
