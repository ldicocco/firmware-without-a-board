# Chapter 10 · Testing Firmware on the Host and in the Emulator

> [!NOTE]
> **Sketch, 7 December 2026.** Part II, third chapter. Builds on Chapter 1 (`tools/fw.py`,
> images, `--exit-on`), Chapter 6 (the pipeline's logic crate), Chapter 7 (determinism,
> emulated time) and Chapter 9 (the TMP102 driver). Chips: S3 yes, S31 yes. Boards:
> `custom` (S3), `mosaico` (S31), and boards of the harness's own. Crates: esp32sim's
> `esp-soc`, `esp32s3` and `esp32s31` by git at `50efed94` (`esp32s31` renamed
> `esp32sim-s31`), `embedded-hal-mock` (check the version and its async support).
> Code: the host crate `sim-harness` in `code/host/` (not written yet; plan, Section 15
> puts it next). Trials: T1 only. Plan: Sections 4.2, 4.3, 6, 12, 13 and 11 (Chapter 10),
> decisions 10 and 13.

Firmware is hard to test for a simple reason: the code you most want to test talks to
hardware, and the hardware is not on your desk, or it is, but only one copy, and a test
that needs a person to press a button does not run in CI. So most firmware is tested by
hand, on a board, when someone remembers to. This book has been preparing for something
better since its first chapter, in two ways. It has kept logic in `no_std` crates with
no hardware in them, which build and test on your computer like any Rust library. And it
has run every program in an emulator that is itself a Rust library.

This chapter puts the two together into three layers of tests. Logic crates run under
`cargo test` on the host in milliseconds. Drivers run against a mock of the bus that
checks every transaction. And whole firmware images, the same bytes you would flash, boot
inside a `#[test]` function: the test feeds them inputs, waits for a console line, reads
the display, and compares the result with a golden file. Each layer catches a different
kind of mistake, and the chapter is as clear about what each misses as about what it
catches.

The tool for the third layer is the book's harness crate, `sim-harness`. Every later
chapter uses it, which is why this chapter comes early in Part II.

**In this chapter you will learn:**
- how to split firmware so that most of it is tested on the host with `cargo test`
- how to test a driver against `embedded-hal-mock`
- how to boot a firmware image from a `#[test]` with esp32sim as a library, play a
  script, wait for output and read a display frame
- why emulated runs are deterministic, and how to use golden files without making them
  a burden
- how to build both chips and run the emulated tests in CI
- what each layer can and cannot catch

## Three layers

| Layer | Runs | Catches | Misses |
| --- | --- | --- | --- |
| Logic on the host | `cargo test`, the host target | arithmetic, state machines, parsing, edge cases | anything about the chip |
| Drivers against a mock | `cargo test`, the host target | wrong registers, wrong byte order, missing error paths | how the real device answers |
| Firmware in the emulator | `#[test]` with esp32sim | boot, configuration, drivers on the modeled chip, task interplay, output | timing, analog, RF, unmodeled registers |

## Logic crates on the host

Plan:
- The pattern since Chapter 5: `chNN-<slug>-logic` is `#![no_std]` (with
  `cfg_attr(not(test), no_std)` or a `std` dev feature, decide which), depends on nothing
  chip-specific, and is a member of the firmware workspace that also builds for the
  host. Check how `cargo test` on the host coexists with the workspace's per-chip
  features and `fw.py` (the logic crates have no chip feature).
- Tests for Chapter 6's filter and thresholds: hysteresis, a step input, a noisy input
  from a seeded generator, and the capacity cases of the pipeline's messages.
- Property tests where they pay (a filter's output stays within its input's range).

## Drivers against a mock

Plan:
- `embedded-hal-mock`: a mock I²C bus given the transactions a test expects
  (`write_read` to 0x48 with these bytes, answering those), which fails if the driver
  does anything else. Async support: check the crate's feature for `embedded-hal-async`.
- Tests for the TMP102 driver of Chapter 9: the conversion at its edges (negative,
  extended mode), the configuration's bytes, and a bus error mapped to the driver's error.
- What a mock cannot tell you: whether the device really answers that way. That is what
  the emulator's datasheet-based models add, and a board after that.

## Whole firmware in the emulator

Draft: esp32sim's command line is a thin layer over its library crates: `esp-soc` holds
the machine, the bus and the board models, `esp32s3` and `esp32s31` hold the chips. A
test can do what the command line does: create a machine for the chip, put a board
around it, load the mask ROM, write the flash image that `espflash save-image` produced,
and reset the core to the ROM's reset vector. From there the test runs the chip for as
much emulated time as it likes, reads what the firmware printed, presses buttons and
looks at the display between runs. The image is the one you would flash. Nothing in the
firmware knows it is being tested.

Plan:
- Dependencies by git at the plan's revision, with the S31 crate renamed because esp-hal
  has a register crate called `esp32s31` too, as cube-exploration does:
  `esp32sim-s31 = { package = "esp32s31", git = "...", rev = "..." }`.
- The library calls the harness wraps (names checked at `50efed94`; signatures to check
  when writing): `esp32s3::machine(mac)` and `esp32s31::machine(mac, flash_size)`;
  on the machine `load_rom`, `write_flash`, `boot_rom`, `run_until_cycle`, `run`,
  `load_script` (the CLI's script format), `console.capture`, `host.exit_on`,
  `max_cycles`, `seconds`, `write_tft_png`; on boards, the `BoardModel` trait
  (`display`, `i2c_devices`) and the `custom` board as
  `esp_soc::board::ConfigurableBoard` built from `DeviceSpec`s.
- The CPU clocks for converting time: 240 MHz (S3) and 320 MHz (S31), the chip crates'
  `CPU_HZ`.
- Two working precedents by the author, read for their shape, not copied: *Bevy Beyond
  Games* Volume 2, Chapter 14 (`Esp32s3::power_on(image, board)` and `run_us`, with a
  bench board and a reset counted as a new boot), and cube-exploration's
  `cube_board::emulator::run` (images, board and air in; the console, emulated
  milliseconds, whether the exit text came, and the board's report out).

### The harness: `sim-harness`

Plan: a small API, the same for both chips (chip as an enum or a type parameter, decide):
- `Sim::boot(chip, image, board)`: finds the ROM in `ESP32SIM_ROM_DIR` or `.tools/roms`,
  as `fw.py` does.
- `run_for(Duration)`, `run_until_console(text, timeout)`, `console()` and
  `take_console()`, `script(text)`, `press(pin, ms)`, `frame()` as RGB565 pixels and
  `save_png(path)`.
- A hook to change a device model's reading between runs (the TMP102 model has a
  temperature setter; reaching it after the board hands its devices to the bus needs a
  shared handle, check how).
- Golden helpers: compare with `tests/golden/<test>-<chip>.txt`, and rewrite the file
  when an environment variable asks (name to choose), so a change shows up as a diff in
  review.

```rust
// Illustrative only: the shape of a test, not the harness's final API.
#[test]
fn pipeline_raises_an_alarm_s3() -> Result<(), SimError> {
    let mut sim = Sim::boot(Chip::S3, image("ch06_sensor_pipeline"), Board::None)?;
    sim.run_until_console("alarm: high", Duration::from_secs(5))?;
    golden::check("ch06_sensor_pipeline", Chip::S3, sim.console())
}
```

## Determinism and golden files

Plan:
- Why emulated runs repeat exactly: time is the chip's cycle count, inputs are scripted
  on emulated time, and nothing reads the host's clock. Native code and the interpreter
  must agree (`--no-jit`), and the author's earlier projects ran the same firmware for
  16 emulated seconds with identical output on every run.
- What breaks it: `--realtime` and `--web` pacing, NAT to the real network, SNTP without
  a fixed `epoch`, live camera streams, and the host's random numbers. Tests avoid them
  or pin them.
- One golden per chip, since the chips differ: T1's ticks fell 6 ms later on the S3 than
  on the S31 (Chapter 5).
- Keeping goldens cheap: print what matters at `info`, keep timestamps where timing is the
  point and leave them out where it is not, and review every rewrite.
- An emulator upgrade can move a golden (a later revision changed one boot by 72 µs in
  the author's previous book). Moving the pinned revision is a commit of its own, with
  its golden changes.

## Continuous integration

Plan:
- Jobs: format and Clippy (`-D warnings`) for both chips; host tests of the logic crates;
  firmware builds with `cargo +esp-1.98` for the S3 (espup in CI, check an action or a
  cached install) and stable for the S31; images with espflash 4.7.0; the emulated tests
  with the ROMs from esp-rom-elfs 20260528.
- Caching both target directories and the toolchains; a time budget per job.
- What runs on every push and what nightly (long scripted runs, display goldens).

## What each layer can and cannot catch

Plan: a worked list of real bugs from Part I and where each would be caught: an
off-by-one in a ring buffer (host), a wrong register pointer (mock and emulator), a task
that never yields (emulator, as a missing console line), a sensor at the wrong address
(emulator), a timing margin on a real bus (board only), an unmodeled register (emulator
`--log-periph`, then a board).

## The example: tests for Chapters 6 and 9

Plan: `ch06-sensor-pipeline-logic`'s host tests; the TMP102 driver's mock tests; and in
`code/host/tests/`, emulated runs of `ch06_sensor_pipeline` on both chips and of
`ch09_tmp102` on the S3's `custom` board, one with the model's temperature changed
between runs so that an alarm fires.

## The Lab Monitor

Plan: the harness becomes the capstone's test bench: Chapter 24 adds the Lab Monitor's
own board model to it, and Chapter 25 runs a golden on each chip in CI.

## On a board

Plan: the emulated tests do not replace a board run before a release. Compare a board's
console with the emulated golden (timestamps will differ), and keep a short checklist per
chapter for what only silicon shows (Chapter 26).

> [!IMPORTANT]
> **Open questions.** Write `sim-harness` before this chapter (plan, Section 15) and
> check every library name above against `50efed94`: the machine functions, the
> `custom` board's constructor, the console fields, and how a test reaches a device
> model's setter. Decide how logic crates are tested on the host inside a workspace whose
> other crates need a chip feature. Pin `embedded-hal-mock` and check its async I²C mock.
> Check whether CI can install `esp-1.98` reliably and how long the emulated tests take
> on a CI runner. Agree the golden layout and the variable that rewrites goldens with
> `tools/run_examples.py`, so that the book's runner and the tests share one set.
