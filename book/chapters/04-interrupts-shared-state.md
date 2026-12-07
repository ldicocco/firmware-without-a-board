# Chapter 4 · Interrupts and Shared State

> [!NOTE]
> **Sketch, 7 December 2026.** Part I, Chapter 4; builds on Chapters 2 and 3. Chips: S3
> yes, S31 yes (plan Section 5.3; GPIO interrupts on the S31 need esp32sim #396 and its
> timer groups #392, both on `main` at `50efed94`). Boards: `atech14` (button on GPIO 17)
> and `mosaico` (AI key on GPIO 7). Crates: `esp-hal` 1.2.3 (`gpio`, `interrupt`,
> `timer`), `critical-section` 1.2. Trials: none beyond T1; the program is not written
> yet. Plan: Sections 4 (idea 1), 5.2 and 11.

Chapter 3's button loop asked the pin "are you pressed?" thousands of times a second,
and the answer was almost always no. Hardware can do better. Every GPIO pin can watch for
an edge on its own, every timer can count without the CPU, and when either has
something to report it raises an interrupt: the core stops what it was doing, saves
enough state to come back, runs a short function you registered, and returns. Your main
loop no longer polls. It can even stop and wait for the next interrupt.

That is the good news. The bad news is that the interrupt handler and your main code now
run at unpredictable moments relative to each other, and both want the same data: the
button driver, a press counter, the time of the last edge. On a desktop you would reach
for a thread and a `Mutex`. Here there is no OS to provide either, and the "thread" is
a function that can start between any two instructions of your main loop.

This chapter shows how esp-hal registers handlers, how interrupts reach the core on each
chip, and the standard way to share state with a handler: a critical section around a
`Mutex<RefCell<Option<T>>>`. It works, and you will write it, and by the end of the
chapter you will have a list of reasons to want something better. Chapter 5 is that
something.

**In this chapter you will learn:**
- what an interrupt is on these cores, and how a peripheral's event reaches a CPU
  through the S3's interrupt matrix or the S31's CLIC
- how to register a handler with `#[esp_hal::handler]` and `set_interrupt_handler`,
  and what priorities mean
- why sharing data with a handler needs a critical section, and how the
  `Mutex<RefCell<Option<T>>>` pattern works
- when an atomic is enough, and what atomics each architecture supports
- how to run a hardware timer (timer group or SYSTIMER) with an alarm interrupt
- what remains awkward, and which of those problems Chapter 5 solves

## What an interrupt is

Plan:
- The sequence: a peripheral sets a status bit; a line goes to an interrupt controller;
  the core finishes an instruction, saves state, jumps to a vector; esp-hal's dispatcher
  calls your handler; the handler clears the cause; the core returns.
- Compared with a signal handler or a thread: it preempts, it cannot block, it must be
  short, and it shares memory with the code it interrupted.
- Latency, and why the emulator measures it but not to the nanosecond:
  `--irq-latency` reports cycles from a line appearing to the core taking it.

## The interrupt matrix and the CLIC

Plan:
- Many peripheral sources, few CPU interrupt lines: the S3's interrupt matrix maps each
  source to a line of either core, with levels fixed per line. The S31 has an interrupt
  matrix too, in front of a CLIC (core-local interrupt controller), the RISC-V
  extension with per-interrupt priority and preemption (esp-hal selects its CLIC code
  for the S31; esp32sim's `docs/esp32s31.md` describes the model: 169 sources, two cores).
- What the reader needs from this: esp-hal does the mapping. You choose a handler and a
  priority; `esp_hal::interrupt::Priority` has `Priority1` to `Priority3` on the S3 and
  `Priority1` to `Priority8` on the S31.
- Two cores: handlers run on the core that enabled the interrupt (check the wording for
  GPIO on the S3 against esp-hal's docs, which differ per chip); Chapter 22 returns.

## Registering a handler

A handler in esp-hal is a plain function with an attribute. `#[esp_hal::handler]` turns
it into something the interrupt system can call and attaches a priority, the lowest by
default or the one you give with `priority = ...`. You then hand it to the driver whose
interrupt it serves. For GPIO that driver is `Io`, created from the `IO_MUX` peripheral:
`io.set_interrupt_handler(handler)` registers one handler for all GPIO pins. Each
`Input` decides what it reports with `listen(Event::FallingEdge)` (or `RisingEdge`,
`AnyEdge`, `LowLevel`, `HighLevel`).

Plan:
- One handler for every pin: it must ask each `Input` it cares about whether it fired
  (`is_interrupt_set`) and clear it (`clear_interrupt`); esp-hal does not clear GPIO
  interrupts for you when you register your own handler (its docs say so). Forgetting
  to clear is the classic interrupt storm.
- A level interrupt fires as long as the level lasts, so a handler must `unlisten`.
- Where `Input` lives so the handler can reach it: the next section.

## Sharing state with a handler

The handler is a function with no arguments, called by hardware. It cannot borrow
anything from `main`. Whatever it needs must live in a `static`, and a `static` that
two contexts mutate needs three things: a way to start empty (the driver does not exist
until `main` creates it), a way to mutate through a shared reference, and a guarantee
that the two sides never touch it at the same time. In Rust those three are `Option`,
`RefCell` and a `Mutex` from the `critical-section` crate, nested in that order:

```rust
// Illustrative, not compiled: the pattern from esp-hal's own GPIO documentation.
static BUTTON: Mutex<RefCell<Option<Input>>> = Mutex::new(RefCell::new(None));

critical_section::with(|cs| BUTTON.borrow_ref_mut(cs).replace(button));
```

Plan:
- What `critical_section::with` does here: masks interrupts for the closure's duration,
  and the `cs` token proves to the type system that it did. esp-hal provides the
  implementation (`impl-critical-section`, on by default), multicore-safe (check how).
- Why it is painful: an `Option` checked on every access; `RefCell`'s runtime borrow
  check (a panic in a handler is a crash); interrupts masked while the closure runs,
  which adds latency to every other interrupt; and the code reads inside out.

## Atomics

Plan:
- When the shared state is one number or one flag, an atomic is enough and needs no
  critical section: `AtomicU32::fetch_add` in the handler, `load` in `main`.
- Both chips have native 32-bit atomics with compare-and-swap: the S31's RISC-V cores
  through the `A` extension, the S3's Xtensa cores through a compare-and-set
  instruction (check both target specs; and check the S3's atomics on PSRAM).
  Neither has 64-bit atomics; `portable-atomic` fills the gap (check how it is configured
  in this stack).
- Ordering: `Relaxed` for a counter, `Release`/`Acquire` for "data is ready".

## Hardware timers

Plan:
- Two kinds on both chips: the timer groups (`TimerGroup::new(peripherals.TIMG0)`, with
  `timer0` and `timer1`) and the SYSTIMER (`SystemTimer::new(...)`, with `alarm0` to
  `alarm2`). Chapter 5 hands one of them to esp-rtos as Embassy's clock.
- `PeriodicTimer::new(timer)`: `start(Duration::from_millis(1000))`, `listen`,
  `set_interrupt_handler`, `clear_interrupt` in the handler. `OneShotTimer` with
  `schedule` for a single alarm.
- The handler's work: as little as possible; set a flag or bump an atomic.

> [!NOTE]
> **Emulator:** on the S3, esp32sim models the interrupt matrix, GPIO edge and level
> interrupts, both timer groups' timers with alarms, auto-reload and interrupts, and the
> SYSTIMER. On the S31 it models the CLIC and the matrix for the sources it has; esp-hal's
> GPIO interrupts arm there since #396 and the timer groups count since #392. Timer-group
> watchdogs are stubs that never fire, and two cores interleave functionally, not
> cycle by cycle.

> [!NOTE]
> **S31:** `esp32sim` v0.4.0 cannot run this chapter on the S31: it lacks #392 and #396.
> The book pins a revision of `main` that has both (plan, decision 10).

## The problems that remain

Plan, as the chapter's closing list, each to be answered in Chapters 5 and 6:
- State that belongs to one piece of logic lives in globals, wrapped three times.
- The main loop still has to decide when to sleep and what to check after waking.
- Waiting for "a press or a timeout, whichever comes first" is a hand-written state
  machine.
- Every critical section delays every interrupt.
- One GPIO handler serves all pins, so unrelated code shares a function.
- Nothing composes: adding a second button means editing the handler, the statics and
  the loop.

## The example

`ch04_edge_counter` (S3 on `atech14`, S31 on `mosaico`): the button (GPIO 17, or the AI
key on GPIO 7) listens for falling edges, and the GPIO handler bumps an `AtomicU32` and
clears the interrupt (the `Input` lives in a `Mutex<RefCell<Option<_>>>`). A timer-group
`PeriodicTimer` fires every second, and its handler sets a flag; the main loop prints
the count when the flag is set and otherwise waits for an interrupt (check how to wait
for an interrupt on each core in esp-hal 1.2.3). A script presses the button a known
number of times, and the program exits after printing the final count. A second run
with a bouncing burst shows the counter counting bounces: debouncing an interrupt is
left to Chapter 5's `Timer`.

## The Lab Monitor

None yet. The counting and reporting pattern returns in Chapter 6's pipeline.

## On a board

Plan: a real button bounces, so the counter overcounts unless debounced; an
interrupt storm from an uncleared or level interrupt can starve the main loop or trip a
watchdog that the emulator never fires (Chapter 23). Measure latency with a logic
analyzer if you have one; the emulator's numbers are functional, not electrical.

> [!IMPORTANT]
> **Open questions.** (1) Write `ch04_edge_counter` and run it on both chips at
> `50efed94`: GPIO edge interrupts and `PeriodicTimer` on TIMG0 are expected to work on
> the S31 (cube-exploration used both), but not in this form. (2) The S3's atomics
> (target spec, PSRAM) and `portable-atomic`'s role. (3) Which core a GPIO handler runs
> on, per chip. (4) How to wait for an interrupt in a bare-metal esp-hal loop (a `wfi`
> or `waiti` wrapper, or none). (5) `ch01_hello`'s S3 report counted 105 exceptions and
> no interrupts; find out what those exceptions are (register-window spills, check)
> before the chapter explains "exception" on Xtensa. (6) Whether `--irq-latency` and
> `--vcd` give a figure worth showing. Risk: low; the S31's interrupt path is the
> youngest part of the stack.
