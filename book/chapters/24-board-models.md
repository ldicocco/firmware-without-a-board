# Chapter 24 · The Emulator as a Library: Boards of Your Own

> [!NOTE]
> **Sketch, 7 December 2026.** Part V, first chapter. Builds on Chapter 10 (esp32sim as
> a library in the harness), Chapter 9 (the I²C sensors), Chapters 14 and 15 (the boards'
> panels and touch) and Chapter 21 (flash). Chips: both through the library (the S3's and
> the S31's chip crates); `socket:` boards on the S3 only of the book's chips (esp32sim
> carries them for the classic ESP32, the S3 and the C6). Boards: `waveshare-lcd4b` (S3)
> and `mosaico` (S31), wrapped. Crates: esp32sim's `esp-soc`, `esp32s3` and `esp32s31`
> (renamed `esp32sim-s31` on the host) at the pinned git revision; the book's `lab-board`.
> Trials: T14. Plan: Sections 4 (idea 7), 9, 10 and 12.

For twenty-three chapters the emulator has been a tool: a program you run with flags,
whose boards someone else wrote. This chapter opens it. esp32sim is a Rust workspace,
and everything the command line does is a library call you can make yourself. In
particular, a board is not a configuration file but a trait. The chip produces events
(a pin changed, an SPI transfer went out, an I²C device was addressed) and the board
decides what they mean: a lit LED, a frame on a panel, a temperature to answer with.

The Lab Monitor needs this. Its sensors sit on boards that the emulator models without
them: `waveshare-lcd4b` has a panel, touch and an audio codec, but no AHT20, BMP280,
INA226, TCS34725 or AMG8833. The `custom` board has those sensors but not that board's
RGB panel, touch controller and I/O expander. The book's answer is a board of its own,
`lab-board`, that wraps the existing board for each chip and adds the Lab Monitor's
sensors from esp32sim's device models, exactly as a hardware designer would add them to
a carrier PCB. Firmware tests then run against the board the product will have, not
the nearest board the emulator happens to ship.

The chapter ends with a board in another process. With `--board socket:`, a program in
any language, here a small physics simulation, plays a device on the chip's UART or
GPIO pins and keeps emulated time with the emulator, so the run stays reproducible.
Last, it shows how to give a model back to esp32sim, since a board that helps you will
help the next person too.

**In this chapter you will learn:**
- how esp32sim is organized: `emu-core`, `esp-soc`, `esp-periph`, the CPU crates and the
  chip crates
- what the `BoardModel` trait asks of a board, hook by hook
- how to compose a board from existing boards and device models, on both chips
- how to share pin and address assignments between the firmware and its board model
- how a board in another process keeps emulated time
- how to write golden tests against a custom board
- how to contribute a model upstream

## How esp32sim is built

Plan:
- The crates (from `docs/architecture.md`): `emu-core` (the bus contract, the core
  trait, clocks), `esp-soc` (`Machine<S: Soc>`, the scheduler, the `BoardModel` trait,
  chip-neutral devices, Wi-Fi, the network, NAT and BLE), `esp-periph` (the peripheral
  IP the chips share, the `I2cDevice` trait), the cores (`xtensa-lx7`, `riscv-rv32`),
  and one crate per chip (`esp32s3`, `esp32s31`, ...). The CLI and the WebAssembly
  build are front ends over the same machine.
- One emulated step as a diagram (`ch24-machine.dot`): cores run in quanta, devices see
  time, the bus calls the board.
- The SoC never knows its board; `make_board(name)` maps `--board` to one.

## The `BoardModel` trait

Plan:
- The trait as `docs/boards.md` lists it, grouped: outputs the board observes
  (`gpio_changes`, `gpio_output_at`, `spi_transfer`, `spi_transfer_pins`, `rmt_frame`,
  `uart_tx`), inputs it provides (`i2c_devices`, `uart_rx`, `take_edges`,
  `input_levels`, `touch_at`), time (`next_deadline`, `advance_to`, in `VirtualCycle`),
  what the UI and the PNG show (`display`, `leds`, `named_pin`, `encoder`), and the
  end-of-run `report`. Every method has a default, so a board implements only what it
  uses.
- `guest_reset`: the board persists across a chip reset and is told the cause.
- After assigning `bus.board`, `bus.attach_board_devices()` attaches its I²C devices
  and refreshes the bus's view of its capabilities.

## The Lab Monitor's board

Plan:
- `lab-board` (host crate): a `LabBoard` that owns the chip's own board, made with the
  chip crate's `make_board("waveshare-lcd4b")` or `make_board("mosaico")`, delegates
  every hook to it, and adds the Lab Monitor's sensors to `i2c_devices` from esp-soc's
  device models (AHT20, BMP280, INA226, TCS34725, AMG8833).
- Addresses are a design decision, not a detail. On `waveshare-lcd4b`'s I²C0 the
  ES7210 codec already sits at 0x40, the INA226's default, so the INA226 moves to
  another of its addresses. On the Mosaico the BMI270 sits at 0x69, so the AMG8833
  takes 0x68. The chapter shows the address map of each board as a table.
- Inputs: scripted sensor values and slow drifts (a lab warming up over an afternoon)
  through the models' setters (`set_reading` on the AHT20, `set_input` on the INA226;
  check the others). `i2c_devices` hands the devices over boxed, so the board keeps a
  shared handle to change them later (check the pattern the built-in boards use).
- The board's `report()`: readings served per sensor, display frames, LED changes.

> [!NOTE]
> **S31:** the library path works on the S31 as on the S3 (cube-exploration's
> `cube-board` is an S31 board model). What the S31 lacks is the CLI's `--board
> custom --device` and the `socket:` board; `lab-board` is the way to add parts there.

## One source of truth for pins and addresses

cube-exploration's `cube-board` crate shows a pattern worth copying. Its board
is `no_std` data: pins, buses, clocks and the order of its LEDs, in a crate that the
firmware and the board model both depend on. The firmware takes its pins from that data,
and the model reads the same data, so they cannot disagree about which GPIO the
touch sensor is on. The Lab Monitor's board-support crates (Chapter 25) and `lab-board`
share one such module of pins and addresses (its name to decide) in the same way.

## A board in another process

Plan:
- `--board socket:PATH` or `tcp:HOST:PORT`: the emulator connects, and every board call
  becomes a JSON line. The peer promises `quiet_until` (it says nothing before then) and
  `latency` (it answers no sooner than that), so the emulator runs freely between
  `sync`s and the run stays reproducible with a deterministic peer.
- What crosses: UART bytes with their route and baud, GPIO outputs the peer asked for,
  GPIO inputs it drives, resets. Not I²C or SPI: an I²C read needs its answer at once.
- The example peer: a thermal model of a small bench oven, written in Python, that
  answers on UART as a serial temperature probe (or a flow sensor's pulses on a GPIO;
  choose in T14), driven by the firmware's heater output on a GPIO. The firmware sees a
  sensor; the peer integrates a physics model in emulated time.
- Compared with `--uart1-tcp`: wall time and interactive tools versus emulated time and
  reproducible runs.

> [!NOTE]
> **Emulator:** the socket board carries the UARTs and GPIO of the classic ESP32, the S3
> and the C6. The S31's bus calls neither `uart_tx` nor `gpio_output_at` yet, so on the
> S31 a device in another process is not possible today.

## Golden tests on a custom board

Plan:
- The harness of Chapter 10 takes a board: boot the Lab Monitor firmware on `LabBoard`,
  script a lab warming up and a bench supply drawing too much current, wait for the
  alarm line, capture the panel, and compare with golden files.
- Determinism: the board must derive everything from emulated time, never from the
  host's clock or thread timing.

## Contributing a model upstream

Plan:
- `docs/adding.md`'s recipes: a device as `I2cDevice` or `Device`, a board as one
  `impl BoardModel`, one arm in `make_board`, a run script under `examples/<board>/`
  and a row in `docs/boards.md`.
- What a pull request to esp32sim shows: tests, a golden run, and evidence that the
  change costs nothing to firmware that does not use it (as cube-exploration found).
- The book's policy (decision 14): an issue first, a fallback in the book until merged.

## The example

- `lab-board` (host crate) with `LabBoard` for both chips and its tests; the Chapter 6
  and 9 firmware booted on it as a first check.
- The socket peer in `code/host/` (Python) and its run with the S3.

## The Lab Monitor

The board model the capstone is tested on, for both chips, with scripted
environments; and the shared pin and address data its board-support crates use.

## On a board

- When the PCB exists, compare its schematic with `lab-board`'s address map and pin
  table line by line; the model is a claim about the hardware.
- A logic analyzer capture of the real I²C bus against the board's report.

> [!IMPORTANT]
> **Open questions.** T14: can a board wrap `waveshare-lcd4b` and `mosaico` from their
> chip crates and add esp-soc's device models (the plan's T14 says "`esp-periph` I²C
> device models"; the models live in `esp-soc/src/devices/`, the `I2cDevice` trait in
> `esp-periph`); how a board keeps a handle on a device it has handed over boxed; does
> an S31 machine attach extra I²C devices on the Mosaico's I2C0 next to its own. Check
> every trait method's signature at the pinned revision. Choose the socket peer's device.
> Risk: esp32sim's library API is not stable between revisions; the book pins one and
> Appendix E records changes.
