# Chapter 7 · Logging, Panics and Debugging in an Emulator

> [!NOTE]
> **Sketch, 7 December 2026.** Part I, seventh and last chapter. Builds on Chapter 1
> (`tools/fw.py`, `--exit-on`), Chapter 2 (the boot chain, the memory map, `ch02_panic`),
> Chapter 5 (one cooperative executor) and Chapter 6 (the pipeline). Chips: S3 yes, S31
> yes (T1). Boards: any; the planted I²C bug uses `custom` (S3) and `mosaico` (S31).
> Crates: `esp-println` 0.18.0 (features `log-04`, `defmt-espflash`), `log` 0.4, `defmt`
> (1.2.0 in the registry; pin in T13), `esp-backtrace` 0.20.0, espflash 4.7.0, and
> `defmt-print` (check). Trials: T13 (defmt over esp-println in the emulator, decoded on
> the host). Plan: Sections 4.2, 5.2, 11 (Chapter 7), decisions 10 and 14, open decision 5.

Until now, every program in this book has worked. Yours will not, at least not at first,
and on a microcontroller the usual tools are missing: there is no debugger attached by
default, no core dump, and a crash often looks like silence. This chapter is about seeing
what firmware does. It starts with the tools you will use on any board, logging and panic
backtraces, and then turns to what only an emulator can give you: a trace of every call
to a function, a profile of where the time went, and a log of every register the firmware
touched that the emulator does not know.

That last one matters more than it sounds. When a program misbehaves in esp32sim, there
are two suspects: your code, and the emulator's model of the chip. The emulator is honest
about its limits, and its tools tell you which suspect to look at. When the emulator is
the culprit, the right response is a good bug report, and the chapter ends with one: the
report that got esp-hal firmware running on esp32sim in the first place.

**In this chapter you will learn:**
- how to log with `esp-println` through `log` and through `defmt`, and when each is right
- how to read a panic backtrace and turn its addresses into function names
- how to use esp32sim's `--elf`, `--trace-fn`, `--profile-blocks`, `--log-periph` and
  `--debug` to find a bug
- how emulated time differs from wall time, and what `--realtime` and `--web` change
- what the emulator cannot show you, and how to tell when you have reached its limits
- how to write an emulator bug report that gets fixed

## Printing and logging

Plan:
- `esp_println::println!` as used so far: which console it prints on (esp-println's
  `auto` mode prints on both UART0 and USB-Serial-JTAG on the emulated S3, so
  `--console all` shows every line twice; `fw.py` passes `--console usb`, T1).
- `log` with esp-println's logger (feature `log-04`):
  `esp_println::logger::init_logger_from_env()` reads `ESP_LOG` at build time; the workspace's `.cargo/config.toml` already sets
  `ESP_LOG = "info"`. Levels, targets per module, and filtering by module.
- `defmt`: format strings stay in the ELF and the wire carries indices and raw values, so
  logging is smaller and faster. esp-println's `defmt-espflash` feature frames it with
  rzCOBS. The host decodes it with the ELF: `espflash monitor` on a board, and in the
  emulator the console's raw bytes piped into a decoder (`defmt-print`, check), which is
  Trial T13.
- `esp-backtrace` features: `panic-handler`, `println`, and `defmt` instead of `println`.

| | `log` + esp-println | `defmt` |
| --- | --- | --- |
| Formatting | on the chip | on the host, from the ELF |
| Image size and speed | larger, slower | smaller, faster |
| Emulator console | readable as it is | needs a decoder (T13) |
| Tooling | any serial terminal | espflash, `defmt-print` (check) |

Plan: the book's default after this chapter is open decision 5 of the plan. The chapter
gives the trade-off and states the choice.

## Panics and backtraces

Plan:
- What `esp-backtrace`'s panic handler prints: the message, the location, and a list of
  return addresses (`ESP_BACKTRACE_CONFIG_BACKTRACE_FRAMES` frames, configurable).
- Symbolizing: addresses against the ELF, with `addr2line` for the target or espflash's
  monitor (check which tools ship with each toolchain); in the emulator, `--elf` already
  gives esp32sim the symbols for its own logs.
- **S31:** walking the stack on RISC-V needs frame pointers. The workspace's
  `.cargo/config.toml` passes `-C force-frame-pointers` for the S31 target for that reason.
- Panics against exceptions: a load from an unmapped address is a CPU exception, which
  esp-hal's exception handler reports differently from a Rust panic. Show both, with
  `ch02_panic` as the reference.
- After the panic: the chip halts or resets (`halt-cores` feature, check the default).
  Chapter 23 keeps a crash record across the reset.

## The emulator's debugging tools

Draft: esp32sim knows every instruction your firmware executes and every register it
touches, and it can tell you about them without changing the program. Give it the
application's ELF with `--elf` and it can name functions; `tools/fw.py` always passes it.
The flags below cost nothing until you use them, and most of them leave the run's timing
alone, so the bug you are chasing does not move away while you look at it.

| Flag | What it shows | Cost | Reach for it when |
| --- | --- | --- | --- |
| `--trace-fn PREFIX` | every call to matching functions, with arguments and caller; `$` for an exact name | small | a function is called too often, never, or with the wrong values |
| `--profile-blocks` | time per function, at full speed; needs `--elf` | none to timing | a task hogs the executor |
| `--profile` | top PCs by instruction count; idle shows as a hot `waiti` | single-steps | you need instruction-level detail |
| `--log-periph` | the first access to every register the emulator does not model | small | something works on a board and not here, or the reverse |
| `--debug AREAS` | what a model prints (`i2c`, `spi`, `gdma`, `rom`, `mmio`, …) | output volume | a bus transfer goes wrong |

Plan:
- Also named: `--break PC`, `--watch ADDR`, `--peek ADDR,N`, `--disasm ADDR,N`,
  `--stop-after-exceptions N`, `--coverage`, `--irq-latency`, `--vcd F`.
- `--no-jit` as the oracle: native code and the interpreter must give identical results,
  so a difference between them is an emulator bug, not yours.
- A real case from T1: on the S31, esp32sim reported three refused accesses in the clock
  and reset block's range (`0x20581048`, `0x20581064`, `0x20587118`). The firmware ran
  correctly anyway. The chapter shows how to decide that such a line is harmless: which
  esp-hal function made the access (`--trace-fn`, `--break`), what the TRM says the
  register does, and whether anything the program needs depends on it.
- **S31:** esp32sim's S31 support is a draft, and unknown accesses there report a typed
  fault with the guest PC (`docs/esp32s31.md`). Expect more of these lines on the S31.

## Emulated time and wall time

Plan:
- Emulated time is the chip's own clock, derived from its cycle counter; it does not
  depend on how fast your computer is. T1's `ch01_hello` ended at 1.506 s of emulated time
  on the S3 and 1.504 s on the S31, after 1.7 s and 3.1 s of wall time.
- Runs are deterministic: the same image and the same inputs give the same output, line
  for line and microsecond for microsecond. That is the basis of Chapter 10's goldens.
- `--max-seconds` stops at an emulated time, `--timeout` at a wall time. `--realtime`
  paces the run to the wall clock without the UI; `--web PORT` serves the board's page and
  implies real time. Both are for watching and interacting, not for tests.

## What the emulator does not show

Draft: An emulator that runs your firmware correctly has checked a great deal: the
structure of the program, the drivers' register sequences, the logic, the protocols. It
has not checked timing, because without a cost model esp32sim does not price
instructions or cache misses as silicon does. It has not checked analog behavior, radio
physics or power. Some watchdogs exist only as registers: the timer groups' watchdogs
never fire. A program that relies on any of these can pass every emulated test and fail
on a board.

Plan:
- Signs that you have reached the limits: `--log-periph` lines in the code path you care
  about, refused accesses, behavior that contradicts the TRM, a JIT/interpreter
  difference, and results that depend on timing you never set.
- What to do then: check `docs/peripherals.md` and the chip's page, look for an existing
  issue, reduce the case, and report it (next section). Keep a fallback in the meantime,
  as the book does (plan, decision 14).

## Reporting an emulator bug

Draft: In October 2026 the author ran esp-hal 1.2.2 firmware with esp-rtos and Embassy on
the emulated S3 and C6 and found that it stopped, at boot or at its first timer wait. The
causes were five gaps that ESP-IDF firmware never exercised. The report, esp32sim issue
#280, listed them as five numbered items. Each item said what esp-hal does and where in
its source, what the model did instead, and what the chip does, with the ESP-IDF register
header, the TRM or a reading from a board as the evidence. Three items were clear fixes
and came as a pull request, #281, one commit per item: SYSTIMER's reset value, so that
time advances from power-on; the timer groups' divider and alarms; and the S3's byte
access to its radio's analog registers. One item, an I²C status bit whose esp-hal reading
contradicted the register's documented meaning, was asked as a question rather than
fixed, and another contributor's #282 settled it. The last, a CPU register's value at the
application's entry, came with a reading from a real S3 and was taken on by the
maintainers.

Plan:
- What made it work: the versions and the setup first; one finding per item; evidence
  for each; a fix only where the evidence was solid, a question where it was not; a
  reading from silicon where the emulator and the documentation disagreed; an offer to
  split the pull request. Both pull requests were reviewed within a day and merged on
  24 and 25 October, and release `v0.4.0` (15 November) contains them.
- A checklist for the reader's own report, and the plan's policy: report upstream, keep
  a fallback until the fix is merged (#392, #396 and #452 followed the same path for the
  S31).

## The example: `ch07_find_the_bug`

Plan: one firmware on both chips with three planted bugs, each found with one tool.
1. A panic deep in the pipeline (an index one past a buffer's end): read the backtrace,
   symbolize it, fix it.
2. A task that never yields (a blocking delay inside an async task) starves the
   heartbeat: `--profile-blocks` shows the hot function, `--trace-fn` confirms who calls it.
3. A sensor at the wrong I²C address: `--debug i2c` shows the NACK (S3 `custom`; on the
   S31, a Mosaico device).
Each bug has a golden "before" and "after" console. A fourth section shows a
`--log-periph` line that is the emulator's, not the program's.

## The Lab Monitor

Plan: logging conventions for the rest of the book: one `log` target per subsystem
(sensors, ui, net, storage), levels chosen so that `info` stays readable in a golden file.

## On a board

Plan: `espflash monitor` with the ELF decodes backtraces and defmt. On silicon, timing
bugs appear that the emulator hid, watchdogs fire, and a hard fault may leave nothing on
the console; that is when a probe and `probe-rs` help (pointer only, check its ESP32-S3
and S31 support).

> [!IMPORTANT]
> **Open questions.** Run T13 before writing: defmt through esp-println's
> `defmt-espflash` in the emulator, and how the console's bytes reach a decoder (does
> esp32sim pass binary console output through unchanged?). Check the symbolizing tools
> for both toolchains, esp-backtrace's behavior after a panic, and `defmt-print`'s name
> and version. Reproduce T1's refused S31 accesses with `--log-periph` and identify the
> esp-hal code behind them (T2 may turn them into an issue). Verify that
> `--profile-blocks` and `--trace-fn` work on the S31 (RISC-V) as on the S3. Settle open
> decision 5 (`log` or `defmt` as the default). Keep the #280 story a summary, and link
> the issue and pull requests rather than quoting them.
