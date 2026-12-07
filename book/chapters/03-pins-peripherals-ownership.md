# Chapter 3 · Pins, Peripherals and Ownership

> [!NOTE]
> **Sketch, 7 December 2026.** Part I, Chapter 3; builds on Chapters 1 and 2. Chips: S3
> yes, S31 yes (plan Section 5.3; T1). Boards: `atech14` (S3: buttons on GPIO 17 and 16,
> encoder switch on GPIO 9) and `mosaico` (S31: AI key on GPIO 7, Boot key on GPIO 61,
> vibration motor on GPIO 8). Crates: `esp-hal` 1.2.3 (`gpio`, `delay`, `time`). Trials:
> none beyond T1; the program is not written yet. Plan: Sections 4 (idea 1), 9 and 11.

Every Rust programmer has written a program where two parts of the code wanted the same
thing at the same time, and the compiler said no. On a desktop that thing is a `Vec` or a
file handle. On a microcontroller it is a pin, a timer or a serial port, and the
consequences of sharing it by accident are worse: two drivers writing the same register
do not crash, they just make the hardware do something neither of them meant.

esp-hal answers this with the tool Rust already gives you: ownership. `esp_hal::init`
returns a `Peripherals` value with one field per peripheral and per pin, and a second
call panics. A pin is a value. To make it an output you move it into an `Output`
driver, and from then on no other code can reconfigure it, because no other code has it.
The compiler, not a code review, prevents the bug.

This chapter rebuilds the blinky you know on top of that idea, then reads a button the
simple way: in a loop, as fast as the CPU can spin. Both work, and both waste almost all
of the chip's time. Keep that in mind; it is what Chapters 4 and 5 fix.

**In this chapter you will learn:**
- why `esp_hal::init` returns a `Peripherals` singleton, and what moving a pin means
- how drivers take ownership of pins, and how lifetimes let you lend one instead
- GPIO output and input with esp-hal: `Output`, `Input`, their configs, pulls, drive
  strength, and `Flex` for pins that change direction
- what busy waiting with `Delay` costs, measured in the emulator
- how to poll a button and debounce it in a host-tested logic crate
- how to script button presses in esp32sim, and how to read a board's pinout

## One value per peripheral

Plan:
- `let peripherals = esp_hal::init(config);` and its fields (`GPIO17`, `IO_MUX`, `TIMG0`,
  `SYSTIMER`...). Why a singleton: the hardware exists once, so its handle should too.
- Moving a field out of the struct is ordinary Rust (partial moves); the leftover fields
  stay usable. Escape hatches exist (`unsafe fn steal()`) and the book does not use them.
- Lending instead of giving: each peripheral type has a lifetime (`GPIO17<'d>`) and a
  `reborrow()` method, so a driver can borrow a pin for a scope and give it back.

## Drivers that consume pins

A driver in esp-hal is a struct that holds the peripherals it uses. `Output::new` takes
the pin by value, an initial `Level`, and an `OutputConfig`; what you get back is an
`Output<'d>` with `set_high`, `set_low` and `toggle`. There is no way to call `set_high`
on a pin you never configured as an output, and no way to configure it twice. That is
the typestate idea at its simplest: what you may do with a value depends on its type,
and the type changes when the value moves into a driver.

```rust
// Illustrative, not compiled: the S31's motor pin and AI key on the Mosaico.
let motor = Output::new(peripherals.GPIO8, Level::Low, OutputConfig::default());
let ai_key = Input::new(peripherals.GPIO7, InputConfig::default().with_pull(Pull::Up));
```

> [!NOTE]
> **Changed in esp-hal 1.x:** older tutorials take pins from an `Io` struct and convert
> them with methods such as `into_push_pull_output()`, with the mode in the type. In
> 1.x a pin goes straight into `Output::new` or `Input::new`, the configuration is a
> value (`OutputConfig`, `InputConfig`), and `Io` remains only for GPIO interrupts
> (Chapter 4).

## Output and input

Plan:
- `OutputConfig`: drive mode (`DriveMode::PushPull` by default, `OpenDrain`), drive
  strength (`DriveStrength::_5mA` to `_40mA`, `_20mA` by default), pull (`Pull::None`
  by default); set with `with_drive_mode`, `with_drive_strength`, `with_pull`.
- `InputConfig` with `with_pull(Pull::Up)`; `is_high`, `is_low`. Why an active-low button
  needs a pull-up: a released button leaves the pin floating otherwise.
- `Flex`: one pin as input and output, for open-drain lines and bit-banged buses;
  `set_input_enable`, `set_output_enable`; `Output::into_flex` and `Input::into_flex`.
- `Level` converts from and to `bool` (`From`), which keeps code free of `if` chains.

## The blinky, rebuilt

Plan:
- On the Mosaico (S31), the "LED" is the vibration motor: GPIO 8, on when high, a plain
  output (esp32sim also accepts LEDC there; Chapter 12). The board report counts its
  starts and its time on, and the web page lights an indicator while it runs.
- On the `atech14` (S3) there is no plain LED: the ring and the light grids are WS2812
  chains driven by RMT (Chapter 12). The S3 blinky toggles a spare pin and the reader
  watches the edges with `--buslog FILE` (GPIO edges as text) or `--vcd FILE` (a
  waveform), and in the board report's count of GPIO events.
- The loop: `toggle()`, `delay.delay_millis(500)`, a console line per change.

## What busy waiting costs

`Delay::delay_millis` does exactly what its name says: it keeps the CPU busy, reading a
timer until enough time has passed. Nothing else can run, and the core never rests. The
emulator makes the cost visible. When `ch01_hello` stopped, after 1.506 s of emulated
time on the S3, the execution report counted 361 million instructions on core 0, and the
core was still inside `Delay::delay_millis`. On the S31 it was 481 million in 1.504 s.
Almost all of them were spent asking "is it time yet?"

Plan:
- Why that matters on a device: power (a busy core never enters light sleep, Chapter
  23), and latency (a button press during a 500 ms delay waits up to 500 ms).
- The emulator counts instructions, not watts: it shows the work, not the energy.

## Polling a button, and debouncing it

Plan:
- The naive loop: read `is_low()` as fast as possible, print on change. Why it prints
  several presses for one on real hardware: contacts bounce for a few milliseconds.
- A debouncer as a pure state machine (sample in, event out, no hardware types) in the
  chapter's logic crate, tested on the host with `cargo test` (plan, Section 4, idea 3):
  stable-for-N-samples, and press and release events.
- The firmware feeds it one sample per millisecond; the blinky and the button now share
  one loop, and the loop's timing is the reader's problem. Chapter 4 makes it the
  hardware's.

## Pressing buttons in the emulator

Buttons in esp32sim are pressed from an action script (`--script FILE`), one action a
line, at an emulated time in seconds. `press btn1 150` holds the `atech14`'s first button
(GPIO 17) down for 150 ms; on the Mosaico, `press ai 150` does the same for the AI key
(GPIO 7) and `press boot 150` for the Boot key (GPIO 61). Both boards' buttons are active
low. A script can also set a pin directly, `gpio 17 0` and `gpio 17 1`, and `release`
lets go of one.

Plan:
- The emulator's presses are clean: one edge down, one up. To test the debouncer, write
  the bounce by hand as a burst of `gpio` lines a millisecond apart.
- `--exit-on` on the firmware's last line, and `--max-seconds` as a safety net.

> [!NOTE]
> **Emulator:** esp32sim models the S3's GPIO and IO_MUX in full (outputs, enables,
> inputs, the pin matrix, edge and level interrupts, straps). On the S31 it models the
> pads and IO_MUX, not the complete pin matrix. Drive strength is a register value to
> it, not a current; whether it applies internal pulls to an undriven input is an open
> question below.

## Board pins as named constants

Plan:
- A board-support module per chip feature, so the program says `board.button` and not
  `GPIO17` (plan, Section 12: differences in board code, not scattered `cfg`s). A small
  struct built from `Peripherals`, so ownership still holds.
- Reading a pinout: esp32sim's `docs/boards.md` tables, the Mosaico's `esp_mosaico.h`
  in esp-mosaico-bsp, a vendor schematic. Active low or high, pulled where, shared with
  what. GPIO 61 on the S31 is a strapping pin (esp-hal's documentation says so), which
  is why a Boot key sits there.

## The example

`ch03_blinky_button` (S3 on `atech14`, S31 on `mosaico`): blinks the output (a spare pin
on the S3, the motor on the S31), polls the first button with the host-tested debouncer,
counts presses and prints each, and exits after a scripted sequence of presses
(`press btn1`, or `press ai`, at three times, one of them written as a bouncing burst).
It shows ownership, the two drivers, the cost of a polling loop, and scripted input.

## The Lab Monitor

None yet. The board-support module is the seed of `bsp-lcd4b` and `bsp-mosaico`
(Chapter 25).

## On a board

Plan: an LED needs a series resistor, and a pin's drive current has limits (check the
S3 datasheet's figure); never drive a motor or relay from a pin directly (the Mosaico has
a driver for its motor). Real buttons bounce, so the debouncer's thresholds matter here
and not in the emulator. Avoid strapping pins for buttons that may be held at reset.

> [!IMPORTANT]
> **Open questions.** (1) Does esp32sim apply `Pull::Up` to the `atech14`'s GPIO 17 and
> 16, which declare no released level (the Mosaico's keys read high when released)? If
> not, the S3 program reads a pressed button at start. (2) Choose the S3 blinky's spare
> pin, and check that `--buslog` or `--vcd` shows its edges and that the board report
> counts them. (3) Check `Output::new` on S31 GPIO 8 and `Input::new` on GPIO 61 run in
> esp32sim (T2 covers the S31's drivers; GPIO was not in T1). (4) The crate names
> (`ch03-<slug>` and its logic crate). (5) The plan's Chapter 3 entry lists "LEDs" on
> `atech14`, but the board has only WS2812 LEDs, which need RMT (Chapter 12); this sketch
> uses a spare pin instead. Risk: low.
