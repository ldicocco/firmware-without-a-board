# Chapter 4 · Interrupts and Shared State

Chapter 3's button loop asked the pin "are you pressed?" as fast as the core could spin,
and the answer was almost always no. Hardware can do better. Every GPIO pin can watch
for an edge on its own, every timer can count without the CPU's help, and when either
has something to report it raises an *interrupt*: the core stops what it was doing,
saves enough state to come back, runs a short function you registered, and returns to
where it left off. Your main loop no longer has to poll. It can stop and wait until
something happens.

That is the good news. The bad news is that the interrupt handler and your main code
now run at moments you do not control, and both want the same data: the button's
driver, a press counter, a flag that says "time to report". On a desktop you would give
each activity a thread and protect the shared data with a `std::sync::Mutex`. Here there
is no operating system to provide either, and the "thread" is a function that can start
between any two instructions of your main loop.

This chapter shows how an interrupt travels from a peripheral to a core on each of the
book's two chips, how esp-hal lets you register a handler for it, and the standard ways
to share state with that handler: atomics where a number is enough, and a critical
section around a `Mutex<RefCell<Option<T>>>` where it is not. You will write a program
that counts button edges in one interrupt and reports them from a timer interrupt, and
it will work. By the end of the chapter you will also have a list of reasons to want
something better, and Chapter 5 is that something.

**In this chapter you will learn:**

- what an interrupt is, and how it differs from a thread or a signal handler
- how a peripheral's event reaches a core: the S3's interrupt matrix and Xtensa
  interrupt levels, the S31's interrupt matrix and CLIC, and how esp-hal uses priorities
- how to write a handler with `#[esp_hal::handler]` and register it with
  `set_interrupt_handler`, and why it must clear what caused it
- why sharing data with a handler needs a critical section, and how the
  `Mutex<RefCell<Option<T>>>` pattern works, piece by piece
- when an atomic is enough, and which atomic instructions each chip has
- how to run a hardware timer with an alarm interrupt, and how to sleep between
  interrupts
- what remains awkward, and which of those problems Chapter 5 solves

## What an interrupt is

An interrupt starts in a peripheral. The GPIO block sees the level of pin 7 fall from
high to low; a timer's counter reaches the value of its alarm; a UART's receive buffer
fills up. Each of these sets a bit in one of the peripheral's status registers, and if
your program has enabled that event, the peripheral raises an *interrupt request*: a
signal on a wire that leaves the peripheral and heads for a CPU core.

When the request arrives and the core is allowed to take it, the core finishes the
instruction it is executing, saves the program counter and enough registers to resume
later, and jumps to a fixed address, its *vector*. The code there, which esp-hal
provides, saves the rest of the registers, works out which peripheral asked, and calls
the function you registered for it, your *handler*. Your handler does its work and,
crucially, clears the status bit that caused the request. Then it returns, the
dispatcher restores the registers, and the core continues the interrupted code as if
nothing had happened.

If you know Unix signals, an interrupt handler will feel familiar: it runs
asynchronously, in the middle of whatever your program was doing, on the same stack, and
there are strict rules about what it may do. If you think of it as a thread, the
comparison helps in one way and misleads in another. It helps because the handler and
your main code really are two flows of control sharing memory, with all the data races
that implies. It misleads because a handler is not scheduled: it cannot sleep, it cannot
wait for a lock that the code it interrupted holds (that code cannot run until the
handler returns, so the wait would never end), and it should finish quickly, because
while it runs, the interrupted code, and possibly other interrupts, wait for it.

Three rules follow, and every handler in this book keeps them:

- **Be short.** Record what happened, clear the cause, return. Printing, computing or
  waiting belongs in the main code.
- **Never block.** No busy-waiting for another event and no waiting for a lock the
  interrupted code may hold.
- **Clear the cause.** A request that stays raised is taken again the moment the handler
  returns, and the main code never runs again.

## From a peripheral to a core

A chip has far more interrupt sources than a core has interrupt inputs. The S3's
peripherals have nearly a hundred sources between them (in the register crate esp-hal
uses, GPIO is source 16 and the SYSTIMER's first alarm source 57). The S31 has more:
esp32sim's documentation counts 169, and there GPIO is source 61 and the SYSTIMER's
first alarm source 33. A core, on the other hand, has a few dozen interrupt lines. Both
chips solve this the same way at the first step, and differently at the second.

### The interrupt matrix

The first step is the *interrupt matrix*, a block that sits between the peripherals and
the cores. For each source and each core it holds one register that says which of the
core's interrupt lines the source is connected to, or none. Several sources can share a
line. Both chips have one, and esp-hal programs it for you whenever you register a
handler.

### Xtensa interrupt levels on the S3

Each of the S3's two Xtensa LX7 cores has 32 interrupt lines, and each line has a
priority *level* fixed in the silicon: line 1 is level 1, line 19 is level 2, line 23 is
level 3, and so on, up to levels that are reserved for debugging and for an interrupt
that cannot be masked. Some lines are wired to things inside the core, such as its own
timers and software interrupts, and the rest are available to the matrix. The core keeps
a current level in its processor status register, and takes a request only if the
request's level is higher. That is how nesting works: while a level-1 handler runs, the
core's level is 1, so a level-2 request can interrupt the handler, but another level-1
request waits.

### The CLIC on the S31

The S31's RISC-V cores have a *CLIC*, a core-local interrupt controller, the RISC-V
extension for microcontroller-style interrupts. Its idea is the same as Xtensa's levels,
but nothing is fixed in the silicon: every line has a level that software writes into
the CLIC, a threshold register (`mintthresh`) says which levels are masked, and the
core jumps through a table of vectors, one per line, in hardware. esp-hal configures the
CLIC for eight levels at start-up.

### What esp-hal does with them

You could, in principle, connect each source to a line of its own and write a vector per
line. esp-hal does something simpler, and the same on both chips: it reserves one CPU
interrupt line per priority level and connects every source to the line of the priority
you chose. When a line fires, esp-hal's dispatcher reads the interrupt matrix's status
registers, which say which sources are pending, and calls the handler of each pending
source that belongs to that priority. You only ever choose a *priority*:

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Interrupt controller | interrupt matrix, Xtensa levels | interrupt matrix, CLIC |
| esp-hal priorities | `Priority1` to `Priority3` | `Priority1` to `Priority8` |
| Lines esp-hal uses | 1, 19 and 23, one per level | 16 to 23, one per level |
| Waiting for an interrupt | `waiti 0` | `wfi` |

The type is `esp_hal::interrupt::Priority`, and its variants differ per chip, so code
that must build for both uses `Priority1` to `Priority3`. A higher number is a higher
priority, which can interrupt a handler of a lower one.

You will see this at work at the end of the chapter: esp32sim reports, for every run,
which lines each core took and which sources were connected to them.

> [!NOTE]
> **S31:** esp-hal 1.3.0 drives the S31's CLIC with its own code, selected for the chip
> at build time (`interrupt/riscv/clic.rs`), and esp32sim models the S31's matrix and
> CLIC for the sources it implements. The S31's GPIO interrupts work in esp32sim since
> pull request #396, which the release v0.4.0 does not include; the book pins a revision
> of esp32sim's `main` that does (Appendix E).

### Which core

Both chips have two cores, and an interrupt goes to one of them. esp-hal's rule is
simple: a handler runs on the core that registered it. Every program in this book runs
on core 0 until Chapter 22 starts core 1, so for now there is nothing to decide.

## Writing a handler

A handler in esp-hal is a plain function with an attribute:

```rust
// Illustrative: the shape of a handler.
#[esp_hal::handler]
fn on_tick() {
    // clear the cause, record what happened, return
}
```

The function takes no arguments and returns nothing. Nobody calls it from your code, so
there is nothing to pass in; the hardware calls it, through esp-hal's dispatcher. The
`#[handler]` attribute renames your function, makes it an `extern "C"` function so the
dispatcher can call it through a plain pointer, and defines a constant under the
original name, of type `esp_hal::interrupt::InterruptHandler`, which pairs the function
with a priority. So `on_tick` in the rest of your program is not a function but that
constant, and that is what you hand to a driver. Without arguments the priority is the
lowest, `Priority1`; with `#[handler(priority = Priority::Priority2)]` it is the one
you name.

Drivers whose peripheral can interrupt have a `set_interrupt_handler` method that takes
such a constant. It writes the function into esp-hal's table of handlers, connects the
peripheral's source to the line of the handler's priority in the interrupt matrix, and
enables it. Then the driver decides *which* events raise the request, usually with a
`listen` method. Both steps are needed: without `listen` the peripheral never raises the
request, and without your handler, none of your code runs when it does.

### GPIO interrupts: one handler for all pins

GPIO is a special case, because one GPIO block serves all pins, and every pin's events
arrive through the same interrupt source (on the S31, one source per core). The handler
belongs to `Io`, a small driver you create from the `IO_MUX`
peripheral, and each pin's driver decides what its pin reports:

- `Io::new(peripherals.IO_MUX)` and `io.set_interrupt_handler(handler)` register one
  handler for every pin.
- `input.listen(Event::FallingEdge)` enables the interrupt for one pin. The `Event`s are
  `RisingEdge`, `FallingEdge`, `AnyEdge`, `LowLevel` and `HighLevel`.
- In the handler, `input.is_interrupt_set()` says whether this pin is among those that
  fired, and `input.clear_interrupt()` clears its status bit. `input.unlisten()` stops
  listening.

Since the handler serves every pin, it must ask each pin it cares about whether it fired.
And esp-hal's documentation for `set_interrupt_handler` is explicit that with your own
handler, it clears nothing for you: either you clear the pin's status bit, and the pin
keeps reporting, or you `unlisten`, and the pin reports once. A level interrupt
(`LowLevel`, `HighLevel`) stays raised as long as the level lasts, so for those, clearing
is not enough and you `unlisten` until the level has changed.

The handler needs the pin's `Input` to do any of that. The `Input` was created in
`main`. How does a function with no arguments get hold of it?

> [!NOTE]
> **Changed in esp-hal 1.x:** Older examples define a handler as a function named after
> the interrupt source (`#[interrupt] fn GPIO()`), enable the source by hand, and create
> timers with a reference to the clocks. In esp-hal 1.x you write a `#[handler]` and give
> it to the driver's `set_interrupt_handler`, which binds it and enables the source. The
> GPIO interrupt API (`Io`, `listen`, `Event`), `#[handler]` and `wait_for_interrupt` are
> all behind esp-hal's `unstable` feature, which every crate in the book turns on.

## Sharing state with a handler

Whatever a handler needs must be reachable without arguments, and in Rust that means a
`static`. A `static` has one address for the life of the program, so the handler and
`main` both see the same one. Rust then asks two questions that C never asks.

The first is whether the `static` is safe to reach from two contexts at once. A `static`
must be `Sync`, which is the type system's way of saying "safe to share between
threads", and the compiler treats a handler like another thread. A `static mut` is the
C-style escape hatch, but every access to one is `unsafe`, and since the 2024 edition
taking a reference to one is an error by default. The book does not use them.

The second is how a `static` starts. Its initial value must be known at compile time,
and the `Input` for pin 7 does not exist until `main` has run `esp_hal::init`.

Three wrappers answer those questions, and you will find them, in this order, in almost
every bare-metal Rust program with interrupts:

```rust
// Illustrative: the pattern, from the outside in.
static BUTTON: Mutex<RefCell<Option<Input<'static>>>> = Mutex::new(RefCell::new(None));
```

- **`Option`** answers the second question. The `static` starts as `None`, which is a
  constant, and `main` replaces it with `Some(input)` once the driver exists. Everyone
  who reads it must handle `None`, the time before `main` got there.
- **`RefCell`** makes the inside mutable through a shared reference. A `static` only
  ever gives out `&` references, and clearing a pin's interrupt needs `&mut Input`.
  `RefCell` checks at run time that only one `&mut` exists at a time, and panics if a
  second borrow is attempted while the first is alive.
- **`Mutex`**, from the `critical-section` crate rather than `std`, makes the whole
  thing `Sync`. It does not lock anything by itself. It hands out its contents only to
  code that proves it is in a *critical section*: a stretch of code during which no
  interrupt handler can run, and no other core can be in a critical section.

### Critical sections

`critical_section::with` runs a closure inside a critical section and passes it a token,
`cs`, of type `CriticalSection`. The token is the proof. `Mutex::borrow(cs)` returns a
reference to the contents only when given one, and `borrow_ref_mut(cs)` does the same and
borrows the `RefCell` mutably in one call. The token cannot outlive the closure, so the
borrow cannot either, and the compiler makes sure that you only touch the shared data
while the critical section lasts.

What "no interrupt can run" means is up to an implementation that the `critical-section`
crate leaves to the platform, and esp-hal provides it (its `impl-critical-section`
setting, on by default). On both chips it does two things. It masks interrupts on the
current core: on the S3 it raises the core's interrupt level to 5 (the `rsil`
instruction), which masks every level esp-hal uses; on the S31 it raises the CLIC's
threshold (`mintthresh`) to its maximum and clears the global interrupt-enable bit in
`mstatus`, the first a workaround for a bug of the chip's compressed push and pop
instructions, which esp-hal applies on the S31. Then, because the chips have two cores and masking
interrupts on one core does nothing to the other, it takes a spinlock shared by both
cores, with an atomic compare-and-exchange. When the closure ends, it releases the lock
and restores the interrupt state it found, so critical sections can nest.

This is a real lock with a real cost: while any critical section is open, every
interrupt on that core waits, whatever its priority. Keep them short.

### The program's shared state

Here are the statics of this chapter's program, `ch04_edge_counter`:

```rust
/// Falling edges on the button's pin, counted by the GPIO handler.
static EDGES: AtomicU32 = AtomicU32::new(0);
/// Report periods that have ended, counted by the timer handler.
static TICKS: AtomicU32 = AtomicU32::new(0);

/// The button's driver: `main` creates it, the GPIO handler clears its interrupt.
static BUTTON: Mutex<RefCell<Option<Input<'static>>>> = Mutex::new(RefCell::new(None));
/// The timer's driver: `main` creates it, the timer handler clears its interrupt.
static TIMER: Mutex<RefCell<Option<PeriodicTimer<'static, Blocking>>>> =
    Mutex::new(RefCell::new(None));
```

Two of them are atomics, which the next section explains, and two follow the pattern:
the button's `Input`, which the GPIO handler needs to clear the pin's interrupt, and the
timer's driver, which the timer handler needs for the same reason. The type of the
second shows what the pattern costs in reading: the timer is wrapped three times before
anyone can use it.

The GPIO handler takes a critical section, borrows the button, and checks two things
before it acts: that the driver is there at all, and that pin 7 is one of the pins that
fired.

```rust
/// Runs when a GPIO pin that listens for an event has seen it.
#[handler(priority = Priority::Priority2)]
fn on_edge() {
    critical_section::with(|cs| {
        let mut button = BUTTON.borrow_ref_mut(cs);
        // `None` until `main` has stored the driver; then there is nothing to clear.
        if let Some(button) = button.as_mut()
            && button.is_interrupt_set()
        {
            button.clear_interrupt();
            EDGES.fetch_add(1, Ordering::Relaxed);
        }
    });
}
```

In `main`, the button is created, set to listen, and moved into the `static`:

```rust
let mut io = Io::new(peripherals.IO_MUX);
io.set_interrupt_handler(on_edge);

let mut button = Input::new(
    peripherals.GPIO7,
    InputConfig::default().with_pull(Pull::Up),
);
critical_section::with(|cs| {
    button.listen(Event::FallingEdge);
    BUTTON.borrow_ref_mut(cs).replace(button);
});
```

`listen` happens inside the same critical section that stores the driver, and the order
matters. If the pin listened first and an edge arrived before the driver was stored,
the handler would find `None`, return without clearing anything, and be called again at
once, forever. Inside the critical section no handler can run, so by the time one can,
the driver is in place.

`InputConfig::default().with_pull(Pull::Up)` turns on the pin's internal pull-up
resistor. The button connects the pin to ground when pressed, so a released button reads
high and a press is a falling edge, which is the event the pin listens for. (Chapter 3
explains pulls.)

The handler's priority is 2 and the timer's will be 1, so that an edge arriving while
the timer's handler runs is not kept waiting. Look again at what both handlers do,
though: almost all of their work is inside a critical section, and inside one, priority
counts for nothing. That is the first sign of a pattern that does not compose well.

### Why it is painful

The pattern works, and esp-hal's own documentation uses it. It also has costs, and you
have just paid most of them:

- **Every access is a ceremony.** A closure, a token, a borrow, and a check for `None`,
  for a value that, after the first few microseconds of the program, is always there.
- **The checks happen at run time.** `RefCell` panics if a second borrow is attempted
  while the first is alive, and in a handler, a panic stops the firmware. The compiler
  cannot rule it out; you can see the check in the compiled code, a call to
  `core::cell::panic_already_borrowed` in both chips' versions of `on_edge`.
- **Ownership is lost.** Once the driver is in the `static`, `main` no longer owns it.
  To stop the timer at the end of the program, `main` has to borrow it back through a
  critical section, like any handler.
- **Every critical section delays every interrupt.** Long ones delay them a lot, and
  priorities do not help. Exercise 3 measures it.
- **The state is global.** Any function in the crate can reach `BUTTON`. The data that
  belongs to one small piece of logic, "count presses", is spread over two statics, a
  handler and a few lines of `main`.

## Atomics

When the shared state is a single number or a flag, there is a lighter tool. An
*atomic* is a value that the hardware reads and writes in one indivisible step, so no
handler can see it half-updated and no update can get lost between a read and a write.
Rust's `core::sync::atomic` module has them, they work in `no_std`, and they are `Sync`
without any wrapper, so they can live in a plain `static`. `EDGES` and `TICKS` above are
`AtomicU32`s.

Why does a counter need an atomic at all? Consider `count += 1` on a plain integer. The
core loads the value into a register, adds one, and stores it back: three steps. If an
interrupt arrives after the load and its handler also increments the counter, the
handler's increment is overwritten when the interrupted code stores its stale value. On
a desktop, the same thing happens between two threads. `EDGES.fetch_add(1,
Ordering::Relaxed)` makes the three steps one: no handler and no other core can come
between them.

### What the two cores do with `fetch_add`

The two architectures implement that indivisible step differently, and the compiled
handler shows it. The S31's cores implement the RISC-V `A` extension (the `a` in
`riscv32imafc`), which has *atomic memory operations*: a single instruction that adds to
a word in memory. In the S31's build of `on_edge`, the increment is one instruction:

```text
li        a3, 0x1
amoadd.w  zero, a3, (a2)
```

The S3's Xtensa cores have no atomic add. They have a *conditional store*, `s32c1i`: it
stores a value only if memory still holds the value you expected, and tells you what it
found. `fetch_add` becomes a loop that reads the counter, computes the new value, and
retries the conditional store until nothing changed in between. Here is the core of that
loop from the S3's build of the same handler, with comments added:

```text
l32i.n         a13, a9, 0      # read the counter
loop:
addi.n         a14, a13, 1     # the new value
wsr.scompare1  a13             # the value memory must still hold
s32c1i         a14, a9, 0      # store if it does; a14 gets what memory held
...                            # compare a14 with a13
bnei           a15, 1, loop    # someone changed it: try again
```

(Both excerpts come from the release builds, disassembled with LLVM's `llvm-objdump`,
which rustup installs with its `llvm-tools` component, for the S31, and with the Xtensa
toolchain's `xtensa-esp32s3-elf-objdump` for the S3.)

Both are atomic, on one core and across two, and Rust gives you the same API for both.
The target specifications say what is available: both chips support atomics of 8, 16
and 32 bits, including compare-and-swap, and neither has 64-bit atomics, so
`core::sync::atomic::AtomicU64` does not exist for these targets. A 64-bit counter, such
as a time in microseconds, needs a critical section, or a crate such as
`portable-atomic`, whose default fallback provides 64-bit atomics on top of a lock.

> [!NOTE]
> **On a board:** esp-alloc's documentation warns that on the ESP32-S3 the atomic
> instructions do not work correctly on PSRAM. A `static` lives in internal RAM, so this
> chapter's atomics are safe; Chapter 8 returns to it when values start living on the
> heap.

### Ordering

Every atomic operation takes an `Ordering`. It is not about the atomic itself, which is
always indivisible, but about the memory operations *around* it: whether the compiler
and the core may move other reads and writes across it.

- **`Relaxed`** promises only that the operation is atomic. It is right for a counter
  whose value is the whole message, which is the case for both counters in this
  program: the main code wants to know how many edges there were, not anything else
  that happened before them.
- **`Release` and `Acquire`** are for an atomic that *publishes* other data. If a handler
  writes a sample to one place and then sets a "sample ready" flag, it sets the flag
  with `Release`, and the main code reads the flag with `Acquire`. Seeing the flag set
  then guarantees seeing the sample too.

Write the ordering your logic needs, not the one that happens to work: the code then
says what it means, and it stays correct when a second core joins in (Chapter 22).

### What atomics cannot do

An atomic holds a number. It cannot hold an `Input`, so the handler that has to call
`clear_interrupt` on a driver still needs the `Mutex<RefCell<Option<T>>>` around it. In
practice you will often use both, as this program does: atomics for the data that
flows between contexts, and the full pattern for the drivers that handlers must touch.

## Hardware timers and alarms

The program's second interrupt comes from a timer. Both chips have two kinds of
general-purpose hardware timer, and esp-hal drives both through the same two types.

- **The timer groups**, `TIMG0` and `TIMG1`. Each has 54-bit counters with a prescaler
  and an alarm, and a watchdog. Each group has two timers, `timer0` and `timer1`, on
  both chips. You create them with `TimerGroup::new(peripherals.TIMG0)`.
- **The system timer**, `SYSTIMER`: a 52-bit counter that runs at 16 MHz on both chips,
  with three *alarms*, comparators that fire when the counter reaches the value you
  set. It is the same counter that `esp_hal::time::Instant::now()` reads, so creating
  the driver does not reset it. You create it with
  `SystemTimer::new(peripherals.SYSTIMER)`, which gives you `alarm0`, `alarm1` and
  `alarm2`.

Either kind goes into one of two drivers from `esp_hal::timer`:

- **`PeriodicTimer::new(timer)`** fires every period: `start(period)` loads the alarm,
  turns on automatic reload and starts counting; `cancel()` stops it.
- **`OneShotTimer::new(timer)`** fires once: `schedule(timeout)` arms it, `stop()`
  disarms it. It also has blocking `delay_millis` and friends.

Both have `set_interrupt_handler`, `listen` and `unlisten`, and `clear_interrupt`, which
the handler must call. Here is the program's timer, on the SYSTIMER's first alarm:

```rust
let systimer = SystemTimer::new(peripherals.SYSTIMER);
let mut timer = PeriodicTimer::new(systimer.alarm0);
timer.set_interrupt_handler(on_tick);
let start = Instant::now();
timer
    .start(REPORT_PERIOD)
    .expect("half a second fits the timer's counter");
critical_section::with(|cs| {
    timer.listen();
    TIMER.borrow_ref_mut(cs).replace(timer);
});
```

`REPORT_PERIOD` is a `const` of type `esp_hal::time::Duration`, 500 ms.
`start` returns a `Result`, because a period can be too long for the counter, and half
a second cannot be, which is what the `expect` message says. `Instant::now()` just
before it gives the program a time zero for its reports. Then, as with the button, the
timer listens and moves into its `static` in one critical section.

Its handler clears the alarm's interrupt and counts one more period:

```rust
/// Runs when the timer's alarm fires, once per report period.
#[handler]
fn on_tick() {
    critical_section::with(|cs| {
        if let Some(timer) = TIMER.borrow_ref_mut(cs).as_mut() {
            timer.clear_interrupt();
        }
    });
    TICKS.fetch_add(1, Ordering::Relaxed);
}
```

Notice that the handler does not print the report. Printing takes time, and the console
driver may wait for room in a buffer, which is exactly what a handler must not do. The
handler records that a period ended; the main code does the reporting.

> [!NOTE]
> **Emulator:** Until revision `09d66784`, esp32sim counted the S3's timer groups at
> the 80 MHz APB clock whatever clock the timer selected. esp-hal selects the
> 40 MHz crystal clock for them, so on the emulated S3 a timer-group `PeriodicTimer`
> fired twice as often as it should: a 500 ms period came out as 250 ms, as the first
> version of this program showed. The SYSTIMER was right on both chips, which is why
> the program uses one of its alarms. The book reported the gap upstream with the
> register's description and a short program, and the fix (#480) is in the revision
> the book pins: in the emulator, as on a board, either kind keeps time.

## Sleeping between interrupts

With both handlers registered, the main code has nothing to do until one of them has
run. It could spin, testing `TICKS` millions of times a second, as Chapter 3's loop did.
Instead it sleeps: `esp_hal::interrupt::wait_for_interrupt()` executes the core's idle
instruction, `waiti 0` on the S3 and `wfi` on the S31, which stops the core until an
interrupt request arrives. The handler runs, and then execution continues after the
instruction.

```rust
let mut wakeups: u32 = 0;
let mut reported = 0;
for report in 1..=REPORTS {
    // Sleep until the timer handler has counted this report's period.
    while TICKS.load(Ordering::Relaxed) < report {
        interrupt::wait_for_interrupt();
        wakeups += 1;
    }
    let edges = EDGES.load(Ordering::Relaxed);
    println!(
        "report {report} at {} ms: edges {edges} (+{}), wake-ups {wakeups}",
        start.elapsed().as_millis(),
        edges - reported
    );
    reported = edges;
}
```

The loop waits for the timer to have counted `report` periods, sleeping in between, and
counts how often it woke up. Any interrupt wakes it, an edge as well as a tick, so after
waking it checks `TICKS` again and goes back to sleep if it is not yet time. The report
then reads the edge counter and prints the total and the increase since the last report.

There is a hole in this loop, and it is worth seeing exactly where. Suppose the timer's
interrupt arrives after `TICKS.load` has returned the old value, but before the core has
executed `wfi`. The handler runs, increments `TICKS`, and returns, and then the core goes
to sleep, with the news it was waiting for already in memory. It sleeps until the next
interrupt: the next edge, or the next tick half a second later. The report comes late.
This is the *lost wake-up* problem, and the window is only a few instructions wide, which
makes it rare and therefore hard to find. Because `TICKS` counts periods instead of being
a yes-or-no flag, no report is ever lost, only delayed; a `bool` flag could merge two
ticks into one.

Closing the window by hand means masking interrupts around the check and then sleeping
in a way that unmasks them in the same instant, which each architecture does
differently. Chapter 5's executor takes care of it: esp-rtos checks its wake-up flag and
suspends the waiting thread while holding its scheduler's lock, and remembers a wake-up
that arrives before the thread went to sleep (`ThreadFlag`, in esp-rtos 0.5.0).

At the end, the program stops the timer, which means borrowing it back from its
`static`:

```rust
// `main` gave the timer away; to stop it, it has to borrow it back.
critical_section::with(|cs| {
    if let Some(timer) = TIMER.borrow_ref_mut(cs).as_mut() {
        timer.unlisten();
        timer.cancel().expect("the timer is running");
    }
});
println!(
    "ch04_edge_counter: done, {} edges",
    EDGES.load(Ordering::Relaxed)
);
```

## Putting it together: `ch04_edge_counter`

The whole program is in `code/firmware/ch04-interrupts/src/bin/ch04_edge_counter.rs`.
The crate adds one dependency to Chapter 1's set, `critical-section`, from the
workspace, for `Mutex` and `with`. It runs on a bare module, `--board none` on both
chips, with a button between GPIO 7 and ground. The emulator has no button there, so a
script plays one:

```text
# A button wired from GPIO 7 to ground, pressed five times. Times are seconds of
# emulated time since power-on; `press PIN MS` pulls the pin low for MS milliseconds.
0.30  press 7 100
0.80  press 7 100
1.20  press 7 100
# One press with a bouncing contact: the level flips for 4 ms before it settles low.
1.700 gpio 7 0
1.701 gpio 7 1
1.702 gpio 7 0
1.703 gpio 7 1
1.704 gpio 7 0
1.800 gpio 7 1
2.30  press 7 100
```

Each line acts at an emulated time, in seconds since power-on. `press 7 100` pulls pin 7
low and lets it go 100 ms later: one clean press, one falling edge. The fourth press is
written out as single `gpio` lines one millisecond apart, the way a worn contact bounces
before it settles: three falling edges for one press.

From the root of the book's repository:

```sh
tools/fw.py s3 run -p ch04-interrupts --bin ch04_edge_counter -- \
    --script code/firmware/ch04-interrupts/scripts/presses.txt \
    --exit-on "ch04_edge_counter: done" --max-seconds 5
```

The script's path is relative to the directory you run the command from, which is the
repository's root here and in the harness line at the top of the program. Here is what
the S3 printed (emulated, esp32sim at revision `09d66784`, the S3 image built with
`esp-1.100`, as every run in this chapter):

```text
ch04_edge_counter on the esp32s3: counting falling edges on GPIO 7
report 1 at 500 ms: edges 1 (+1), wake-ups 2
report 2 at 1000 ms: edges 2 (+1), wake-ups 4
report 3 at 1500 ms: edges 3 (+1), wake-ups 6
report 4 at 2000 ms: edges 6 (+3), wake-ups 10
report 5 at 2500 ms: edges 7 (+1), wake-ups 12
report 6 at 3000 ms: edges 7 (+0), wake-ups 13
ch04_edge_counter: done, 7 edges
```

The S31 prints the same lines, apart from the chip's name. Read them against the script.
The clean presses at 0.3, 0.8 and 1.2 s add one edge each to the reports that follow
them. The bouncing press at 1.7 s adds three: the GPIO block cannot tell a bounce from a
press, and neither can the handler. The press at 2.3 s adds one, and the last half
second adds none. The reports come exactly 500 ms apart, because the emulator's time is
the chip's clock (Chapter 1).

The wake-ups tell you that the core slept. Thirteen wake-ups in three seconds: six
ticks and seven edges, and nothing else. Between them the core executed nothing. The
emulator confirms it in its end-of-run report:

```text
[emu] stop: Halted — core0 1499368 + core1 0 insns in 0.0s wall = 51.7 Minsn/s; emulated 3.006s (721486010 cycles); 85 exceptions, 13 interrupts
[irq] per core, cpu-int: count (peripheral sources mapped to it)
  core0 int1          6  sources [57,79]
  core0 int19         7  sources [16]
```

Compare the first line with Chapter 1's `ch01_hello`, which spun in `Delay` for
1.5 seconds and executed 361 million instructions on the S3. This program covered
twice the time with 1.5 million, the ROM, the bootloader and every `println!` included,
and the emulator ran its three seconds in about 0.03 s of wall time (the line rounds it
to 0.0 s), because it skips ahead while the core waits for an interrupt. The next
lines are the interrupt matrix and esp-hal's priorities at work: line 1 of core 0,
esp-hal's line for priority 1, was taken six times, for source 57, the SYSTIMER's
first alarm (source 79, `FROM_CPU_INTR0`, is on the same line for requests from the
other core, and never came); line 19, its line for priority 2, seven times, for source 16, GPIO.

The S31's report has the same shape: 13 interrupts, the alarm's source 33 on one line
and GPIO's source 61 on another, the lines esp-hal uses for priorities 1 and 2. (The
report counts the S31's lines from the first one after the CLIC's 16 reserved ones, so
esp-hal's lines 16 and 17 appear as `int0` and `int1`.) Its instruction count does not
show the sleep: on the S31 it equals the cycle count, 961,216,568 for 3.004 s at
320 MHz. The wall time does: 0.5 s for three emulated seconds, where `ch01_hello` needed
3.0 s for one and a half.

> [!NOTE]
> **Emulator:** esp32sim's `--irq-latency` adds, per line, the cycles from a request
> appearing to the core taking it. For this program it reports 0 on both chips: the core
> was asleep, and the emulator delivers a request at the next instruction. That is not a
> measurement of silicon, where waking and saving registers takes time. The flag is
> useful for the opposite case, code that keeps interrupts waiting, which Exercise 3
> builds.

The program's golden files hold the lines above, one file per chip, and
`tools/run_examples.py --only ch04` checks a fresh run of each against them.

## On a board

Wire a push button between GPIO 7 and ground on an S3 development board; the internal
pull-up does the rest. On Espressif's ESP-Mosaico, GPIO 7 is already the AI key, so the
S31 program counts its presses as it is. Flash the program as Chapter 1 showed and press
the button a few times.

Three things will differ from the emulator. First, a real button bounces, and how much
depends on the button: expect some presses to count as two or more edges, like the
scripted bounce, and a few to count as one. Second, the wake-ups. esp-hal's
documentation notes that on the RISC-V chips `wait_for_interrupt` returns at once while
a debugger is attached, so with a debug probe connected to the S31, the wake-up count
measures the loop, not the interrupts. Third, timing: the reports still come 500 ms
apart, but each edge reaches the handler a little later than in the emulator, which
does not model the cycles a core needs to wake up and enter a handler. If you have a
logic analyzer, put one probe on the button and toggle a spare pin in the handler to
see that latency.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no
> button on GPIO 7, `ch04_edge_counter` gave its six reports on time with 0 edges and
> one wake-up per report: the timer's. In esp32sim, the script's presses added an edge
> and a wake-up each. Bounce and interrupt latency need a real button and a logic
> analyzer, and wait for them.

## Common pitfalls

- **Not clearing the interrupt.** Comment out `button.clear_interrupt()` and run the
  program: no report ever appears. In the emulator, the S3 took the GPIO line 800,395
  times in two seconds and the S31 902,428 times, and the timer's line not once,
  because a priority-2 request was always pending. On a board the firmware seems to
  hang the same way, and a watchdog fed from the main loop (Chapter 23) would reset the
  chip; esp32sim's timer-group watchdogs never fire.
- **Listening before the driver is stored.** If a handler can run while its `static`
  still holds `None`, it cannot clear the cause, and the first event becomes a storm.
  Call `listen` inside the critical section that stores the driver, as this program
  does.
- **Borrowing the same `static` twice.** If a function borrows `BUTTON` while its
  caller, in the same critical section, still holds the `RefMut`, `RefCell` panics. Keep
  each borrow to the few lines that need it.
- **Long critical sections.** Everything inside `critical_section::with` delays every
  interrupt, regardless of priority. Edges that arrive meanwhile are not queued either:
  each pin has one status bit, so several edges become one interrupt. Do the work
  outside, and keep only the access inside.
- **Printing in a handler.** It is slow and may wait for the console. Count or flag in
  the handler, print in `main`.
- **Assuming 64-bit atomics.** `AtomicU64` does not exist on either chip. Use a 32-bit
  value, or a critical section.

## What Chapter 5 solves

`ch04_edge_counter` works, on both chips, and it sleeps when there is nothing to do,
which Chapter 3's loop could not. Look at what it took, though, for two simple
activities: counting edges, and reporting twice a second.

1. **State that belongs to one activity lives in globals.** The button's driver and its
   counter are statics that any code can reach, wrapped three times so that the
   compiler accepts them. Chapter 5's tasks own their drivers as local variables, and
   an `async` function keeps them alive across waits.
2. **Every access goes through a critical section.** And every critical section delays
   every interrupt. With Embassy, a task's state is only touched by that task, and
   critical sections shrink to the few places where data really crosses between
   contexts.
3. **The main loop sleeps by hand, and has a hole.** Checking a flag and then sleeping
   can lose a wake-up. Chapter 5's executor decides whether to sleep under its own lock,
   so a wake-up cannot fall between the check and the sleep.
4. **After waking, the loop has to work out what happened.** It re-checks every counter
   and flag, for every activity. An executor polls only the task whose event arrived.
5. **Waiting for "a press or a timeout, whichever comes first" needs a hand-written
   state machine** across two handlers and the loop. In Chapter 5 it is one `select` of
   two futures, `wait_for_falling_edge` and a `Timer`.
6. **Debouncing needs time in the handler.** Ignoring edges for 20 ms after a press
   means storing a timestamp in yet another static (Exercise 4). In a task, it is
   "wait for the edge, then wait 20 ms".
7. **Nothing composes.** A second button means a second `static`, a second branch in the
   one GPIO handler, and more code in the loop (Exercise 5 counts the edits). A second
   task in Chapter 5 is a second function, and the first is unchanged.

Chapter 5 does not make interrupts go away. Embassy's executor and esp-hal's async
drivers are built on exactly the handlers, atomics and critical sections of this
chapter. They write them once, correctly, so that you do not write them in every
program.

## Summary

- An interrupt is a request from a peripheral that makes a core stop, run a handler,
  and resume. Handlers must be short, must never block, and must clear what caused them.
- On both chips an interrupt matrix connects peripheral sources to the cores' interrupt
  lines. The S3's Xtensa cores have lines with fixed levels; the S31's RISC-V cores
  have a CLIC with levels set in software. esp-hal uses one line per priority on both:
  `Priority1` to `Priority3` on the S3, to `Priority8` on the S31.
- `#[esp_hal::handler]` turns a function into an `InterruptHandler` constant with a
  priority; a driver's `set_interrupt_handler` registers it, and `listen` chooses the
  events. GPIO has one handler for all pins, on `Io`.
- A handler reaches shared data through statics. Drivers go in a
  `critical_section::Mutex<RefCell<Option<T>>>`, accessed in `critical_section::with`,
  which masks interrupts and takes a lock shared by both cores.
- Numbers and flags go in atomics. The S31 adds with one `amoadd.w`; the S3 loops on a
  conditional store, `s32c1i`. Both have 8- to 32-bit atomics with compare-and-swap,
  and neither has 64-bit ones.
- `PeriodicTimer` and `OneShotTimer` drive a timer group's timer or a SYSTIMER alarm, with
  `start`, `listen`, `set_interrupt_handler` and `clear_interrupt`.
- `wait_for_interrupt` sleeps until the next interrupt; checking a flag and then
  sleeping can lose a wake-up. That, and the problems listed above, are what Chapter 5's
  executor solves.

## Exercises

1. **Both edges.** Change the button to listen for `Event::AnyEdge`. Before you run it,
   predict the total in the last line, and the increase in the fourth report, from the
   script. Then run it on both chips.
   *Hint:* a clean press is two edges, one down and one up. Count the bouncing press's
   changes of level line by line.

2. **The storm.** Comment out `button.clear_interrupt()` in `on_edge` and run the
   program with `--max-seconds 2`. Which lines appear, and why does `--exit-on` never
   match? Read the `[irq]` lines of the emulator's report: which line was taken, how
   often, and which line was not taken at all?
   *Hint:* the GPIO status bit stays set, so the request is raised again as soon as the
   handler returns; then compare the two handlers' priorities.

3. **A long critical section.** After the `println!` in the main loop, add
   `critical_section::with(|_| esp_hal::delay::Delay::new().delay_millis(300));` and run
   the program with `--irq-latency` added to the emulator's flags. How long did the
   longest edge wait, in cycles and in microseconds? How many edges does the program
   count now, and what happened to the bouncing press?
   *Hint:* find the reports' times and the script's presses that fall within 300 ms
   after them. A pin has one status bit, so edges that arrive while the handler cannot
   run are not queued.

4. **Debounce in the handler.** Make `on_edge` ignore any edge less than 20 ms after
   the previous one, so that the program counts 5 edges for the script's 5 presses.
   Where do you keep the time of the previous edge, and in what type?
   *Hint:* `Instant::now().duration_since_epoch().as_millis()` is a `u64`, and there is
   no `AtomicU64`. Milliseconds fit an `AtomicU32` for 49 days; the first edge needs
   care.

5. **A second button.** Add a second button on GPIO 6, with its own counter, and print
   its total in the done line. Add `press 6 100` lines to a copy of the script and run
   it on both chips. Then count the places you had to change, and compare with what a
   second button costs in Chapter 5.
   *Hint:* one `Io` handler serves every pin, so the new pin needs its own `static`, its
   own check in `on_edge`, and its own critical section in `main`. On the S31 you can
   also run the original program with `--board mosaico` and a script that says
   `press ai 100`: the Mosaico's AI key is GPIO 7.
