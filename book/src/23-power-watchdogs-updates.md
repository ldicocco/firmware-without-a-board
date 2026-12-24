# Power, Watchdogs and Updates

A device on a wall has no one watching it. If its firmware hangs at three in the
morning, nobody presses reset. If a new version has a bug, nobody plugs in a cable to
flash the old one. If it runs from a battery, nobody notices the charge draining until
the screen goes dark. This chapter gives the Lab Monitor the habits of a device that
looks after itself: a watchdog resets it when it stops making progress, it remembers
why it reset, it starts in a reduced safe mode when it keeps crashing, and it takes a
new firmware over the network and goes back to the old one if the new one fails. Then it
looks at sleep, for the battery-powered sensors the Lab Monitor might one day talk to.

These are the features that are hardest to test on a desk. A watchdog that never fires
in testing tells you nothing, and a rollback you have never seen happen is a rollback
you do not have. The emulator helps here, because it lets you cause the failure on
purpose, at an exact moment, as often as you like: hang a task, crash a new firmware
on its first boot, cut the power in the middle of a download, and watch the boot that
follows. In this chapter the update server is the test itself, and the bootloader that
picks the firmware is the real one, ESP-IDF's, running in the emulator.

The emulator also has limits that matter more here than anywhere else in the book. It
does not model current, so it cannot tell you how much power you saved. Its S3 wakes
from deep sleep on its timer but never from light sleep, its S31's watchdogs do not
run, and its S3's RTC watchdog fires early. Trial T8 measured these limits before this
chapter was written, when the S3 did not wake from deep sleep either, and the chapter
is precise about which results come from where.

**In this chapter you will learn:**

- how the RTC watchdog and the timer-group watchdogs work, and how to feed one from a
  supervisor that proves every task makes progress
- how to read the reset reason, and keep a crash record in memory that a reset leaves
  alone
- how esp-backtrace's hooks write the record and restart the chip after a panic
- when to start in a safe mode, and how a boot counter decides it
- how over-the-air updates work with two app slots and the OTA data, and how to roll
  back without help from the bootloader
- how to check an image while it downloads, and what its checksum and SHA-256 prove
- what light and deep sleep do, and how to estimate a battery's life from a duty cycle

## What runs where

Every run in this chapter is emulated, in esp32sim 0.5.0, on the bare module
(`--board none`), unless it says otherwise.

| Program | ESP32-S3 | ESP32-S31 | What it shows |
| --- | --- | --- | --- |
| `ch23_watchdog_recovery` | yes | builds only | a supervisor, three planted faults, a crash record, safe mode |
| `ch23_ota`, `_v2`, `_broken` | yes | yes | an update downloaded, checked, confirmed, or rolled back |
| `ch23_deep_sleep` | yes | no | a sensor node's cycle in deep sleep |

The updates run the same on both chips. The watchdog program needs two things the
emulated S31 does not have yet: an RTC watchdog that counts, and RTC memory that keeps
its contents through a reset. esp-hal has a sleep driver for the S31 too, which the
book has not tried in esp32sim yet, so the sleep program stays on the S3. On the S3,
esp32sim wakes the chip from deep sleep on its timer, and from light sleep not at all.
Trial T8 found each of these limits; the sections below say what it measured, and what
changed since.

Two crates hold the code:

- `ch23-robust-logic` has no chip in it: the supervisor that decides when the watchdog
  may be fed, the crash record with its checksum, the boot history and safe mode, an
  image checker, the update policy, the OTA slot decisions, and a power budget. Its
  tests run on your computer with `cargo +stable test -p ch23-robust-logic`.
- `ch23-robust` is the firmware: the memory a reset keeps, the panic hooks, the
  supervisor's task, and the updater, which runs in three builds.

Two crates are new: a SHA-256 in software for the image check, and atomics that may
live in the memory a reset keeps:

```toml
{{#include ../../code/firmware/Cargo.toml:updates}}
```

The tests that drive the programs in the emulator are in
`code/host/firmware-tests/tests/ch23_robust.rs`. They serve updates, crash them and cut
the power, and they are where most of this chapter's outputs come from.

## Watchdogs

A watchdog is a counter that resets the chip when it reaches its limit. The firmware
restarts the count, *feeds* the watchdog, as long as it is healthy. If the firmware
hangs, the feeding stops and the reset follows, and a device that would have sat
frozen until someone noticed restarts within seconds.

### Three watchdogs

Both chips have the same three kinds:

- The **RTC watchdog** (`Rwdt`) lives in the RTC domain, the part of the chip that
  keeps running in sleep. It has four stages, each with a timeout and an action, and its
  resets can reach the whole chip, the RTC domain's registers included (the RTC
  memories keep their contents through any reset).
- Two **timer-group watchdogs** (the `wdt` of `TIMG0` and `TIMG1`, Chapter 4's timer
  groups) work in the digital domain, with stages too. Their resets do not reach the RTC
  domain.
- A **super watchdog**, an analog circuit in the RTC domain, is the last line of
  defense. It feeds itself unless firmware takes it over, and the book leaves it alone.

During the boot the RTC watchdog runs, so that a boot that stalls ends in a reset:
ESP-IDF's bootloader leaves it armed for the application to take over. `esp_hal::init`
disables the watchdogs: your program starts with none running, and turns on the one it
wants.

The book uses the RTC watchdog. Its stages run in order: when stage 0's timeout ends
without a feed, its action happens and stage 1 starts counting, and so on. Each action
is one of `RwdtStageAction`'s:

| Action | What happens | Reset reason on the S3 |
| --- | --- | --- |
| `Off` | nothing; the next stage starts | |
| `Interrupt` | an interrupt, so firmware can log before the reset | |
| `ResetCpu` | the CPU restarts; peripherals keep their state | `CpuRtcWdt` |
| `ResetCore` | the digital domain restarts | `CoreRtcWdt` |
| `ResetSystem` | the whole chip restarts, the RTC domain too | `SysRtcWdt` |

The reasons in the last column are what Trial T8 read back on the emulated S3 after
each kind of reset. `Rwdt::enable` sets stage 0 to `ResetSystem` and the others to
`Off`, the strongest reset at the first timeout. For a device on its own that is the
right default: a reset that leaves a peripheral in a strange state can leave the device
just as stuck as before.

Here is the whole configuration, from the supervisor's task further down:

```rust,ignore
let mut rwdt = Rtc::new(peripherals.RTC_TIMER).rwdt;
rwdt.set_timeout(RwdtStage::Stage0, Duration::from_millis(2000));
rwdt.enable();
// ... and while all is well:
rwdt.feed();
```

`Rtc::new` takes the `RTC_TIMER` peripheral and owns the RTC's timer and its
watchdog. Its `rwdt` field is public, and the watchdog can move into the task that
feeds it on its own. `set_timeout` takes an `esp_hal::time::Duration`, not Embassy's.

> [!NOTE]
> **Emulator:** on the S3, esp32sim models the RTC watchdog's stages, its feeding and
> its write protection, and each reset action gives the reason in the table. Two things
> differ from silicon. The stages fire after half their time: a 500 ms stage reset the
> chip 256 ms after the last feed in Trial T8, a 2 s one about a second after. And the
> interrupt action sets only the raw interrupt bit: `Rwdt::is_interrupt_set`, which
> reads the status register, never becomes true, and no interrupt reaches the CPU. The
> timer-group watchdogs are stubs that never fire. On the S31 the RTC watchdog's and
> the timer groups' registers are there, but nothing counts: no stage ever fires (T8).
> Appendix E lists what each chip keeps and does across a reset.

> [!NOTE]
> **On a board:** esp-hal 1.3.0's `Rwdt::set_timeout` divides the ticks it writes by
> two (more on chips whose eFuse selects a longer delay), because the hardware stretches
> stage 0 by the same factor. ESP-IDF applies that correction to stage 0 only, and
> esp-hal applies it to every stage, so a stage 1 to 3 timeout probably lasts half as
> long as you asked on silicon. The book uses stage 0 alone. If you use later stages,
> measure them on your board.

### Who may feed it

The timer is the easy part. The hard part is deciding who may feed it, because the
watchdog proves only that the code that feeds it still runs.

Feed it from a task of its own that does nothing else, and it proves that the executor
runs. That catches a task that spins forever without an `.await`, because then nothing
else runs either, but not a task that waits forever: an I²C read from a sensor that
stopped answering, a channel that nobody sends to any more. The executor stays healthy,
the feeding task runs on time, and the device shows the same temperature for a week.

Feed it from the sensors task after each good reading, and it proves that the sensors
work, but the display task can hang unnoticed. What the Lab Monitor needs is proof that
*every* important task makes progress. So each task reports a heartbeat after each piece
of useful work, and one supervisor feeds the watchdog only while every task has
reported recently enough. The decision is plain logic, in `ch23-robust-logic`:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/supervisor.rs:task}}
```

Each task has its own limit, a few of its own periods, so that one slow round is not a
stall: the display draws every 125 ms and may go 500 ms without a heartbeat, the
network sends every 750 ms and gets 3 s. The supervisor keeps the time of each watched
task's last heartbeat:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/supervisor.rs:supervisor}}
```

`watching` counts the start as everyone's first heartbeat, so a task has its full limit
to report the first time. A task that is not watched has no entry and is never late;
safe mode uses that to switch the sensors off without the supervisor minding. `check`
returns the first silent task, which the firmware will write down. The host tests walk
through the cases: tasks that report in time, a task that falls silent and is named one
millisecond after its limit, a heartbeat that arrives out of order.

In the firmware, heartbeats are atomics, one per task, which any task can store into
without a lock:

```rust
{{#include ../../code/firmware/ch23-robust/src/watchdog.rs:beat}}
```

`step` is the breadcrumb that the section on reset reasons needs; ignore it for now.
The supervisor is a task that wakes four times a second, copies the heartbeats into its
`Supervisor` and feeds the watchdog if the check passes:

```rust
{{#include ../../code/firmware/ch23-robust/src/watchdog.rs:settings}}
```

```rust
{{#include ../../code/firmware/ch23-robust/src/watchdog.rs:supervise}}
```

When a task is silent, the supervisor writes the stall down (in memory that survives
the reset, as the next section shows), prints it, and waits forever. It does not reset
the chip itself. The watchdog does, one timeout after the last feed, and that is on
purpose: the same hardware path then handles a stall the supervisor found and a stall
it could not see because it never ran again.

### Three ways to stop

`ch23_watchdog_recovery` runs three tasks under the supervisor and plants a fault in each
of its first three boots, 1.5 s in:

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_watchdog_recovery.rs:faults}}
```

The three faults end differently, and the difference is the point of this chapter's
first half:

- **A hang** (`Fault::Hang`): the sensors task awaits a future that never completes.
  The executor runs on, the other tasks report, and only the supervisor can tell that
  something is wrong. It names the task, writes the record, and stops feeding.
- **A spin** (`Fault::Spin`): the display task polls a flag without yielding. Nothing
  else runs on that executor, the supervisor included. It cannot write a record, and the
  watchdog resets the chip regardless.
- **A panic** (`Fault::Panic`): the network task unwraps a `None`. esp-backtrace's panic
  handler runs, and the chapter's hooks write a record and restart the chip.

Each task is a loop with a heartbeat at the end of each step:

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_watchdog_recovery.rs:worker}}
```

The program prints what each boot found, which needs the next two sections. Here is the
console of one run on the S3, with the panic's backtrace left out:

```text
recovery: boot 1 after a PowerOn reset: the power came on
recovery: the sensors task goes wrong: Hang
supervisor: the sensors task has been silent for 1250 ms (its limit is 1000 ms); the watchdog is no longer fed
recovery: boot 2 after a Watchdog reset: the sensors task stopped reporting 2506 ms into boot 1
recovery: the display task goes wrong: Spin
recovery: boot 3 after a Watchdog reset: the watchdog reset the chip; the display task was the last to start a step
recovery: the network task goes wrong: Panic
panicked at ch23-robust/src/bin/ch23_watchdog_recovery.rs:63:29:
the network task found no reading to send
panic: written down; restarting
recovery: boot 4 after a Software reset: the network task panicked 1506 ms into boot 3
recovery: 3 crashes in a row: safe mode, sensors off, waiting for an update
recovery: 3 s in safe mode, every watched task on time
recovery: done
```

The sensors last reported at 1,250 ms, before their step at 1,500 ms hung, and the
supervisor saw it at its check at 2,500 ms, the first one past the 1,000 ms limit. The
spin left no record, yet boot 3 still names the display task. The panic was recorded
with its task and its time. And after three crashes in a row the fourth boot started
without the sensors, the part that kept failing.

## What survives a reset

A reset that leaves no trace is half a fix. The device works again, but nobody learns
that it crashed, let alone why, and a bug that resets the chip once a night can live
for months. The Lab Monitor writes down what happened before the reset, wherever it
can, and reads it back at the next boot.

### Reset reasons

The chip itself records why it last started. `esp_hal::system::reset_reason()` returns
an `Option<SocResetReason>`, whose variants are named as each chip's reference manual
names them. These are the ones Trial T8 and this chapter's programs saw:

| Event | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Power on | `ChipPowerOn` | `ChipPowerOn` |
| `software_reset()`, and so a panic through the hooks below | `CoreSw` | `CpuSw` |
| RTC watchdog, `ResetSystem` | `SysRtcWdt` | (never fires, T8) |
| RTC watchdog, `ResetCpu` / `ResetCore` | `CpuRtcWdt` / `CoreRtcWdt` | (never fires) |
| Wake from deep sleep | `CoreDeepSleep` | (not tried) |

Chapter 21's `reset::last` maps them to the five kinds the Lab Monitor cares about:
`PowerOn`, `Software`, `Watchdog`, `BrownOut` and `Other`. This chapter uses it as it
is. A brown-out is a dip in the supply that the chip detects before it misbehaves. It is
a power problem, not a firmware one, and the boot logic below keeps it apart from
crashes. `esp_hal::system::wakeup_cause()` adds, after a sleep, which source ended it.

The reason says *how* the chip was reset, never *why* the firmware let it happen. For
that you need memory that the reset does not clear.

### Memory a reset keeps

On a power-on, RAM holds whatever the cells settled to. On a reset, the RAM's contents
are still there, but the start-up code clears `.bss` and copies `.data` over them, as
it must for Rust's statics to start with their initial values. The way around it is a
section that the start-up code leaves alone.

esp-hal offers one in RTC fast memory, 8 KiB in the RTC domain on the S3 (the S31's
equivalent is called LP memory):

```rust
{{#include ../../code/firmware/ch23-robust/src/kept.rs:statics}}
```

`#[esp_hal::ram(unstable(rtc_fast, persistent))]` places the static in RTC fast memory
and in a section that the start-up code zeroes after a power-on only. After any other
reset the value is what the last run left. Trial T8 put a counter there, at
`0x600fe000` on the S3, and saw it survive software resets, every kind of RTC watchdog
reset, and a panic.

Only types that implement `esp_hal::Persistable` may live there: integers, arrays of
them, `portable-atomic`'s atomics, and structs of those that promise to be valid for
any bit pattern. That is the rule that keeps you honest. A persistent static holds
whatever the memory held, so its type must be valid for every bit pattern, and
everything in it must be checked before use. The Lab Monitor uses
`portable_atomic::AtomicU32` because the panic hook writes the block, possibly while
other code is in the middle of reading it, and an atomic is the simplest thing that is
both `Persistable` and safe to share.

> [!NOTE]
> **Emulator:** esp32sim's S3 keeps SRAM and the RTC memories through every reset, as
> silicon does. Its S31 builds a fresh chip at each reset: SRAM and LP memory come back
> zeroed and the LP timer starts again from zero (Trial T8). That is why
> `ch23_watchdog_recovery` runs on the S3 only. On the S31 every boot would read a
> blank block and report a power-on.

### A record that can be checked

What goes in the block is the boot history and the record of the last crash:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/memory.rs:record}}
```

The block may hold anything after a power-on, or half a record if a reset came in the
middle of a write. So the record goes into words with a magic number first and a
checksum last, and reading checks both:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/memory.rs:words}}
```

The magic number tells "nothing was ever written here" apart from "something was
written, and it is damaged", two cases the boot logic treats differently. It also
carries the layout's version: a firmware that changes the layout changes the magic
number, and an old block then reads as blank instead of as nonsense. Values that mean
nothing, such as task number 7, make the block damaged too.

The checksum is CRC-32, the polynomial of Ethernet and zip files, computed a bit at a
time because 24 bytes do not need a lookup table:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/memory.rs:crc}}
```

The host tests pin it to the values zlib computes for the same bytes, then use proptest
to flip single bits, at random, in every word after the magic number, and check that
each flip is caught. A CRC-32 catches every single-bit error and every burst of up to
32 bits, which covers a word written halfway.

On the chip, reading and writing the block is a loop over the atomics:

```rust
{{#include ../../code/firmware/ch23-robust/src/kept.rs:access}}
```

### A breadcrumb

A stall has a record because the supervisor writes one. A spin has none: nothing runs
to write it. For that case the firmware keeps a breadcrumb, the number of the last task
that started a step, which costs one store per step.

Where to put the store matters. `ch23_watchdog_recovery`'s tasks call `watchdog::step`
right after their `.await`, not before it. On a cooperative executor, the code between
two `.await`s runs without another task in between, so a breadcrumb stored there names
the task that holds the CPU until it yields again. A task that spins after that store
is the task the breadcrumb names. The first version of the program stored it before the
`Timer` await, and boot 4 blamed the display task for the network task's panic: the
display task had stored its breadcrumb and gone to sleep after the network task woke up.

### The panic path

Chapter 7 showed esp-backtrace's panic handler: it prints the message and a backtrace,
then halts. A device on its own should not halt. esp-backtrace 0.21 has two features for
that, which call functions you provide:

```toml
{{#include ../../code/firmware/ch23-robust/Cargo.toml:hooks}}
```

```rust
{{#include ../../code/firmware/ch23-robust/src/kept.rs:hooks}}
```

`custom_pre_backtrace` runs first, before anything is printed. It receives nothing, not
even the `PanicInfo`, which is why the record holds the breadcrumb rather than the
message; the message is on the console for anyone who is watching. It writes the record
before printing, because printing can fail too: a panic inside the UART driver would
panic again. `custom_halt` replaces the loop at the end and restarts the chip.

esp-backtrace finds the two functions by name, at link time, which has a consequence
you meet as a linker error. The hooks live in `ch23-robust`'s library, and a program
that uses nothing else from it never links it in. `ch23_deep_sleep` is such a program,
and its first build failed with `undefined reference to 'custom_pre_backtrace'`. The
cure is one line:

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_deep_sleep.rs:link_hooks}}
```

Both features apply to every crate built in the same `cargo` invocation, so they belong
in the crate that defines the hooks. `tools/fw.py` builds one package at a time, and the
other chapters' programs keep the default halt.

## Safe mode

A crash and a reset fix a fault that came from a bad moment: a glitch on a bus, a
reading that was out of range once. They do not fix a fault that comes back every time,
such as a sensor that is broken, a setting that crashes the parser, or a bug in a new
firmware. Then the device crashes, restarts, crashes again, and spends its life
starting. Worse, it never stays up long enough to receive the update that would fix it.

So the boot counts. The logic takes the reset reason, the kept block and the
breadcrumb, and decides what ended the last run, how many crashes have happened in a row
and how this boot starts:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/boot.rs:last_end}}
```

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/boot.rs:begin}}
```

The rules, each with a test:

- After a power-on, the block is ignored whatever it holds, and the history starts at
  boot 1. The power going off is not the firmware's fault.
- A crash record, or a watchdog reset without one, is a crash, and adds one to the count.
- A deliberate restart and a brown-out are not crashes. They leave the count as it was.
- Three crashes in a row start safe mode.
- A boot that runs for a minute is stable, and the count starts again from zero.

What safe mode turns off depends on the device. The Lab Monitor's safe mode keeps the
display, the network and the updater, so that a fix can still arrive, and turns off the
sensors, which are the part most likely to have a fault the firmware cannot handle. A
safe mode should also start from safe outputs, applied first in `main`, before anything
that can fail: the alarm buzzer and the haptic motor off, the status ring in a fault
color, nothing driven that the next boot has not checked. The capstone in Chapter 25
does that; this chapter's program only leaves the sensors task out.

## Putting it together: `ch23_watchdog_recovery`

`main` reads the history, writes it back for the next reset, and starts the tasks that
the mode allows:

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_watchdog_recovery.rs:main}}
```

`kept::write` goes right after `Boot::begin`, before anything that could crash: the next
boot must find this boot counted, or a crash loop would never reach the count that
starts safe mode. The record is cleared in the same write, so a crash in this boot that
leaves no record cannot be blamed on the last one. Then the program waits:

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_watchdog_recovery.rs:stable}}
```

The run you saw above takes 10.3 s of emulated time, through three resets: two by the
watchdog (`RTCWDT_RTC_RESET`, cause `0x10` in esp32sim's log) and one by the panic hook
(`RTC_SW_SYS_RESET`, `0x3`). Its emulated test checks the same story in order, and that
the chip restarted exactly three times:

```rust
{{#include ../../code/host/firmware-tests/tests/ch23_robust.rs:recovery}}
```

> [!NOTE]
> **S31:** `ch23_watchdog_recovery` builds for the S31, and the code is the same. In
> esp32sim 0.5.0, the S31's RTC watchdog never fires, so the hang and the spin would
> last forever, and its RTC memory is cleared by every reset, so each boot would look
> like a power-on. Until the model changes, the S31 runs the updater below, which needs
> neither.

## Updates over the air

An update has to replace the program that is running, without a cable, in a way that
cannot leave the device with no working program. The answer used by ESP-IDF, and by
esp-hal through the same bootloader, is two slots: the device runs from one, writes the
new image into the other, and tells the bootloader to start the other one next time.
The old image stays where it is until the next update overwrites it, so there is always
a way back.

### Two slots and the OTA data

The partition table has two application partitions of the type `app`, subtypes `ota_0`
and `ota_1`, and a small `otadata` partition that says which one to start:

```text
{{#include ../../code/firmware/ch23-robust/partitions.csv}}
```

Each slot gets 1.875 MiB, about three times the size of this chapter's updater. With no
`factory` slot, espflash writes the application into `ota_0`.

`otadata` is two sectors, each holding one 32-byte entry: a sequence number, a label,
a state and a CRC. The bootloader reads both, takes the valid entry with the highest
sequence number, and starts slot `(sequence − 1) mod 2`. Selecting the other slot means
writing an entry with the next sequence number into the sector that holds the older
one, so a power cut in the middle of that write leaves the other sector, and the old
choice, intact. On the first boot of a fresh flash, `otadata` is empty, and the
bootloader says so on the console (`No factory image, trying OTA 0`), starts `ota_0`,
and writes sequence 1 for it. Trial T8 read that entry back on both chips.

esp-bootloader-esp-idf 0.7 reads and writes `otadata` through `OtaUpdater`. The
methods the chapter uses:

- `selected_partition()`, the slot that the highest sequence number selects, and
  `current_ota_state()` / `set_current_ota_state(state)`, that slot's state;
- `next_partition()`, the slot to write the update into, as an `AutoFlashRegion`, plain
  or encrypted as the partition is;
- `activate_next_partition()`, which writes the entry that selects it.

The state is one of `OtaImageState`'s: `New`, `PendingVerify`, `Valid`, `Invalid`,
`Aborted` or `Undefined`. The enum is `#[non_exhaustive]`, so a `match` on it ends with
a `_` arm, which the chapter's code reads as `Undefined`. The partition table's own
`booted_partition()` says which slot is running, from the cache's memory map. That is
not always the selected one, as you will see.

### A bootloader that does not roll back

ESP-IDF's bootloader can roll back an update that does not work. Built with
`CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE`, it moves a `New` image to `PendingVerify` when
it starts it, and at the next boot it treats an image still in `PendingVerify` as one
that crashed: it marks it `Aborted` and starts the other slot. The application's only
job is to mark itself `Valid` once it is sure it works.

The bootloader that espflash 4.7.0 bundles is ESP-IDF v6.1's with default settings, and
rollback is not one of the defaults. Trial T8 confirmed it on both chips: an image
activated as `New` booted twice and stayed `New`, and only an image marked `Invalid` was
skipped. The bootloader does skip invalid slots, so the application can do the rest of
the bootloader's part itself, with the same states:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/slots.rs:at_boot}}
```

The rules in one sentence: a new image claims itself (`PendingVerify`) as soon as it
starts, and confirms itself (`Valid`) once it has proven it works; a boot that finds
its own image still claimed knows that the last boot crashed before it confirmed, marks
the image `Invalid` and restarts, and the bootloader then starts the old one. That old
image finds that the selected slot is not the one running, which is how it knows that a
rollback happened.

The application-level version has a gap at the start: a new image that crashes before
it claims itself, in `esp_hal::init` say, finds itself `New` at every boot and crashes
in a loop.
The claim is the first thing the updater does after `init`, which makes the window
small, but only a bootloader with rollback closes it. espflash can flash a bootloader
you build yourself with ESP-IDF; the "On a board" section comes back to it.

> [!NOTE]
> **Emulator:** the bootloader in these runs is the real one, ESP-IDF's, as espflash
> wrote it into the image. esp32sim runs it after every reset exactly as a chip would,
> so a test sees the same slot choices as a board. Only the time is shorter, because the
> emulated flash erases a sector in microseconds.

### Checking an image as it arrives

Before a device lets the bootloader start a new image, it must know three things: the
bytes arrived whole, the image is meant for this device, and it is newer. The first is
the image's own business. espflash and ESP-IDF write images in one format:

```text
header (24 bytes)  magic 0xE9, segment count, flash settings, entry point,
                   chip ID, chip revisions, "SHA-256 appended" flag
segments           each an 8-byte header (load address, length) and its data;
                   the first segment begins with the app descriptor
padding, checksum  zeros up to the last byte of a 16-byte block, which is
                   0xEF XOR every byte of the segments' data
SHA-256 (32 bytes) of everything before it
```

The bootloader checks the checksum, the SHA-256 and the chip ID before it starts an
image, so a damaged image would not run: the bootloader would refuse it and fall back
to another slot. But the device would have spent a restart, and lost its trace of the
update, to learn what it could have checked itself, and an image that is whole but is
someone else's firmware would pass. Checking first is better, and checking while the
image downloads means the device needs no buffer for it:
the check keeps a running checksum and a running SHA-256, and copies only the 256 bytes
of the app descriptor.

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/image.rs:info}}
```

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/image.rs:check}}
```

`feed` takes pieces of any size, as the network delivers them, and walks a small state
machine: the header, each segment's header and data, the padding and checksum, the
digest. Within the first kilobyte it has the descriptor, and `info` can tell the
updater what it is downloading before it writes anything. The errors name what went
wrong:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/image.rs:error}}
```

The host tests build an image as espflash would and feed it in pieces of 1, 7, 24, 100
and 4,096 bytes, and a proptest flips one bit anywhere in it and checks that every flip
is refused. The same checker runs in the emulated tests on the host, where it finds the
application inside a merged flash image.

A SHA-256 in the image says that the bytes arrived as they were sent. It does not say
who sent them: anyone who can build an image can append a matching digest. To accept
only your own images you need a signature, checked with a public key in the firmware,
or the chip's secure boot, which checks one in the bootloader. Chapter 26 points to
both. The chapter's updater uses plain HTTP inside the lab's network; over the internet,
use HTTPS from Chapter 19 too.

### Which image to take

The descriptor is a 256-byte structure at the start of the image's first segment. ESP-IDF
defines it, and esp-bootloader-esp-idf's `esp_app_desc!` macro fills it in. Its default
form takes the version and name from Cargo. The updater's three builds give their own
versions with the macro's long form:

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_ota.rs:descriptor}}
```

The policy compares what is offered with what runs:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/policy.rs:policy}}
```

Another project's image is refused, so is one built for the other chip (the header's
chip ID is 9 for the S3 and 32 for the S31), and so is one that is not newer. `Version`
compares numbers, not text, so 1.10.0 is newer than 1.9.3. The last rule is the one
that rollback makes necessary: a version that was installed here and failed its trial
is not taken again, or the device would download it, crash, roll back, and download it
again, forever. The running firmware learns which version failed by reading the
descriptor in the slot it was rolled back from:

```rust
{{#include ../../code/firmware/ch23-robust/src/ota.rs:slots}}
```

`app_info` reads the first 512 bytes of a slot and feeds them to the same `ImageCheck`.
The running image's own descriptor gives the project, version and chip to compare with,
from flash rather than from a constant, so the comparison cannot drift from what the
bootloader started.

### Downloading into the other slot

The download streams the image from HTTP into the other slot a sector at a time:

```rust
{{#include ../../code/firmware/ch23-robust/src/ota.rs:download}}
```

A few details carry the design:

- **The judgment comes before the first write.** The first sector contains the
  descriptor, so `judge` runs before `slot.erase` touches the flash. An unwanted image
  costs one 4 KiB read and nothing else.
- **A sector at a time.** A slot's region programs what it is given and erases
  nothing, and programming only clears bits, so each sector is erased before it is
  written: one erase and one program per sector. The last piece of the image is padded
  with erased bytes to 16, the block of an encrypted write (a plain one needs 4).
- **The slot is not selected until the end.** If anything fails on the way, the
  function returns an error and `otadata` still selects the running slot. Half an image
  in the other slot is harmless: nothing will start it.
- **What arrived is not what was written.** After the last byte, `read_back` checks the
  slot itself:

```rust
{{#include ../../code/firmware/ch23-robust/src/ota.rs:read_back}}
```

Only after both checks does `activate_next_partition` write the `otadata` entry, and
`set_current_ota_state(New)` marks the image as untested. A reset then lets the
bootloader start it.

Those are two writes, not one. `activate_next_partition` writes the new sequence number
into the older of the two entries and keeps the state that entry had, `Undefined` on a
first update, `Valid` or `Invalid` later; `set_current_ota_state` then writes `New`. A
power cut between the two leaves the new image selected with a state that does not
send it on trial, so it would start and never be tested. ESP-IDF's own
`esp_ota_set_boot_partition` writes the sequence number and the state in one entry
write. The window here is one sector write long, a few milliseconds on a board.
Exercise 4 finds it, and Chapter 25's Lab Monitor closes it with a marker of its own.

### The updater

The updater is one program in three builds, which differ only in their version and
their self-test. `ch23_ota` is 1.0.0 with nothing to test. `ch23_ota_v2` is 2.0.0, with a
calibration table that its self-test checks. `ch23_ota_broken` is 2.0.1, whose
calibration table lost an entry:

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_ota_broken.rs:bug}}
```

All three call the same `run`. It settles the slots first, before the network or
anything else that could fail:

```rust
{{#include ../../code/firmware/ch23-robust/src/updater.rs:run}}
```

`mark` sets the state of the selected slot, which is the running one whenever there is
a trial:

```rust
{{#include ../../code/firmware/ch23-robust/src/ota.rs:mark}}
```

A self-test that fails cleanly rolls back at once. One that panics, like 2.0.1's,
restarts through the hooks, and the next boot finds the image still on trial. Then the
network comes up, as in Chapter 18:

```rust
{{#include ../../code/firmware/ch23-robust/src/updater.rs:network}}
```

A new image is confirmed only once it is online. That is the most important part of
its self-test: a firmware that cannot reach the network can never be updated again, so
an image that breaks Wi-Fi must not be confirmed. If the link does not come up in 20 s,
the image rolls itself back:

```rust
{{#include ../../code/firmware/ch23-robust/src/updater.rs:confirm}}
```

Last, the update itself:

```rust
{{#include ../../code/firmware/ch23-robust/src/updater.rs:update}}
```

On the command line there is no update server, so `ch23_ota` joins the emulated
network, finds nothing listening and keeps 1.0.0. Its golden file on the S3:

```text
{{#include ../../code/firmware/ch23-robust/golden/ch23_ota-s3.txt}}
```

The S31 prints the same, except that it comes online after 969 ms.

## Testing updates in the emulator

An update is a conversation between the device, a server and the bootloader, across
several resets. The emulated tests play the server, and pick what it serves.

The update image is the application part of another build's flash image. `fw.py image`
writes a merged image of 4 MiB with the bootloader, the partition table and the
application in `ota_0`. The test cuts the application out with the chapter's own
checker, which knows where the image ends:

```rust
{{#include ../../code/host/firmware-tests/tests/ch23_robust.rs:app_image}}
```

`serving` is Chapter 19's `HttpFiles` on port 8080 of the lab's network, behind the
access point that `ch23_ota` joins.

### Confirmed

The first test serves 2.0.0 to 1.0.0:

```rust
{{#include ../../code/host/firmware-tests/tests/ch23_robust.rs:confirmed}}
```

The console of the S3's run, which takes 5.0 s of emulated time:

```text
ota: ch23-robust 1.0.0 in Ota0: a confirmed image
link: online at 10.0.2.15 after 1136 ms
ota: downloading 548880 bytes into Ota1
ota: ch23-robust 2.0.0 is newer: taking it
ota: 256 KiB written
ota: 512 KiB written
ota: 2.0.0 written to Ota1, 548880 bytes in 1638 ms, read back and selected; restarting
ota: ch23-robust 2.0.0 in Ota1: a new image's first boot: on trial
link: online at 10.0.2.15 after 1137 ms
ota: self-test passed and online: 2.0.0 confirmed
ota: downloading 548880 bytes into Ota0
ota: no update: 2.0.0 is not newer
ota: done
```

The image of 536 KiB took 1.6 s to download, check, write and read back, about
327 KiB/s over the emulated Wi-Fi. After the restart, 2.0.0 found itself `New`, went on
trial, came online and confirmed itself. Then it asked the server again, as every boot
does, was offered itself, and refused before writing a byte to `ota_0`, where 1.0.0 is
still kept. The test then cuts the power and boots the flash again, and 2.0.0 starts as
a confirmed image. On the S31 the image is 594 KiB and takes 1.5 s.

### Rolled back

The second test serves the broken 2.0.1:

```rust
{{#include ../../code/host/firmware-tests/tests/ch23_robust.rs:rolled_back}}
```

The S3's console from the install on, with the panic's backtrace left out:

```text
ota: 2.0.1 written to Ota1, 548816 bytes in 1638 ms, read back and selected; restarting
ota: ch23-robust 2.0.1 in Ota1: a new image's first boot: on trial
panicked at ch23-robust/src/bin/ch23_ota_broken.rs:35:24:
index out of bounds: the len is 3 but the index is 3
panic: written down; restarting
ota: ch23-robust 2.0.1 in Ota1: an image on trial did not confirm itself: rolling back
ota: ch23-robust 1.0.0 in Ota0: back on the previous image after a rollback
ota: 2.0.1 failed its trial; it will not be taken again
link: online at 10.0.2.15 after 1136 ms
ota: downloading 548816 bytes into Ota1
ota: no update: 2.0.1 was installed before and rolled back
ota: done
```

Three restarts: into 2.0.1, out of its panic, out of the rollback. Then 1.0.0 runs
again, knows which version failed, and refuses it when the server offers it again. The
next version, 2.0.2, would be taken. The S31 prints the same lines, with its own image
size and link time.

### Refused

The third test serves three images that must not be installed: 2.0.0 with one bit
flipped in the middle, 2.0.0 cut 4 KiB short, and 2.0.0 built for the other chip:

```rust
{{#include ../../code/host/firmware-tests/tests/ch23_robust.rs:refused}}
```

The flipped bit is found by the checksum at the end of the segments, before the SHA-256
is even compared: `ota: no update: refused: checksum 0x76, expected 0x77` on the S3. The
short image ends before its digest, and the foreign one is refused from its header,
after the first sector. None of them restarts the chip, and the half-written slot is
never selected.

### The power goes off

The last update test cuts the power while the download is halfway, right after
`ota: 256 KiB written`, 2.4 s after power-on on the S3:

```rust
{{#include ../../code/host/firmware-tests/tests/ch23_robust.rs:power_cut}}
```

The flash that `power_off` returns has half an image in `ota_1` and the same `otadata`
as before, so the next boot starts 1.0.0 from `ota_0`, downloads the update again from
the beginning, and installs it. A cut during `activate_next_partition` itself would
leave one `otadata` sector half written; its CRC fails, and the bootloader uses the
other sector, which still selects `ota_0`. Chapter 21's tests showed how to cut at many
moments around one write; doing the same here is an exercise.

## Sleep

The Lab Monitor runs from the mains and never sleeps. A sensor it reads over the network
might not: a temperature logger in a cold room, a door sensor, a leak detector, each on
a battery that should last a year. For those, the question is not how fast the code
runs but how long the chip can do nothing.

### Where the current goes

The figures in this section come from Espressif's ESP32-S3 datasheet ("Current
Consumption"), not from a measurement, and they are for the chip alone. A board adds its
regulator's quiescent current, LEDs, sensors and pull-ups, often more than the chip.

| State | What runs | Current (datasheet) |
| --- | --- | --- |
| Active, radio transmitting | CPU, Wi-Fi | hundreds of mA, in bursts |
| Modem sleep | CPU; radio off between beacons | tens of mA |
| Light sleep | nothing; RAM and peripherals keep their state | about 240 µA |
| Deep sleep | the RTC domain: its timer, its memory | about 8 µA |

In **light sleep** the clocks stop and the CPU pauses where it is. A wake source (a
timer, a GPIO, a UART, Wi-Fi's beacons) starts the clocks again, and the program
continues after the call that put it to sleep. In **deep sleep** everything but the RTC
domain loses power. The wake is a reset: the bootloader runs, `main` starts over, the
reset reason is `CoreDeepSleep`, and only the RTC memory may still hold what the last
run left in it.

esp-hal 1.3.0 puts both behind `esp_hal::rtc_cntl::sleep::LowPower`. The timer wake is a
deadline, set with `set_wakeup_deadline(instant)`, and the other drivers arm their own
wake sources. `sleep_light(config)` returns after the wake, and `sleep_deep(config)`
never returns. `ch23_deep_sleep` is a sensor node's whole cycle:

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_deep_sleep.rs:wakes}}
```

```rust
{{#include ../../code/firmware/ch23-robust/src/bin/ch23_deep_sleep.rs:cycle}}
```

The program runs once per wake, from the top. A real node would read its sensor and
send the reading before it sleeps; this one counts its wakes in RTC fast memory and
prints the budget it is on. On the emulated S3, three wakes take two minutes of
emulated time and less than a second of yours:

```text
{{#include ../../code/firmware/ch23-robust/golden/ch23_deep_sleep-s3.txt}}
```

Between two wakes the chip does nothing for a minute: both cores are parked, and only
the RTC timer counts. Each wake is a reset. esp32sim's log shows `chip reset at
t=60.016s: cause 0x5 (DEEPSLEEP)`, the ROM's first line says `rst:0x5 (DSLEEP)`, the
bootloader runs again, and `main` starts over and finds the count where the last wake
left it.

The budget line is honest only about time. The emulated node is awake for 6 ms, from
the reset to the budget, because it reads and sends nothing, so the average is 18 µA
and a cell would last 111,111 hours, almost 13 years. A node that joins Wi-Fi is awake
for seconds; "A power budget" below does that arithmetic.

Whether RTC fast memory keeps its contents through deep sleep depends on its power
domain staying on. `RtcSleepConfig` on the S3 has a field for that,
`rtc_fastmem_pd_en`, but esp-hal 1.3.0 does not apply it to the hardware. esp32sim
keeps the RTC memories through every deep sleep, whatever the configuration says, so
the count growing here proves the program's logic, not the chip's. On a board it is
the first thing to check.

The emulated test checks the timing as well: a minute between two wakes, and two
resets in three wakes.

```rust
{{#include ../../code/host/firmware-tests/tests/ch23_robust.rs:deep_sleep}}
```

> [!NOTE]
> **Changed in esp-hal 1.x:** older examples create a `TimerWakeupSource` with a
> duration and pass a list of sources to `Rtc::sleep_deep`. In esp-hal 1.3.0 sleep
> belongs to `LowPower`, each driver arms its own wake source, and the timer's is an
> absolute deadline, so time spent between arming and sleeping does not stretch the
> sleep.

> [!NOTE]
> **Emulator:** esp32sim models deep sleep on the S3 since revision `dbd421ae`
> (esp32sim's #487). The sleep request with the digital domain's power-down parks both
> cores, and the RTC timer's alarm wakes the chip with a `CoreDeepSleep` reset and the
> timer as the cause. The timer is the only wake source modeled: a GPIO, touch or ULP
> wake never comes. Light sleep is not modeled at all, so the hardware never reports a
> wake or a rejection, and esp-hal's `sleep_light` waits for one forever. In Trial T8,
> before that revision, a 100 ms light sleep and a 200 ms deep sleep each ended only
> when a 2 s RTC watchdog reset the chip; the deep sleep now ends on time, the light
> sleep still does not. The emulator models no current, so this section's currents
> are the datasheet's.

> [!NOTE]
> **S31:** esp-hal 1.3.0 has a sleep driver for the S31 too, with the same
> `LowPower`. The book has not tried it in esp32sim, so `ch23_deep_sleep`
> stays on the S3. The S31 also runs from mains in this book.

### Sleep and Embassy

An Embassy executor with nothing to do already waits for an interrupt (Chapter 5). The
CPU stops executing, but its clocks run, and the chip draws milliamps. esp-rtos 0.5 can
go further: `esp_rtos::sleep::configure(peripherals.LPWR)` returns an idle hook, and
`esp_rtos::start_with_idle_hook` starts the scheduler with it. Whenever no task is ready,
no `esp_hal::rtc_cntl::WakeLock` is held and the next timer is at least
`ESP_RTOS_CONFIG_LIGHT_SLEEP_MIN_US` away (1 ms by default), the hook puts the chip in
light sleep until that timer. esp-hal measures each sleep with the RTC timer, which
keeps counting, and moves the system timer forward by as much, so the time that
Embassy's timers read stays continuous. Take a `WakeLock`
while a peripheral is in the middle of something that sleep would interrupt, a DMA
transfer or a UART receive.

In the emulator this still freezes at the first idle moment, since esp32sim does not
model light sleep (T8): the S3's automatic light sleep, behind a watchdog, ended in the
watchdog's reset after one second. Whether Embassy's timers stay exact across light
sleep is a question for a board.

### A power budget

Most of the time a sensor node sleeps, and most of its charge goes in the moments it is
awake. The arithmetic is a weighted average over one cycle, in the logic crate:

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/power.rs:figures}}
```

```rust
{{#include ../../code/firmware/ch23-robust-logic/src/power.rs:budget}}
```

Its test takes a node that wakes once a minute and is awake for 2 s at an assumed
100 mA (Wi-Fi joins and sends), then sleeps for 58 s:

| Asleep in | Average | A 2,000 mAh cell lasts |
| --- | --- | --- |
| deep sleep, 8 µA | 3.3 mA | 598 h, about 25 days |
| light sleep, 240 µA | 3.6 mA | 561 h |
| never asleep | 100 mA | 20 h |

The 2 s awake cost 3.33 mA of the 3.34 mA average. Deep sleep's 8 µA against light
sleep's 240 µA barely shows: what matters is the time awake. Joining Wi-Fi in 300 ms
instead of 2 s, or sending every ten minutes instead of every minute, does far more
than the choice between sleeps. Measure the awake current and its length on a board,
put them in the budget, and only then decide what to optimize.

## The Lab Monitor

The capstone in Chapter 25 takes the whole of `ch23-robust`:

- The supervisor feeds the RTC watchdog with a 2 s timeout while the lab task, which
  takes the sensors' samples, and the display report on time. The network task is not
  watched, because its waits take seconds on purpose; a panic there still leaves a
  record. The supervisor starts once the device has joined the network, for a reason
  Chapter 25 measures. On the S31, where the emulator's watchdog does not run, the code
  is the same and the faults test runs on the S3 only.
- The crash record and the boot history live in RTC fast memory, and each boot prints
  what ended the last one. The breadcrumb is cleared once a boot has read it, so a
  crash before any task starts a step blames none.
- Three crashes in a row start safe mode: sensors off, display, network and updater on,
  the status ring magenta.
- The updater runs at every boot, confirms a new image once it is online and its
  sensors have answered, and rolls it back otherwise. Before it activates an update, it
  writes a marker to a sector of its own, which closes the power-cut window between the
  two `otadata` writes. The window before a new image claims itself stays open, as
  here.

## On a board

- **Measure current.** A USB power meter shows the awake current, and the INA226 of
  Chapter 9 on a shunt in the supply line shows the sleep current and the length of
  each wake. Feed both into the budget.
- **Check the watchdog's timing.** Feed the RTC watchdog for a while, stop, and time the
  reset with a GPIO toggled at the last feed. Then do the same with a stage 1 timeout,
  and compare with the half-time this chapter expects from esp-hal 1.3.0.
- **Brown-outs.** A weak USB supply that dips when Wi-Fi transmits resets the chip with
  `SysBrownOut`. The boot logic does not count it as a crash, and the event log shows it.
  Many "random resets" are this.
- **Strapping pins and deep sleep.** A few pins are read at every reset, the wake from
  deep sleep included. Keep anything that drives them in a known state while asleep.
- **A slow, flaky link.** An update over a weak Wi-Fi signal takes minutes and fails
  often. Interrupt it on purpose, by switching off the access point in the middle, and
  check that the device keeps running the old image.
- **A bootloader with rollback.** For the window before the claim, build ESP-IDF's
  bootloader with `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE` and give it to espflash with
  `--bootloader`. Then the bootloader moves `New` to `PendingVerify` itself, and the
  updater's `AtBoot::decide` sees `PendingVerify` on the trial boot: change the trial
  branch to accept it.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I),
> `ch23_watchdog_recovery` went through the same four boots as in esp32sim: a hang, a
> spin, a panic with the same backtrace, address for address, then safe mode after three
> crashes in a row, the panic 1,667 ms into boot 3 against 1,506. Its first boot came
> after an `Other` reset, espflash's through the chip's USB port, where esp32sim starts
> with a power-on. The first lines after each watchdog reset did not reach the computer,
> because the reset restarts the USB port; the crash record in RTC memory did not need
> them. That memory outlives more than a reset: writing the next program to the flash
> does not power the chip down either. The Lab Monitor, which keeps its history in the
> same block with the same magic number and CRC, was flashed later that day, read this
> program's three crashes as its own, and started in safe mode (Chapter 25).
> Unplugging the board, or a reset by its EN line, is a power-on, and then the boot
> logic's first rule ignores the block. In the board's first runs, on 15 and 16 December
> 2026, with esp-hal 1.2.3, `ch23_deep_sleep` woke on its timer every minute, and its
> counter in RTC fast memory grew to wake 17, so esp-hal 1.2.3's defaults keep that
> memory powered. Each wake lasted about 160 ms against 6, mostly the boot, which made
> its budget read 256 to 284 µA against 18. While it slept, the chip's USB port was
> gone; its lines appeared on UART0. The second run left it out for that reason.
> `ch23_ota` joined the network but found no update server: `localhost`, the book's
> default, has no address on the router's DNS. Current, the watchdog's timing and an
> interrupted update have not been measured.

## Common pitfalls

- **Feeding the watchdog from an idle task.** It proves only that the executor runs.
  Feed it from a supervisor that hears from every task.
- **Calling `set_stage_action` before `enable`.** `Rwdt::enable` sets every stage's
  action to its default, stage 0 to `ResetSystem` and the others to `Off`. Set your own
  actions after it.
- **Resetting from the supervisor.** It works for a stall it sees and misses a spin it
  cannot see. Stop feeding and let the watchdog reset the chip in both cases.
- **A breadcrumb before an `.await`.** Another task can run before the step does. Store
  it right after the `.await`.
- **Trusting kept memory.** After a power-on it holds noise, after a reset in the middle
  of a write half a record. Check a magic number and a checksum, and validate every
  value.
- **Kept memory from the last program.** Flashing resets the chip without a power-on,
  so RTC memory still holds what the previous program wrote. A program with the same
  block, magic number and checksum, as the Lab Monitor and this chapter's programs
  share, reads that history as its own (Appendix I). Power the board off and on, or
  reset it by its EN pin, after flashing a different program.
- **Hooks that are not linked.** A program that uses nothing from the crate with the
  hooks fails to link with `undefined reference to 'custom_pre_backtrace'`. Add
  `use the_crate as _;`.
- **Counting a restart as a crash.** An update's restart or a brown-out is not the
  firmware's fault, and must not push the device into safe mode.
- **Selecting a slot before checking it.** Check the image as it arrives and read the
  slot back, then activate. The bootloader's own check comes too late to choose.
- **Believing `selected_partition()` is the running slot.** After a rollback it is the
  slot that failed. `booted_partition()` says which one runs.
- **Confirming before the network is up.** A firmware that cannot reach the update
  server can never be replaced. Make "online" part of the self-test.
- **Taking a rolled-back version again.** Without the rule, the device installs the same
  broken image after every rollback.
- **A SHA-256 as proof of origin.** It proves the bytes are whole, not who made them. Sign
  images, or use secure boot.
- **Optimizing the sleep current first.** For a node that wakes once a minute, the
  awake time dominates the budget.

## Summary

- A watchdog resets the chip when the firmware stops feeding it. The RTC watchdog's
  stage 0 with `ResetSystem` is the right default; `esp_hal::init` disables all
  watchdogs, and the program enables the one it wants.
- Feed it from a supervisor that collects a heartbeat from each important task, with a
  limit per task. A hang is found by the supervisor, which writes a record and stops
  feeding; a spin stops the supervisor too, and the watchdog resets the chip regardless.
- `reset_reason()` says how the chip was reset. A block in RTC fast memory, with
  `#[esp_hal::ram(unstable(rtc_fast, persistent))]`, says why: a crash record and a
  boot history, behind a magic number and a CRC-32, and a breadcrumb for the resets that
  leave no record.
- esp-backtrace's `custom-pre-backtrace` and `custom-halt` write the record and restart
  the chip after a panic. They must be linked into every program that enables them.
- A boot counter starts safe mode after three crashes in a row and forgives them after a
  stable minute. Safe mode keeps what is needed to receive a fix.
- Updates go into the other of two slots, checked while they download (layout, checksum,
  SHA-256, project, chip, version), read back, and only then selected in `otadata`.
- espflash's bootloader does not roll back. The application claims a new image at its
  first boot, confirms it once it is online, and rolls back an image it finds still
  claimed. On both emulated chips: 2.0.0 installed in about 1.6 s and confirmed, 2.0.1
  rolled back after its panic and refused afterwards, damaged and foreign images
  refused, and a power cut halfway left 1.0.0 running.
- Light sleep pauses the chip and continues; deep sleep powers almost all of it down and
  wakes through a reset. The emulated S3 wakes from deep sleep on its timer, a minute's
  cycle in a fraction of a second, but never from light sleep. esp-hal 1.3 has a sleep
  driver for the S31, not yet tried in esp32sim. For a node that wakes once a minute,
  the time awake decides the battery's life.

## Exercises

1. **A watchdog interrupt.** Use stage 0 with `Interrupt` and stage 1 with `ResetSystem`,
   and in the interrupt handler write a record that says the watchdog was about to fire,
   with the breadcrumb.
   *Hint:* call `set_stage_action` after `enable`, and `listen` on the `Rwdt`. The
   emulated S3 never delivers the watchdog's interrupt (T8), so this one needs a board;
   the host tests of `Boot::begin` need a new `Cause`.

2. **Name the stuck step.** Extend the breadcrumb from a task to a step: the sensors task
   has three (read, convert, publish), and a spin should be blamed on the step.
   *Hint:* one byte for the task and one for the step, in the same atomic. Add the step
   to `CrashRecord`, and change the magic number, since the layout changes.

3. **Guard the trial with the watchdog.** A new image that hangs during its trial
   instead of panicking is never rolled back. Make the updater run the supervisor from
   the first half of the chapter during the trial.
   *Hint:* the trial's tasks are the network task and the updater itself. Test it with a
   fourth build whose self-test awaits forever, on the S3.

4. **Cut the power everywhere.** Write a test that cuts the power at 20 moments around
   `activate_next_partition`, as Chapter 21 did around a save, and checks that every
   next boot starts either 1.0.0, or 2.0.0 on trial. One of the moments should find the
   two-writes window described under "Downloading into the other slot"; then close it.
   *Hint:* find the moment from the time `run_until_console` returns for the line
   `ota: 2.0.0 written`, and step back from it in microseconds. One way to close the
   window: before activating, write a marker to a sector of your own that says "an
   update was just selected", and let `AtBoot::decide` treat a selected image with that
   marker as `New`. Chapter 25 does this for the Lab Monitor; try it before you read
   how.

5. **A budget for your own node.** Put the numbers of a node you would build into
   `Budget`: how often it wakes, how long it needs Wi-Fi, how much it draws. Then find
   the longest interval that gives a year on two AA cells.
   *Hint:* two alkaline AA cells hold about 2,500 mAh; keep a margin for the cold and
   for self-discharge. Write the answer as a host test.
