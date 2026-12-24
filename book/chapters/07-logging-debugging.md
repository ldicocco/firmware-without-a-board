# Chapter 7 · Logging, Panics and Debugging in an Emulator

So far, every program in this book has worked. Yours will not, at least not at first,
and on a microcontroller the usual tools are missing: no debugger attached by default,
no core dump, and a crash that often looks like silence. This chapter is about seeing
what firmware does. It starts with the tools you have on any board, logging and panic
backtraces, and then turns to what only an emulator gives you: a profile of where the
instructions went, a trace of every call to a function, a stop at the moment a
variable changes, and a log of the registers the firmware touched that the emulator
does not know.

When a program misbehaves in esp32sim, there are two suspects: your code, and the
emulator's model of the chip. The emulator's tools tell you which one to look at. When
it is the emulator, the right response is a good bug report, and the chapter ends with
one: the report that got esp-hal firmware running on esp32sim in the first place.

**In this chapter you will learn:**

- how to log with esp-println through `log` and through `defmt`, and when each is right
- how to read a backtrace through inlined code, and how a CPU exception differs from a
  panic
- how to find bugs with esp32sim's `--profile-blocks`, `--trace-fn`, `--watch` and
  `--break`
- how to follow a lead in the emulator's report with `--log-periph` and `--debug`
- how emulated time differs from wall time, and what `--realtime` and `--web` change
- what the emulator cannot show you, how to tell when you have reached its limits, and
  how to report an emulator bug so that it gets fixed

Every run in this chapter is emulated: esp32sim 0.5.0, on its default board for `fw.py`
(`--board none`), with the S3 image built with `esp-1.100`.

## Three bugs in one run

`ch07_find_the_bug` is a small temperature monitor. A sampler task reads a simulated
probe every 100 ms, corrects each reading by a calibration offset, keeps a moving
average of the last eight, and raises an alarm above a limit. A heartbeat task wakes
every 250 ms and says whether it woke on time. Before the tasks start, `main`
calibrates the probe against a reference thermometer that reads 21,750 m°C while the
probe reads 21,400, so the offset should be +350.

The program has three planted bugs. Run it:

```sh
tools/fw.py s3 run -p ch07-debugging --bin ch07_find_the_bug -- --max-seconds 2
```

```text
INFO (6) - ch07: monitoring a probe on the esp32s3
INFO (181) - sample 1: 51400 m°C, mean 51400 m°C
WARN (181) - alarm: mean 51400 m°C above the limit of 350 m°C
INFO (281) - sample 2: 51650 m°C, mean 51525 m°C
WARN (281) - alarm: mean 51525 m°C above the limit of 350 m°C
WARN (281) - heartbeat 1: 25 ms late
INFO (381) - sample 3: 51900 m°C, mean 51650 m°C
WARN (381) - alarm: mean 51650 m°C above the limit of 350 m°C
INFO (481) - sample 4: 52300 m°C, mean 51812 m°C
WARN (481) - alarm: mean 51812 m°C above the limit of 350 m°C
INFO (506) - heartbeat 2
INFO (581) - sample 5: 52050 m°C, mean 51860 m°C
WARN (581) - alarm: mean 51860 m°C above the limit of 350 m°C
INFO (681) - sample 6: 51800 m°C, mean 51850 m°C
WARN (681) - alarm: mean 51850 m°C above the limit of 350 m°C
INFO (781) - sample 7: 51400 m°C, mean 51785 m°C
WARN (781) - alarm: mean 51785 m°C above the limit of 350 m°C
WARN (781) - heartbeat 3: 25 ms late
INFO (881) - sample 8: 51650 m°C, mean 51768 m°C
WARN (881) - alarm: mean 51768 m°C above the limit of 350 m°C
====================== PANIC ======================
panicked at ch07-debugging/src/bin/ch07_find_the_bug.rs:75:9:
index out of bounds: the len is 8 but the index is 8
Backtrace:
0x42013a11
0x4201428b
0x4201127c
0x42010c99
0x42010b59
0x420136ad
0x4037872e
```

A program that panics never prints a last line to wait for, so the run has no
`--exit-on`, only two emulated seconds. Read the output as symptoms:

1. **The program panics** at the ninth sample with an index out of bounds, on line 75.
2. **The heartbeat is late.** It should come every 250 ms. Twice it comes 25 ms late,
   each time just after a sample.
3. **The readings are wrong.** The probe reads about 21,500 m°C, yet every sample is
   above 51,000, and the alarm limit is 350 m°C instead of 30,000. The values are off
   by 30,000, and the limit equals the offset that the calibration should have stored.

The S31 prints the same lines with the same values, every timestamp 6 ms earlier
(Chapter 5 explains where each chip's clock starts), and a backtrace with other
addresses. Each symptom leads to one of the chapter's tools: the panic to the
backtrace, the late heartbeat to the profiler and the call trace, and the wrong values
to a watchpoint. First, though, the log lines themselves.

## Logging with `log` and with `defmt`

Until now the book's programs have printed with `esp_println::println!`. A real
firmware wants more: a level for each message, so that you can turn the noise down
without deleting lines, a timestamp, and a filter per module. Two crates provide that,
and esp-println is the back end for both.

### The `log` facade

`log` is the crate that desktop Rust programs use. Code calls `info!` or `warn!`, and
whichever *logger* the program installed decides where the text goes: env_logger on a
desktop, esp-println's logger here, on the same console as `println!`. This chapter's
crate declares esp-println and esp-backtrace itself, to choose their features:

```toml
# esp-println and esp-backtrace are declared here rather than taken from the
# workspace, to turn off their default `colors` feature: color codes would end
# up in golden files and in logs written to a file. `log-04` installs a `log`
# logger, `defmt-espflash` a defmt global logger, both on the same console, and
# `timestamp` asks the program for the time (`_esp_println_timestamp`).
esp-println = { version = "0.19.0", default-features = false, features = [
    "auto",
    "critical-section",
    "log-04",
    "defmt-espflash",
    "timestamp",
] }
esp-backtrace = { version = "0.21.0", default-features = false, features = [
    "panic-handler",
    "println",
] }
embassy-executor = { workspace = true }
embassy-time = { workspace = true }
log = { workspace = true }
defmt = "1.2.0"
```

`log-04` provides the logger for `log` 0.4. `timestamp` makes the logger ask your
program for the time before each line, through a function with a fixed name that you
define:

```rust
/// esp-println's `timestamp` feature asks the program for the time, in
/// milliseconds since the chip's timer started, for every log line.
#[unsafe(no_mangle)]
pub extern "Rust" fn _esp_println_timestamp() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}
```

`#[unsafe(no_mangle)]` keeps the name as written, so the linker can match it to the
declaration inside esp-println. `Instant::now()` reads the SYSTIMER, which counts from
power-on on the S3 and from `esp_hal::init` on the S31 (Chapter 5). One line installs
the logger:

```rust
esp_println::logger::init_logger_from_env();
```

Then the `log` macros work as they do anywhere:

```rust
let delay = Delay::new();
info!("log on the {}", esp_hal::chip!());
for (probe, millikelvin) in (1..=3).zip([293_150, 294_650, 301_900]) {
    delay.delay_millis(100);
    let reading = Reading { probe, millikelvin };
    info!("sample {reading}");
    if millikelvin > 300_000 {
        warn!("probe {probe} above 300 K: {millikelvin} mK");
    }
    debug!("not printed unless ESP_LOG allows debug");
}
```

`ch07_log` on the S3 prints:

```text
ch07_log: plain text still works
INFO (6) - log on the esp32s3
INFO (106) - sample probe 1: 293150 mK
INFO (206) - sample probe 2: 294650 mK
INFO (306) - sample probe 3: 301900 mK
WARN (306) - probe 3 above 300 K: 301900 mK
ch07_log: done
```

Each log line has the level, the timestamp in milliseconds, and the message. The plain
`println!` lines pass through unchanged. The `debug!` line is missing on purpose.

`init_logger_from_env` does not read an environment on the chip, which has none.
esp-println's build script reads `ESP_LOG` when the crate is *compiled*. The
workspace's `.cargo/config.toml` sets `ESP_LOG = "info"`; a value in your shell wins,
and cargo rebuilds esp-println when it changes:

```sh
ESP_LOG=debug tools/fw.py s31 run -p ch07-debugging --bin ch07_log -- \
    --exit-on "ch07_log: done" --max-seconds 5
```

That prints the three `DEBUG` lines too. `ESP_LOG` takes `RUST_LOG`'s syntax: a
default level, then `target=level` pairs, where a message's target is the module it
was logged from. `ESP_LOG="info,ch07_log=warn"` keeps `ch07_log`'s warnings and every
other module's `info`. Filtered lines are still compiled; the logger discards them at
run time, before formatting.

The manifest turns off one default feature of esp-println and esp-backtrace, `colors`,
which wraps each level in terminal escape codes (Chapter 2's panic output showed them).
They look fine in a terminal and are noise in a file or a golden.

### `defmt`: formatting on the host

Every `info!` above formats its message on the chip, and every character goes over
the wire. defmt ("deferred formatting") moves that work to the host. Each format string
is stored in a section of the ELF that is never flashed, the chip sends only the
string's index and the raw bytes of the arguments, and a program on the host formats
the message from the same ELF. The macros look familiar:

```rust
/// One sample of the bench's temperature probe.
#[derive(defmt::Format)]
struct Reading {
    probe: u8,
    millikelvin: u32,
}
```

```rust
let delay = Delay::new();
defmt::info!("defmt on the {=str}", esp_hal::chip!());
for (probe, millikelvin) in (1..=3).zip([293_150, 294_650, 301_900]) {
    delay.delay_millis(100);
    let reading = Reading { probe, millikelvin };
    defmt::info!("sample {}", reading);
    if millikelvin > 300_000 {
        defmt::warn!("probe {=u8} above 300 K: {=u32} mK", probe, millikelvin);
    }
    defmt::debug!("not in the image unless DEFMT_LOG allows debug");
}
```

`#[derive(defmt::Format)]` plays the role of `Debug`, with the field names left in
the ELF. The `{=u8}` and `{=str}` hints fix an argument's wire type; a plain `{}` works
for any `defmt::Format` type.

The crate's manifest has `defmt` 1.2.0, which esp-println 0.19.0's `defmt-espflash`
feature accepts (it asks for 1.1). That feature makes esp-println defmt's *global
logger* and frames each message with rzCOBS, an encoding in which each frame starts
with the bytes `0xFF 0x00`, so a reader can find a message in the middle of a stream.
The linker needs defmt's script, which the build script adds:

```rust
//! Links with the linker script `linkall.x`, which esp-bootloader-esp-idf's build
//! script writes for the chip and puts on the linker's search path, and with
//! defmt's, `defmt.x`, which keeps defmt's format strings in the ELF for the host
//! to read.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-link-arg=-Tlinkall.x");
    println!("cargo::rustc-link-arg=-Tdefmt.x");
    // defmt filters its log levels at compile time, from `DEFMT_LOG` (like
    // `RUST_LOG`). Without it only errors are kept; this crate's default is
    // `info`.
    println!("cargo::rerun-if-env-changed=DEFMT_LOG");
    if std::env::var_os("DEFMT_LOG").is_none() {
        println!("cargo::rustc-env=DEFMT_LOG=info");
    }
}
```

defmt filters at *compile time*: a `debug!` that `DEFMT_LOG` does not allow is not in
the image. With no `DEFMT_LOG`, defmt keeps only errors, so the build script sets
`info` as this crate's default.

The console now carries binary data. esp32sim writes the console's bytes to standard
output unchanged, and its own `[emu]` lines to standard error, so you can pipe a run
into a decoder. On the S31, the bytes after the first `println!` line look like this:

```text
00000020: 6b73 0aff 0000 017e 0877 6573 7033 3273  ks.....~.wesp32s
00000030: 3331 8100 ff00 0264 7a04 011e 1779 047c  31.....dz....y.|
00000040: 00ff 0002 c87a 0402 fa17 7e04 7c00 ff00  .....z....~.|...
00000050: 022c 0172 0403 4c17 9b04 7c00 ff00 032c  .,.r..L...|....,
00000060: 0172 034c 9b04 077f 0063 6830 375f 6465  .r.L.....ch07_de
```

Five messages, each starting with `ff 00`. The only readable text is `esp32s31`,
because a `{=str}` argument has to travel as its bytes. The decoder is `defmt-print`,
from the defmt project (version 1.2.0 at the time of writing):

```sh
cargo install defmt-print --locked
```

defmt-print reads the ELF when it starts, so build the program first, then pipe the
run into it:

```sh
tools/fw.py s3 build -p ch07-debugging --bin ch07_defmt
tools/fw.py s3 run -p ch07-debugging --bin ch07_defmt -- \
    --exit-on "ch07_defmt: done" --max-seconds 5 2>/dev/null \
  | defmt-print -e code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch07_defmt
```

```text
0.006 INFO  defmt on the esp32s3
0.106 INFO  sample Reading { probe: 1, millikelvin: 293150 }
0.206 INFO  sample Reading { probe: 2, millikelvin: 294650 }
0.306 INFO  sample Reading { probe: 3, millikelvin: 301900 }
0.306 WARN  probe 3 above 300 K: 301900 mK
```

`2>/dev/null` keeps fw.py's build lines and esp32sim's report out of the pipe. The
timestamps, in seconds, come from the same `_esp_println_timestamp`. defmt-print skips
the text around the frames (the boot log and the `println!` lines) silently;
`--show-skipped-frames` shows it. For the S31, use `s31` and the ELF under
`target/stable/riscv32imafc-unknown-none-elf/`; the output is the same, with
timestamps from 0.000.

> [!NOTE]
> **Emulator:** `tools/run_examples.py` decodes every console as text, and a defmt
> console is not text. So `ch07_defmt`'s harness line passes `--console none`, which
> turns the console off (`--exit-on` still sees it), and the program has no golden file.
> The decoded output above comes from the pipe.

### Which to use

The images differ less than you might expect, because both programs also link
`core::fmt` for `println!` and esp-backtrace:

| | `log` + esp-println | `defmt` + esp-println |
| --- | --- | --- |
| Formatting | on the chip | on the host, from the ELF |
| Five messages on the wire | 191 bytes | 70 bytes |
| S3 application size (`ch07_log`, `ch07_defmt`) | 94,336 bytes | 93,264 bytes |
| Level filter | build time (`ESP_LOG`), checked at run time | build time (`DEFMT_LOG`), compiled out |
| Reading the console | any terminal, a file, a golden | defmt-print or espflash, with the exact ELF |

The real difference is the last row. A defmt log is unreadable without the ELF of the
build that wrote it. A text log can be read by anyone, years later, and works with
every tool in this book: `--exit-on`, `grep`, Chapter 10's golden files.

The book uses `log` from here on. defmt wins on a board with a slow link, when logging
sits on a hot path, and with a debug probe, where defmt over RTT is the usual setup.
The two can share one program and one console, as in this crate. esp-backtrace has a
`defmt` feature too, which excludes `println`. The book's programs log with `info!` for
what a reader of the console should see, `warn!` for what is wrong but survivable, and
`debug!` for detail the default build leaves out, each subsystem from its own module
so that `ESP_LOG` can turn one up alone.

## Panics, backtraces and CPU exceptions

Chapter 2 introduced esp-backtrace's panic handler, the stack walk on both chips, and
`addr2line`. Here is the same tool on a program the way real firmware is built: async
tasks, generics, and functions inlined into each other.

### Reading a backtrace through inlined code

Bug 1's panic printed seven addresses on the S3. Give them to `addr2line` with the
program's ELF:

```sh
xtensa-esp32s3-elf-addr2line -pfiaCs \
    -e code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch07_find_the_bug \
    0x42013a11 0x4201428b 0x4201127c 0x42010c99 0x42010b59 0x420136ad 0x4037872e
```

```text
0x42013a11: core::panicking::panic_fmt at ch07_find_the_bug.1319a6674f3149c8-cgu.0:?
0x4201428b: core::panicking::panic_bounds_check at panicking.rs:271
0x4201127c: <ch07_find_the_bug::MovingAverage>::push at ch07_find_the_bug.rs:75
 (inlined by) ch07_find_the_bug::__sampler_task::__sampler_task_inner_function::{closure#0} at ch07_find_the_bug.rs:121
 (inlined by) <embassy_executor::raw::TaskStorage<ch07_find_the_bug::__sampler_task::__sampler_task_inner_function::{closure#0}>>::poll at mod.rs:253
0x42010c99: <embassy_executor::raw::SyncExecutor>::poll::{closure#0} at mod.rs:479
 (inlined by) <embassy_executor::raw::run_queue::RunQueue>::dequeue_all::<<embassy_executor::raw::SyncExecutor>::poll::{closure#0}> at run_queue.rs:91
 (inlined by) <embassy_executor::raw::SyncExecutor>::poll at mod.rs:472
 (inlined by) <embassy_executor::raw::Executor>::poll at mod.rs:580
 (inlined by) <esp_rtos::embassy::Executor>::run_inner::<ch07_find_the_bug::__main::__xtensa_lx_rt_main::{closure#0}, <esp_rtos::embassy::Executor>::run::NoHooks> at mod.rs:293
0x42010b59: <esp_rtos::embassy::Executor>::run::<ch07_find_the_bug::__main::__xtensa_lx_rt_main::{closure#0}> at mod.rs:234
0x420136ad: ch07_find_the_bug::__main::__xtensa_lx_rt_main at ch07_find_the_bug.rs:160
 (inlined by) main at ch07_find_the_bug.rs:160
0x4037872e: _esp_bootloader_entry at ??:?
```

Seven addresses, fourteen functions. An address belongs to one machine function, but
the optimizer may have merged several source functions into it, and `-i` asks
`addr2line` to unfold them from the debug information. Read the third address from the
inside out. `MovingAverage::push`, at line 75, was inlined into the sampler's `async`
body, at line 121. That body was inlined into `TaskStorage::poll`, the function
through which the executor polls the task. You did not write `poll`; the
`#[embassy_executor::task]` macro and embassy-executor generated it. In a `ch02_panic`
built with `#[inline(never)]`, each function had its own address. In real firmware,
expect a few addresses with long inline chains.

The next three addresses are the executor: `SyncExecutor::poll` takes the ready tasks
off its run queue and polls each one. `esp_rtos::embassy::Executor::run` is the loop
around it, which `#[esp_rtos::main]` started from `main`. Notice what is *not* there:
`main`'s own `async` body. `main` spawned the two tasks and returned long before the
panic. A backtrace shows the stack at the moment of the panic, and in an async program
that is the executor and the one task it was polling. It does not show who spawned the
task, or what the other tasks were waiting for.

So the bug is at line 75, in `push`:

```rust
fn push(&mut self, sample: i32) {
    self.samples[self.next] = sample;
    self.next += 1;
    if self.next > WINDOW {
        self.next = 0;
        self.filled = true;
    }
}
```

The test `self.next > WINDOW` lets `next` reach 8, and the next call writes
`samples[8]`. The message had said as much; the backtrace adds that this `push` is the
sampler's.

The S31's ten addresses, symbolized the same way (the Xtensa `addr2line` reads RISC-V
ELFs too, as Chapter 2 showed), give the same story from `panic_bounds_check` down to
`main`. `panic_fmt` is missing, because RISC-V turned that call into a tail call. The
last three lines repeat the start-up code's address.

### When the CPU faults instead

A panic is your program noticing that something is wrong. A CPU exception is the
hardware noticing: a load from an address where nothing is mapped, a jump into data, an
illegal instruction. esp-hal installs an exception handler that turns the
exception into a panic, so you get esp-backtrace's output either way, but it reads
differently. Here is a read of address `0x10`, added to `ch07_log` for a moment
(Exercise 3 does it), on the S3. The output is shortened: the registry path is cut, and
the `Context` line is cut after its useful part:

```text
====================== PANIC ======================
panicked at …/esp-hal-1.3.0/src/exception_handler/mod.rs:10:5:


Exception occurred on ProCpu 'LoadProhibited'
Context { PC: 1107370968, PS: 396848, A0: 1077380757, A1: 1070446128, A2: 12, A3: 301900, … SAR: 10, EXCCAUSE: 28, EXCVADDR: 16, … }

Backtrace:

0x420129f1
0x40378e0e
0x40378e4a
0x40378707
0x40040020
0x420123d5
```

The location is esp-hal's exception handler, not your code, and it is the same for
every exception. The useful lines are the next two. `LoadProhibited` is the
exception's name: Xtensa's `EXCCAUSE` 28, a load from an address the core refuses.
`EXCVADDR` is the address it refused, 16 or `0x10`. `PC` is where it happened, printed
in decimal: `printf '%x\n' 1107370968` gives `0x420123d8`, which `addr2line` places
at `ch07_log.rs:67`, the inlined `read_volatile`. The backtrace runs the other way
round from a panic's: it starts in the panic machinery and the exception handler
(`__user_exception`, `__default_exception` and `.HandleException`), and ends at
`0x420123d5`, the `PC` less the 3 bytes that esp-backtrace takes off every address on
Xtensa (it expects return addresses, and steps back into the call).

The S31 says the same in RISC-V's terms, with hex addresses:

```text
[ProCpu] Exception 'Load access fault (5)' mepc=0x400034c8, mtval=0x00000010
```

`mepc` is the faulting instruction and `mtval` the address. Its backtrace runs from
esp-hal's exception handler through `_start_trap_rust_hal`, its trap entry, to the
start-up code, and skips the function that faulted. On the S31, read `mepc` with
`addr2line` and ignore the rest.

### After the panic

After the backtrace, esp-backtrace's `abort` prints three empty lines, disables
interrupts and spins forever. Nothing else runs. Three features change the ending.
`halt-cores` stalls the cores through the chip's control registers (on the S3; on the
S31 it does nothing more than the loop). `semihosting` reports the abort to an attached
debugger. `custom-halt` calls a function `custom_halt() -> !` that you define, for
example one that calls `esp_hal::system::software_reset()` to restart the chip.

No watchdog will restart it for you. `esp_hal::init` disables the RTC watchdog and both
timer groups' watchdogs, the ones that the boot ROM and the bootloader may have left
running. A panicked chip in a drawer stays panicked until someone presses reset.
Chapter 23 turns a watchdog back on and keeps a record of the crash across the reset.

In the emulator, a panicked program keeps the emulated time running until
`--max-seconds`, which is why the run above stopped after two seconds and not at the
panic. Make the limit short for a program you expect to panic, and remember that
`--exit-on` with the panic banner would cut the backtrace off (Chapter 2).

## The emulator's debugging tools

esp32sim executes every instruction of your firmware, so it knows things that a board
tells you only through a debug probe, if at all. Its debugging flags read that out
without changing the program. They take names from the ELFs given with `--elf`, which
`tools/fw.py` passes, and from the mask ROM's ELF.

| Flag | What it shows | Speed |
| --- | --- | --- |
| `--profile-blocks` | instructions executed per function | full speed |
| `--trace-fn PREFIX` | every call to matching functions: time, arguments, return address | full speed |
| `--watch ADDR` | stops when the word at ADDR changes, with a register dump | slower |
| `--break PC` | stops when a core reaches PC, with a register dump | slower |
| `--log-periph`, `--debug mmio` | accesses to peripheral registers | full speed, much output |

Several more are worth knowing by name: `--peek ADDR,N` and `--disasm ADDR,N` dump
memory or disassemble at the end of a run, `--coverage` lists the code that ran,
`--irq-latency` measures how long interrupts wait, and `--stop-after-exceptions N` stops
a run that faults in a loop. `.tools/bin/esp32sim --help` and esp32sim's `docs/cli.md`
list them all.

### Where the instructions went: `--profile-blocks`

Bug 2 first. The heartbeat is late, and only just after a sample. Something in the
sampler holds the executor. Chapter 5 described this failure: one cooperative executor
runs one task at a time, and a task that does not `await` keeps the others waiting. The
profiler shows which code ran:

```sh
tools/fw.py s3 run -p ch07-debugging --bin ch07_find_the_bug -- \
    --max-seconds 0.85 --no-dump --profile-blocks 2>&1 \
  | xtensa-esp32s3-elf-c++filt
```

The run stops before the panic. At the end, esp32sim prints the twenty functions that
executed the most instructions (here the first three):

```text
[profile-blocks] top 20 functions of 138071705 instructions (4657 blocks seen)
   98.84%     136464361  <embassy_executor[84cae4ab58a0eb29]::raw::TaskStorage<ch07_find_the_bug[1319a6674f3149c8]::__sampler_task::__sampler_task_inner_function::{closure#0}>>::poll
    0.42%        586257  ets_delay_us
    0.34%        466550  403cd000
```

esp32sim prints symbol names as the ELF stores them, mangled. Piping through
`c++filt`, which espup installed with the Xtensa binutils, turns them back into Rust
paths (with the crates' hashes in brackets). The answer is plain: 98.8% of all
instructions ran inside the sampler task's `poll`. A task that waits on a timer runs
for a few thousand instructions per wake-up. This one ran for 136 million. The fixed
program, profiled the same way, executes 1.6 million instructions in the same 0.85
seconds, a third of them in the ROM's `ets_delay_us`, which `esp_hal::init` calls
while it calibrates the clocks (Chapter 5).

Two things to know about the profile. It counts *instructions*, not time. On the S3 an
idle core sleeps in `waiti`, and esp32sim skips the idle time instead of executing it,
so a well-behaved program's profile is short. (The S31 skips the time in `wfi` too,
but adds the skipped cycles to the report's instruction count; Chapter 5 explains how
to tell whether an S31 program sleeps.) And everything inlined into `poll` counts
as `poll`. The profile names the task, not the line. To get closer, ask when the
executor polled each task.

### Who ran when: `--trace-fn` with Rust names

`--trace-fn PREFIX` logs every call to a function whose name starts with PREFIX. Chapter
2 traced the start-up code, whose functions have plain names. Rust functions have
mangled names, in which a hash comes before the path: `TaskStorage<…>::poll` becomes
something like `_RNvMs1_NtCs3ii5FWGO8nk_16embassy_executor3rawINtB5_11TaskStorage…`. So
take the prefix from the ELF instead of typing it. `nm` lists the symbols, and every
task's `poll` starts with the same characters up to `TaskStorage`:

```sh
ELF=code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch07_find_the_bug
TASKS=$(xtensa-esp32s3-elf-nm "$ELF" | grep -o '_RNv[A-Za-z0-9_]*TaskStorage' | head -1)
tools/fw.py s3 run -p ch07-debugging --bin ch07_find_the_bug -- \
    --max-seconds 0.6 --no-dump --trace-fn "$TASKS" 2>&1 \
  | grep '^\[fn\]' | xtensa-esp32s3-elf-c++filt \
  | sed -E 's/<embassy_executor.*::_+([a-z_]+)_task::.*/\1 task polled/'
```

The `sed` at the end shortens each demangled line to the task's name:

```text
[fn] i=962396 t=0.0040s c0 embassy_main task polled
[fn] i=1532344 t=0.0064s c0 sampler task polled
[fn] i=1533036 t=0.0064s c0 heartbeat task polled
[fn] i=1536255 t=0.1064s c0 sampler task polled
[fn] i=19544953 t=0.2064s c0 sampler task polled
[fn] i=37550859 t=0.2814s c0 heartbeat task polled
[fn] i=37556443 t=0.3064s c0 sampler task polled
[fn] i=55565092 t=0.4064s c0 sampler task polled
[fn] i=73574455 t=0.5064s c0 heartbeat task polled
[fn] i=73577002 t=0.5064s c0 sampler task polled
```

`i` is the number of instructions executed so far, `t` the emulated time. The sampler
is polled every 100 ms, as its `Ticker` asks. Look at the instruction counts: between
the sampler's polls at 0.1064 s and 0.2064 s, the core executed 18 million
instructions. At 240 MHz that is 75 ms of work, inside a single poll. The heartbeat
was due at 0.2564 s and was polled at 0.2814 s, when the sampler's second poll ended.
The heartbeat at 0.5064 s was on time, because the sampler's poll at 0.4064 s had
finished by 0.4814 s.

The 75 ms is `CONVERSION_MS`, and it points straight at `convert`:

```rust
/// Starts a conversion on the probe, waits for it, and returns the reading
/// corrected by the calibration offset.
async fn convert(raw: i32) -> i32 {
    Delay::new().delay_millis(CONVERSION_MS);
    raw + OFFSET.load(Ordering::Relaxed)
}
```

`convert` is an `async fn`, but nothing in it awaits. `Delay::delay_millis` spins the
core for 75 ms, and the executor cannot run anything else until it returns. The
compiler does not warn about an `async fn` that never awaits, and Clippy does not
either, unless you turn on its pedantic `unused_async` lint. The fix is to await a
timer, `Timer::after_millis`, so that the executor can run the heartbeat while the
probe converts.

The S31 shows the same with its own prefix and its own `nm` (the Xtensa `nm` reads the
S31's ELF too): `--profile-blocks` puts 99.3% of the instructions in the sampler's
`poll`, and the trace shows the same gaps.

### Who wrote that: `--watch`

Bug 3: every reading is 30,000 m°C too high. The offset is in a static, `OFFSET`, and
`--watch ADDR` stops the run the first time the 32-bit word at ADDR changes. `nm -C`
gives the address, with demangled names:

```sh
xtensa-esp32s3-elf-nm -C "$ELF" | grep -E 'OFFSET|ALARM_LIMIT'
```

```text
3fc8aa94 d ch07_find_the_bug::ALARM_LIMIT
3fc8b250 b ch07_find_the_bug::OFFSET
```

`b` means `.bss`, statics that start at zero, and `d` means `.data`, statics with an
initial value (Chapter 2). Watch `OFFSET`:

```sh
tools/fw.py s3 run -p ch07-debugging --bin ch07_find_the_bug -- \
    --max-seconds 2 --watch 0x3fc8b250
```

```text
[emu] stop: Watch(1070117456, 0, 30000) — core0 1532125 + core1 0 insns in 0.0s wall = 45.7 Minsn/s; emulated 0.006s (1532160 cycles); 94 exceptions, 1 interrupts
```

The stop line gives the address in decimal, the old value and the new one: 0 became
30,000. The register dump that follows begins with the program counter, named after
its function (shortened here):

```text
core0: pc=42013161 _RNvMs1_NtCsboQNGTFyQvR_16embassy_executor3rawINtB5_11TaskStorageNCNvNvNtCs1DFx3XAJcEK_17ch07_find_the_bug6___main21_____embassy_main_task…
```

That is `main`'s task. `addr2line` unfolds it:

```text
0x42013161: core::sync::atomic::atomic_store::<i32, false> at atomic.rs:4303
 (inlined by) <core::sync::atomic::Atomic<i32>>::store at atomic.rs:3222
 (inlined by) ch07_find_the_bug::apply_calibration at ch07_find_the_bug.rs:100
 (inlined by) ch07_find_the_bug::__main::____embassy_main_task::____embassy_main_task_inner_function::{closure#0} at ch07_find_the_bug.rs:171
 (inlined by) <embassy_executor::raw::TaskStorage<ch07_find_the_bug::__main::____embassy_main_task::____embassy_main_task_inner_function::{closure#0}>>::poll at mod.rs:253
```

The store is in `apply_calibration`, called from line 171. (`addr2line` says line
100 rather than 99, because the optimizer emitted the two stores side by side and the
line table credits the instruction to the next line. In optimized code, trust the
function more than the line.) The value written, 30,000, is not an offset at all. It
is `ALARM_LIMIT_MC`:

```rust
/// Stores what a calibration against the reference thermometer found.
fn apply_calibration(offset: i32, alarm_limit: i32) {
    OFFSET.store(offset, Ordering::Relaxed);
    ALARM_LIMIT.store(alarm_limit, Ordering::Relaxed);
}
```

```rust
let offset = REFERENCE - PROBE[0];
apply_calibration(ALARM_LIMIT_MC, offset);
```

The call on line 171 passes the two arguments in the wrong order. Both are `i32`, so the
compiler cannot object. `apply_calibration` stored the limit, 30,000, as the offset,
and the offset, 350, as the limit, exactly what the third symptom showed. The fix is
to make the mistake impossible to write, with named fields instead of two values in a
row, as the fixed program does below.

`--watch` takes one address and stops at its first change. A variable on a task's
stack moves from call to call, and a static in `.data` is first written by the
bootloader as it loads the image. Exercise 4 shows what that means.

### Stopping at a function: `--break`

`--break PC` stops when a core reaches an address, and the register dump shows the
state there. Take bug 1 again. Instead of reading the backtrace after the fact, stop on
entry to `core::panicking::panic_bounds_check` (`nm -C` puts it at `0x42014268`):

```sh
tools/fw.py s3 run -p ch07-debugging --bin ch07_find_the_bug -- \
    --max-seconds 2 --break 0x42014268
```

```text
[emu] stop: Breakpoint(1107378792) — core0 163614594 + core1 0 insns in 3.3s wall = 48.9 Minsn/s; emulated 0.981s (235534628 cycles); 278 exceptions, 31 interrupts
```

The dump includes the windowed registers:

```text
a8 =8201127f a9 =00000001 a10=00000008 a11=00000008 a12=3c0016fc a13=000124f8 a14=00000001 a15=0000003f
```

On the S3 a function's arguments arrive in its caller's `a10`, `a11` and so on, and a
breakpoint on the first instruction sees them before the window moves: the index 8 and
the length 8. `a8` holds the return address, `0x8201127f`, whose top two bits encode the
size of the call (Chapter 2). With `0x4` in their place, it is `0x4201127f`, the return
into `push`, 3 bytes past the backtrace's `0x4201127c`. The breakpoint slows the run: it
took a few seconds of wall time instead of under one. On the S31, the dump shows only
the program counter and a few control registers, not the general registers.

### `--no-jit`: the oracle

On a 64-bit Arm or x86 host running macOS or Linux, esp32sim compiles the firmware's
code into native machine code as it goes, and runs most blocks that way. `--no-jit`
runs every block through the interpreter instead. The two must produce identical
results, so if a run behaves differently with `--no-jit`, the emulator has a bug, not
your program. `ch07_find_the_bug` printed the same output both ways. The interpreter is
slower: the program's two emulated seconds took about 3.6 seconds of wall time with
`--no-jit`, against about 3 without.

## Following a lead: `--log-periph` and `--debug`

Chapter 1 noted that esp32sim's end-of-run report is the first place to look when a
program misbehaves, and promised to show how to follow one of its leads. The question
is always the same: did the program touch something that the emulator does not model,
and does it matter?

### On the S3

`--log-periph` prints the first read and the first write of every peripheral register
that esp32sim has no model for, with the program counter of the access. Run the fixed
program with it:

```sh
tools/fw.py s3 run -p ch07-debugging --bin ch07_bugs_fixed -- \
    --exit-on "ch07: 12 samples, done" --max-seconds 3 --log-periph 2>&1 \
  | grep '^\[periph\]'
```

It prints 46 lines. Most have a program counter in the mask ROM (`0x4000_0000` and up)
or in the bootloader (`0x403c_xxxx`). Lines with a program counter in flash
(`0x42xx_xxxx`) are your program's, and there are thirteen:

```text
[periph] W APB_CTRL+0x0a8 (0x600260a8) = 0x0 pc=0x42012764
[periph] R APB_CTRL+0x09c (0x6002609c)  pc=0x42012863
[periph] W APB_CTRL+0x09c (0x6002609c) = 0x0 pc=0x4201286d
[periph] R BB+0x054 (0x6001d054)  pc=0x42012875
[periph] W BB+0x054 (0x6001d054) = 0x0 pc=0x4201287f
[periph] R NRX+0xcd4 (0x6001ccd4)  pc=0x42012887
[periph] W NRX+0xcd4 (0x6001ccd4) = 0x0 pc=0x42012893
[periph] R FE+0x090 (0x60006090)  pc=0x4201289c
[periph] W FE+0x090 (0x60006090) = 0x0 pc=0x420128a8
[periph] R FE2+0x0f0 (0x600050f0)  pc=0x420128b1
[periph] W FE2+0x0f0 (0x600050f0) = 0x0 pc=0x420128bc
[periph] R APB_CTRL+0x0b0 (0x600260b0)  pc=0x420128c4
[periph] W APB_CTRL+0x0b0 (0x600260b0) = 0x0 pc=0x420128cf
```

BB, NRX, FE and FE2 are blocks of the radio. A temperature monitor that never starts
Wi-Fi is touching the radio, so ask `addr2line` who made one of these accesses:

```text
0x42012887: core::ptr::read_volatile::<u8> at mod.rs:2163
 (inlined by) <vcell::VolatileCell<u8>>::get at lib.rs:33
 (inlined by) <esp32s3::generic::Reg<esp32s3::nrx::nrxpd_ctrl::NRXPD_CTRL_SPEC>>::modify::<esp_hal::rtc_cntl::sleep::sleep_impl::rtc_sleep_pu::{closure#4}> at generic.rs:694
 (inlined by) esp_hal::rtc_cntl::sleep::sleep_impl::rtc_sleep_pu at esp32s3.rs:205
 (inlined by) <esp_hal::rtc_cntl::sleep::sleep_impl::RtcSleepConfig>::base_settings at esp32s3.rs:434
 (inlined by) esp_hal::rtc_cntl::sleep::init at mod.rs:178
 (inlined by) esp_hal::init at lib.rs:842
 (inlined by) ch07_bugs_fixed::__main::____embassy_main_task::____embassy_main_task_inner_function::{closure#0} at ch07_bugs_fixed.rs:161
 (inlined by) <embassy_executor::raw::TaskStorage<ch07_bugs_fixed::__main::____embassy_main_task::____embassy_main_task_inner_function::{closure#0}>>::poll at mod.rs:253
```

It is `esp_hal::init`. While it sets up sleep, `rtc_sleep_pu(false)` clears the bits
that force the radio's memories to stay powered (`esp-hal` 1.3.0,
`src/rtc_cntl/sleep/esp32s3.rs`, line 205), and its neighbors in `base_settings` do the
same for other blocks. esp32sim keeps the values and models nothing behind them. A
program that does not use the radio depends on none of them: the lead is harmless.

`--debug mmio` logs *every* peripheral access, modeled or not: about 51,000 lines for
this run, so search them:

```sh
tools/fw.py s3 run -p ch07-debugging --bin ch07_bugs_fixed -- \
    --exit-on "ch07: 12 samples, done" --max-seconds 3 --no-dump --debug mmio 2>&1 \
  | grep 6001ccd4
```

```text
[wr] SHA+0x09c (0x6003b09c) <- 0x6001ccd4 pc=0x40056f6d
[rd] NRX+0xcd4 (0x6001ccd4) -> 0x00000000 pc=0x42012887
[rd] NRX+0xcd4 (0x6001ccd4) -> 0x00000000 pc=0x42012893
[wr] NRX+0xcd4 (0x6001ccd4) <- 0x00000000 pc=0x42012893
```

The first line is a false match, the boot ROM hashing a value that equals the
address. `NRXPD_CTRL` is 8 bits wide, and esp-hal accesses it one byte at a time.
esp32sim's S3 bus turns a byte store to these radio registers into a 32-bit read and a
32-bit write, which is why the store at `pc=0x42012893` shows as both. A byte store to
any other peripheral register is refused with a fault, because the S3's registers are
modeled as whole words. Until October 2026 that included `NRXPD_CTRL`, and every
esp-hal program faulted inside `esp_hal::init` on the emulated S3: item 4 of the bug
report at the end of this chapter.

### On the S31

The S31's report ends with lines about its model. For `ch07_bugs_fixed`, the last of
them is the one Chapter 1 showed for `ch01_hello`:

```text
esp32s31: 4 peripheral registers whose model refused an access (dropped; last value written): 0x2010f024x1(last write 0x8) 0x20581048x4(last write 0x400000) 0x20581064x4(last write 0x0) 0x20587118x1(last write 0x62f)
```

Each entry is an address, the number of refused accesses, and the last value written.
`--log-periph` and `--debug mmio` print nothing for them on the S31, so identify them
by address, with the peripheral access crate (PAC) esp-hal uses, `esp32s31` 0.4.0 in
your cargo registry. Its `lib.rs` gives each block's base address, and the block's
module each register's offset:

| Address | Block (base) | Register (offset) | Last write |
| --- | --- | --- | --- |
| `0x2010_f024` | `MODEM_LPCON` (`0x2010_f000`) | `RST_CONF` (`0x24`) | `0x8`: bit 3, `RST_LP_TIMER` |
| `0x2058_1048` | `TIMG1` (`0x2058_1000`) | `WDTCONFIG0` (`0x48`) | `0x400000`: watchdog off, bit 22 to apply it |
| `0x2058_1064` | `TIMG1` | `WDTWPROTECT` (`0x64`) | `0x0`: write protection back on |
| `0x2058_7118` | `HP_SYS_CLKRST` (`0x2058_7000`) | `TIMERGRP0_TGRT_CTRL0` (`0x118`) | `0x62f` |

The first is in the modem's low-power control block. A search of esp-hal for
`rst_lp_timer` finds `configure_ble_lp_clk_impl` in `src/soc/esp32s31/clocks.rs`,
which resets the Bluetooth LE low-power timer after it sets that timer's clock, as
ESP-IDF's `modem_lpcon_ll_reset_ble_rtc_timer` does. esp-hal's default clock
configuration includes that clock, so `esp_hal::init` sets it up even though no radio
runs here. The next two are timer group 1's watchdog. `esp_hal::init` disables it
(`esp-hal` 1.3.0, `src/lib.rs`, line 854, `Wdt::<TIMG1>::new().disable()`): it writes
the unlock key to `WDTWPROTECT`, clears the enable bit in `WDTCONFIG0`, sets
`WDT_CONF_UPDATE_EN` (bit 22) so that the change takes effect, and locks it again with
0. The emulator has no model for that watchdog, so the program loses nothing. The last
decodes with the PAC's field layout: bit 0 is the clock enable (1), bits 1 to 4 the
source (7), and bits 5 to 20 the divider minus one (49). A search of esp-hal for the
register name finds `configure_timg_calibration_clock_impl` in the same `clocks.rs`,
which selects the source 7 with a divider of 50 for `RcFastDivClk`, and
`enable_timg_calibration_clock_impl` next to it, which sets the enable bit. That is the
clock that calibrates the slow RTC clock, which this program never uses.

All four leads are harmless, and now you can say why. (`--trace-fn` would not have
helped: `Wdt::disable` is inlined and has no symbol of its own.)

> [!NOTE]
> **S31:** esp32sim's S31 support is newer than the S3's, and its unknown accesses go
> to the end-of-run report, not to `--log-periph`. The same report has a second line,
> "30 unmodelled peripheral registers used as storage", for registers that esp32sim
> lets the program write and read back without modeling them. `--regstat`, which counts
> accesses per register, works only on the S3 in 0.5.0; the S31 refuses it.

## Emulated time and wall time

esp32sim keeps two clocks. *Emulated time* is the chip's own: it advances with the
instructions the core executes, one cycle per instruction by default, and jumps
forward when the core sleeps with nothing to do. *Wall time* is the time on your desk.
The two are unrelated. The fixed program reached its last line at 1.279 emulated
seconds on the S31 after 0.3 seconds of wall time, and at 1.282 seconds on the S3 in
less than 0.1 second. Between ticks both cores sleep, and esp32sim skips the time they
would spend waiting.

Because emulated time depends only on the program and its inputs, a run is
deterministic: the same lines with the same timestamps on every run, on any computer.
That makes Chapter 10's golden files possible, and it made this chapter's bugs easy to
chase. The heartbeat was late by exactly 25 ms every time, and `--trace-fn` found the
poll at the same instruction count. On a board, a timing bug may come and go with the
temperature.

`--max-seconds` stops at an emulated time, the same point on every run. `--timeout`
stops after a wall time, which protects a test suite from a run that hangs, at a
different point on every machine. Use `--max-seconds` for anything you compare.

Two flags tie emulated time to the wall clock. `--realtime` paces the run so that one
emulated second takes one wall second: the fixed program takes 1.3 seconds on the S3
instead of less than 0.1, and prints the same lines. `--web PORT` serves esp32sim's
browser page (the board, the console, buttons to press) and implies real time. The
page's files are in the `web` folder of your esp32sim clone, which a binary copied into
`.tools/bin` does not find on its own:

```sh
tools/fw.py s3 run -p ch07-debugging --bin ch07_bugs_fixed -- \
    --web 8099 --web-dir ../esp32sim/web
```

Then open <http://localhost:8099/>. Without `--web-dir`, every page answers 404.
Neither flag belongs in a test: they bring the wall clock back into the run.

## What the emulator does not show

An emulator that runs your firmware correctly has checked a great deal: the program's
structure, the drivers' register sequences, the logic, the protocols, the order of
events. Some things it has not checked, and a program that relies on them can pass
every emulated test and fail on a board.

- **Timing.** One instruction costs one cycle unless you ask for a timing model (the
  S3 has an `--approximate-timing` family of flags). Real cores stall on flash cache
  misses, on memory shared with DMA, on pipeline hazards. The S31's caches are modeled
  for what they do, not for how long they take. A busy-wait that takes 75 ms in the
  emulator takes 75 ms on silicon, because `Delay` watches the system timer, but a
  loop of work that takes 1 ms here may take longer there. Races that depend on
  timing play out the same way on every run.
- **Watchdogs.** The S3's timer-group watchdogs are stubs that never fire. Its RTC
  watchdog models the reset stages, but not the interrupt stage. The S31's timer-group
  watchdog has no model at all, as the previous section showed. A program that forgets
  to feed a watchdog it enabled runs forever in the emulator.
- **Analog.** An ADC reads whatever the host supplies: a constant, a waveform, or a raw
  count. Noise and drift come from you, not from physics.
- **Radio.** The S3's radio registers are faked, not modeled. Wi-Fi works through a
  virtual access point and network that esp32sim provides (Chapter 18), so range,
  interference, signal strength and power use do not exist.

### Signs that you have reached a limit

The emulator does not stop with a message saying "unmodeled". You notice it from
symptoms. These are the ones worth checking first:

- The end-of-run report, `--log-periph` or a refused access names a register that the
  code you are debugging uses. Then `docs/peripherals.md` in esp32sim's repository, and
  the chip's own page (`docs/esp32s31.md` for the S31), say what is modeled.
- The run differs with `--no-jit`.
- What the emulator does contradicts the Technical Reference Manual, or a register's
  documented reset value.
- Counts in the report that the program does not explain: exceptions on the S31, which
  has no register windows, or interrupts far beyond what your timers should need.

The last sign appeared in this chapter's runs while the book used esp32sim revision
`dbd421ae` and esp-hal 1.2.3. The fixed program's report ended with `394 interrupts` on
the S3 and `80 interrupts` on the S31. esp-rtos takes an interrupt from its timer,
TIMG0's timer 0, at each wake-up time it needs, so count the calls to its handler, with
the mangled name from `nm`:

```sh
ELF=code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch07_bugs_fixed
TICK=$(xtensa-esp32s3-elf-nm "$ELF" | grep -o '_RN[A-Za-z0-9_]*timer_tick_handler' | head -1)
tools/fw.py s3 run -p ch07-debugging --bin ch07_bugs_fixed -- \
    --exit-on "ch07: 12 samples, done" --max-seconds 3 --no-dump --trace-fn "$TICK" 2>&1 \
  | grep '^\[fn\]' | cut -d' ' -f3 | head -12
```

The S3 called the handler 340 times and the S31 26 times. The S31's first calls came at
0.1040, 0.1790 and 0.2040 s, the wake-up times of the tasks. The S3's first twelve:

```text
t=0.0563s
t=0.0813s
t=0.0938s
t=0.1000s
t=0.1031s
t=0.1047s
t=0.1055s
t=0.1059s
t=0.1061s
t=0.1062s
t=0.1062s
t=0.1062s
```

The sampler's first wake-up is due at 0.1063 s, set at 0.0063 s. The first interrupt
comes after 50 ms, half the time. esp-rtos checks the alarm against the SYSTIMER,
finds it early, and arms the timer for the remaining 50 ms, and the interrupt comes
after 25 ms, then after 12.5, halving the distance until the deadline is reached. A
pattern like that has one explanation: the timer counts twice as fast as the program
thinks. Chapter 5's Emulator note under "Which hardware keeps the time" has the
cause. esp-hal selects the 40 MHz crystal as the S3's timer-group clock, and
esp32sim's model at `dbd421ae` counted at the 80 MHz APB clock whatever the timer
selected. The S31's model counted from the selected clock, so the S31 was right.

The output was still correct, because esp-rtos copes with early alarms and the
timestamps come from the SYSTIMER, which counts at the right rate. That is how an
emulator limit usually hides: the program works, and only a count in the report is
odd. A driver that trusted a timer-group alarm on the S3 without checking the time
would have woken twice too early in the emulator.

The book reported this one upstream (Chapter 26 shows the report), and the fix,
esp32sim's pull request #480, came with release 0.5.0, the one this book uses. Run the
same command there and the S3 calls the handler 27 times, first at 0.1064, 0.1814 and
0.2064 s, the tasks' wake-up times as on the S31, and its report ends with `81
interrupts`.

When you reach a limit, do three things. Check whether it is known, in the docs and in
esp32sim's open issues. Keep a fallback for your program in the meantime: a host test,
a board, or a workaround that you can remove later. And report it, which is the last
section.

## Reporting an emulator bug

In October 2026 the author ran esp-hal 1.2.2 firmware with esp-rtos and Embassy on the
emulated S3 and C6, and it stopped, at boot or at its first timer wait: esp-hal took
paths that the ESP-IDF firmware esp32sim had been tested with never took. The report
became esp32sim issue
[#280](https://github.com/mikroverk/esp32sim/issues/280), with five numbered items:

1. SYSTIMER does not count from power-on. esp-hal relies on the counter's reset value,
   which the model did not have, so time stood still.
2. The timer groups' divider and one-shot alarms. The model's reset value, its divider
   of 1 and its handling of an alarm set behind the counter made esp-rtos stop for good.
3. An I²C status bit whose meaning, as esp-hal reads it, contradicts the register's
   documentation. Asked as a question, not fixed.
4. Byte access to the S3's radio analog registers, the `NRXPD_CTRL` store you met above.
5. The value of the S3's `CPENABLE` register when the application starts, with a
   reading from a real ESP32-S3.

Each item said what esp-hal does, with the file in its source; what the model does
instead; and what the chip does, with evidence: an ESP-IDF register header, the
Technical Reference Manual, a PAC's reset value, or a reading from a board. The report
started with the setup (esp32sim's revision, the host, the Rust and crate versions, how
the images were built and booted), had a section on what the same firmware did on an
ESP32-S3, and ended with two things noticed and left alone. One was that the C6's timer
groups counted at the APB rate while esp-hal assumed the crystal's, the discrepancy
the previous section found on the S3.

Three items were clear fixes and came as one pull request,
[#281](https://github.com/mikroverk/esp32sim/pull/281), one commit per item, with an
offer to split it. The I²C item stayed a question, because the fix contradicted the
documentation and had not been checked on silicon; another contributor settled it
that week with a reading from a board, in
[#282](https://github.com/mikroverk/esp32sim/pull/282). A maintainer reviewed #281
within a day, checked every register fact against ESP-IDF's headers, and both pull
requests were merged on 24 and 25 October, in time for release `v0.4.0`. Item 5 took
longer: the fix that landed, [#373](https://github.com/mikroverk/esp32sim/pull/373),
came from another user who had met the same fault, and release 0.5.0 contains it.

What made it work is easy to copy:

- **The setup first.** Revisions and versions, the host, the exact commands. A bug that
  a maintainer cannot reproduce waits.
- **One finding per item,** numbered, so that a reply can say "1 and 2 are fixed".
- **Evidence for each claim,** from the documentation, the vendor's headers or
  silicon, with file names and versions. "My firmware works on a board" is a start;
  "the register reads `0xff` at `main` on an ESP32-S3 rev v0.2" is evidence.
- **A fix only where the evidence is solid,** and a question where it is not.
- **The smallest program that shows it,** when you can make one. A `--trace-fn` line, a
  `--log-periph` line or a register dump says more than a description.
- **What you did not check,** stated plainly, so that nobody has to guess.

Before you write, search the open issues and try the latest revision. While you wait
for a fix, link the issue from your workaround, so that you remember to remove it.

## Putting it together: `ch07_bugs_fixed`

`ch07_bugs_fixed` is `ch07_find_the_bug` with the three fixes, each as small as the
bug. The moving average wraps its index at the end of the window, and marks itself
full when it wraps:

```rust
fn push(&mut self, sample: i32) {
    self.samples[self.next] = sample;
    self.next = (self.next + 1) % WINDOW;
    self.filled |= self.next == 0;
}
```

The conversion waits with a timer, so the executor can run the heartbeat meanwhile:

```rust
/// Starts a conversion on the probe, waits for it, and returns the reading
/// corrected by the calibration offset.
async fn convert(raw: i32) -> i32 {
    Timer::after_millis(u64::from(CONVERSION_MS)).await;
    raw + OFFSET.load(Ordering::Relaxed)
}
```

The calibration travels as a struct, so each value is named where it is set:

```rust
/// What a calibration against the reference thermometer found.
struct Calibration {
    /// Added to every raw reading, in millidegrees Celsius.
    offset: i32,
    /// Averages above this many millidegrees raise an alarm.
    alarm_limit: i32,
}

/// Stores what a calibration found.
fn apply_calibration(calibration: &Calibration) {
    OFFSET.store(calibration.offset, Ordering::Relaxed);
    ALARM_LIMIT.store(calibration.alarm_limit, Ordering::Relaxed);
}
```

```rust
let offset = REFERENCE - PROBE[0];
apply_calibration(&Calibration {
    offset,
    alarm_limit: ALARM_LIMIT_MC,
});
```

That last fix is the one worth generalizing. The bug was not in the arithmetic but in a
function signature that let two values of the same type swap places silently. A
parameter struct, or a newtype per unit, moves the check to the compiler. `diff` the
two files to see that, apart from comments and imports, nothing else changed:

```sh
diff code/firmware/ch07-debugging/src/bin/ch07_find_the_bug.rs \
     code/firmware/ch07-debugging/src/bin/ch07_bugs_fixed.rs
```

Run it:

```sh
tools/fw.py s3 run -p ch07-debugging --bin ch07_bugs_fixed -- \
    --exit-on "ch07: 12 samples, done" --max-seconds 3
```

```text
INFO (6) - ch07: monitoring a probe on the esp32s3
INFO (181) - sample 1: 21750 m°C, mean 21750 m°C
INFO (256) - heartbeat 1
INFO (281) - sample 2: 22000 m°C, mean 21875 m°C
INFO (381) - sample 3: 22250 m°C, mean 22000 m°C
INFO (481) - sample 4: 22650 m°C, mean 22162 m°C
INFO (506) - heartbeat 2
INFO (581) - sample 5: 22400 m°C, mean 22210 m°C
INFO (681) - sample 6: 22150 m°C, mean 22200 m°C
INFO (756) - heartbeat 3
INFO (781) - sample 7: 21750 m°C, mean 22135 m°C
INFO (881) - sample 8: 22000 m°C, mean 22118 m°C
INFO (981) - sample 9: 22250 m°C, mean 22181 m°C
INFO (1006) - heartbeat 4
INFO (1081) - sample 10: 22650 m°C, mean 22262 m°C
INFO (1181) - sample 11: 22400 m°C, mean 22281 m°C
INFO (1281) - sample 12: 22150 m°C, mean 22218 m°C
INFO (1281) - ch07: 12 samples, done
```

The readings are near 22,000 m°C with the offset applied, no alarm fires, the
heartbeat is on time at 256, 506, 756 and 1006 ms, and the twelfth sample ends the run.
The samples come 75 ms after each tick, because the conversion still takes that long,
but now the executor uses that time to run the other task. The S31 prints the same
lines, every timestamp 6 ms earlier.

## On a board

On a board, `espflash flash --monitor` is your console. It knows the ELF it flashed,
so it names the function and line next to each backtrace address (`espflash monitor
--elf FILE` does the same for a running board). It also decodes defmt: it reads the
log format that esp-println records in the ELF's `.espressif.metadata` section
(`defmt-espflash` or `serial`), and when that is not enough, `--log-format defmt`
sets it explicitly, as the note below found.

What changes on a board is everything in "What the emulator does not show". Watch for
three things:

- **Timing.** A loop that met its deadline in the emulator may miss it. Log timestamps
  around anything with a deadline, and compare them with the emulated run.
- **Watchdogs.** If you enable one (Chapter 23), it fires, which is the point. A
  program that stalls in the emulator only stalls; on a board it may reset.
- **Silent crashes.** A fault inside an interrupt handler, or a stack overflow that
  corrupts the panic handler's own state, can leave nothing on the console. In the
  emulator, the end-of-run report and the register dump still tell you where the core
  stopped. On a board, you need a debug probe, which this book does not cover.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), `ch07_log` and
> `ch07_bugs_fixed` printed the same lines as in esp32sim, about 125 ms later, the time
> the real boot takes. `ch07_find_the_bug` printed the same samples, the same alarms and
> a backtrace with the same addresses, but one more late heartbeat: 25, 75 and 25 ms
> late, where esp32sim's were 25 ms late, on time and 25 ms late. On the board, the
> sampler's ticks fell a millisecond ahead of the heartbeat's, so the second heartbeat
> came due just after a 75 ms conversion had begun, and waited for all of it. That is
> the timing bug this chapter hunts, showing a different face with a millisecond's
> shift. Given `--log-format defmt`, espflash's monitor decoded `ch07_defmt`'s frames
> with their file and line, as in
> `0.124 [INFO ] defmt on the esp32s3 (ch07_defmt src/bin/ch07_defmt.rs:46)`; without
> it, the frames arrived as raw bytes between the plain-text lines.

## Common pitfalls

- **An `async fn` that never awaits.** It compiles, it runs, and it blocks the
  executor for as long as it takes. Every wait inside a task should be an `.await`.
  `Delay` belongs in code outside the executor, or in waits of a few microseconds.
- **Symbolizing against the wrong ELF.** An address means something only for the build
  that printed it. Rebuild with one change and the same address may be another function.
  Keep the ELF of every image you hand out.
- **Forgetting that `ESP_LOG` and `DEFMT_LOG` are read at build time.** Setting one
  only for the decoder changes nothing. Without any `DEFMT_LOG`, defmt keeps only
  errors, and a program full of `info!` sends nothing.
- **Piping before the ELF exists.** defmt-print reads the ELF when it starts, so on a
  clean tree, build first.
- **Typing a Rust name into `--trace-fn`.** It matches the mangled names in the ELF,
  so a prefix like `ch07_find_the_bug::convert` matches nothing. Take the prefix from
  `nm`, and remember that an inlined function has no symbol to trace.
- **Watching the wrong thing.** `--watch` stops at the first change, which for a
  static in `.data` is the bootloader loading it, and for RAM in general may be the
  ROM or the bootloader using it before your program starts.
- **Taking a quiet run for a correct one.** A program can work in the emulator because
  the emulator is lenient: a watchdog that never fires, an alarm that the scheduler
  quietly corrects (as the S3's early timer-group alarms were before #480). Read the
  end-of-run report, not only the console.

## Summary

- esp-println is the back end for both `log` and `defmt`. `log` formats on the chip
  into text any tool can read; `defmt` formats on the host from the ELF. `ESP_LOG` and
  `DEFMT_LOG` filter at build time. The book uses `log`.
- In esp32sim, defmt works by piping the console, which esp32sim passes through
  unchanged, into `defmt-print -e ELF`.
- `addr2line -i` unfolds inlined functions. In an async program, a backtrace shows the
  executor and the task it was polling.
- A CPU exception arrives as a panic from esp-hal's exception handler: read the
  exception's name, the faulting address and the program counter.
- After a panic the chip spins with interrupts off, and with the watchdogs disabled by
  `esp_hal::init`, nothing resets it unless you arrange it.
- `--profile-blocks` finds where the instructions went, `--trace-fn` when a function
  runs (with the mangled prefix from `nm`), `--watch` who changed a variable, and
  `--break` the state at an address. `--no-jit` tells an emulator bug from yours.
- `--log-periph`, `--debug mmio` and the end-of-run report show what the program
  touched that esp32sim does not model. Follow each lead to the code and decide whether
  it matters.
- Emulated time makes runs deterministic; `--realtime` and `--web` tie a run to the
  wall clock.
- The emulator does not show timing, watchdog resets, analog behavior or radio
  physics. A count in the report that the program does not explain is often a limit.
  Report it with the setup, one item per finding, and evidence for each.

## Exercises

1. **Levels and targets.** Build and run `ch07_log` with `ESP_LOG=debug`, then with
   `ESP_LOG="info,ch07_log=warn"`. Which lines does each print, and why do the
   `println!` lines appear in both?
   *Hint:* put the variable in front of `tools/fw.py s31 run …`. The filter only
   applies to the `log` macros; `println!` writes to the console directly.

2. **defmt's debug lines.** Run `ch07_defmt` through `defmt-print` with
   `DEFMT_LOG=debug`. Then build it with and without the variable, and compare the
   application size that espflash prints (`App/part. size`) for the two builds. Where
   did the bytes go?
   *Hint:* `tools/fw.py s31 image` builds the image and prints the size line. A
   defmt line that `DEFMT_LOG` filters out is not in the image at all. For comparison,
   build `ch07_log` with `ESP_LOG=warn`: its filtered `info!` lines stay in the image,
   and the size barely moves.

3. **A fault, not a panic.** Add these two lines to `ch07_log`, before the last
   `println!`, and run it on both chips with `--max-seconds 1`:
   `let value = unsafe { core::ptr::without_provenance::<u32>(0x10).read_volatile() };`
   and `println!("read {value}");`. Find the exception's name, the faulting address
   and the faulting instruction's source line on each chip.
   *Hint:* on the S3, convert `PC` with `printf '%x\n'` and give it to `addr2line`; on
   the S31, `mepc` is already in hex. Remove the lines when you are done.

4. **Watch the other static.** Run `ch07_find_the_bug` with `--watch` on
   `ALARM_LIMIT`'s address, from `nm -C`. When does the run stop, which value is
   written, and who wrote it?
   *Hint:* look at the emulated time and at the program counter in the dump, and
   compare it with the address of the bootloader's loader in Chapter 2's trace. Before
   your program runs, the ROM and the bootloader use the same RAM, and the bootloader
   copies `.data` into place.

5. **Count the ticks.** Trace esp-rtos's `timer_tick_handler` on both chips with the
   commands from "Signs that you have reached a limit", and count the lines with
   `grep -c` instead of `head`. Do the two chips agree in esp32sim 0.5.0? Then take the
   S3's twelve times printed in that section, from `dbd421ae`, and work out from the
   first five how far from the deadline each alarm fired, and how far the one before it
   had been.
   *Hint:* on the S31, take the ELF from
   `code/firmware/target/stable/riscv32imafc-unknown-none-elf/release/`, and the S31's
   `nm` output works with the Xtensa `nm`. Subtract each time from the deadline,
   0.1063 s.
