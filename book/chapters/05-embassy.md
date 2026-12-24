# Chapter 5 · Embassy: Async on a Microcontroller

Chapter 4 ended with a working program and a list of complaints. The edge counter and
the reporting timer each needed a handler, a `static` behind a
`Mutex<RefCell<Option<T>>>`, and a critical section around every access. The main loop
slept, but on waking it had to work out which of several things had happened, and
adding a third activity meant touching all of them. None of this is special to
microcontrollers. It is the problem every program with several things to wait for has,
and on a desktop you would reach for threads or for tokio.

A microcontroller has no operating system to give you threads, and each thread would
need a stack of its own, sized for its worst case, out of a few hundred kilobytes of
RAM. Rust's `async` offers something cheaper. An `async fn` compiles to a state machine
that holds only what must survive across its `.await` points, and an executor runs many
of them on one stack. When none of them can make progress, the executor puts the core
to sleep until an interrupt says that one of them can. Embassy is that executor, plus
the timers, synchronization primitives and drivers built around it.

This chapter shows what is underneath first: what a future is, what polling means, and
what a waker does. Then it puts Embassy on esp-rtos, looks at where its clock comes
from on each chip, and rewrites Chapter 4's program as three tasks. From here on, every
program in the book is async.

**In this chapter you will learn:**

- what `Future`, `poll` and `Waker` are, and how an executor sleeps until an interrupt
  wakes a task
- how Embassy stores tasks in static pools, and why task arguments must be `'static`
- how esp-rtos starts the scheduler and Embassy's time driver, and which hardware
  timers keep time on each chip
- why the S3's timestamps start at 6 ms and the S31's at 0, measured from the boot
- how to wait for a pin, race two futures with `select`, run them together with
  `join`, and cancel a wait by dropping it
- how Embassy compares with tokio, and what the rewrite of Chapter 4 costs and saves

## Futures without an operating system

A `Future` is a value with one method, `poll`. Calling it asks "are you done?", and the
answer is `Poll::Ready(value)` or `Poll::Pending`:

```rust
// core::future::Future, as the standard library defines it.
pub trait Future {
    type Output;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output>;
}
```

A future that answers `Pending` has made a promise. It has taken the `Waker` out of the
`Context` it was given and stored it somewhere, and when it is worth polling again,
someone will call `wake` on that waker. The future does not run by itself, and nothing
polls it in a loop to find out. Something outside it, usually an interrupt handler,
calls the waker, and the executor polls only what was woken.

On a desktop, tokio's reactor calls the wakers when `epoll` or `kqueue` reports
activity. On a microcontroller, Chapter 4's interrupt handlers take its place. Here is
esp-hal's future for a GPIO wait, from `src/gpio/asynch.rs` in esp-hal 1.3.0:

```rust
impl core::future::Future for PinFuture<'_, '_> {
    type Output = ();

    fn poll(self: core::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.pin.pin.waker().register(cx.waker());

        if self.is_done() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}
```

When you create the future, the driver has already told the GPIO block to listen for
the event on that pin and marked the pin as "async" in a bit mask. `poll` stores the
waker in a slot that belongs to the pin, then checks the mask. The other half lives in
esp-hal's GPIO interrupt handler (`src/gpio/interrupt.rs`): for every async pin whose
interrupt fired, it disables that pin's interrupt, clears the pin's bit in the mask,
and calls `wake` on the pin's waker. The next `poll` sees the bit cleared and returns
`Ready`.

This is Chapter 4's pattern, written once inside the driver: a handler, shared state
and atomics, plus a waker that tells the executor which task to look at.

Time works the same way. Here is `Timer`'s `poll` from embassy-time 0.5.2:

```rust
impl Future for Timer {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if self.yielded_once && self.expires_at <= Instant::now() {
            Poll::Ready(())
        } else {
            embassy_time_driver::schedule_wake(self.expires_at.as_ticks(), cx.waker());
            self.yielded_once = true;
            Poll::Pending
        }
    }
}
```

`schedule_wake` hands the deadline and the waker to a *time driver*, which programs a
hardware alarm for the earliest deadline and, when it fires, wakes every waker that is
due. Which hardware that is comes later in this chapter.

### `async fn` is a state machine

You rarely write `poll` yourself. An `async fn` is turned by the compiler into an
anonymous type that implements `Future`. Its fields are the function's arguments and
every local variable that is still alive at some `.await`, and an enum tag that says
which `.await` it is stopped at. Each `poll` resumes from that point and runs until the
next `.await` that returns `Pending`, or until the end.

Two consequences matter here. First, the type's size is known at compile time. There
is no stack per task: while a task waits, it costs exactly its state machine and
nothing else. Second, the state machine may hold references to its own fields, a local
`buffer` and a future that borrows it, so moving it would break those references. That
is why `poll` takes `Pin<&mut Self>`: a polled future must not move. The executor
keeps each task's future at a fixed address, so you will not handle `Pin` yourself.

### The executor's loop

An executor owns some futures and a run queue. Its whole job fits in a few lines:

1. Poll every task in the run queue. Each returns `Ready` (the task is finished) or
   `Pending` (it stored a waker somewhere).
2. If the queue is empty, sleep until an interrupt arrives.
3. An interrupt handler calls a waker, and the waker puts its task back in the run
   queue and tells the executor there is work. Go to 1.

Chapter 4's main loop also woke on every interrupt, but then checked every counter to
find out what had happened; here the waker says which task to poll. Chapter 4's loop
also had a hole, a wake-up lost between the check and the sleep. The executor's step 2
closes it, as the esp-rtos section shows.

## Embassy's executor

Embassy's executor is the crate `embassy-executor`, at version 0.10.0 in this book. You
write tasks as `async fn`s with an attribute:

```rust
#[embassy_executor::task]
async fn blink(mut output: Output<'static>) {
    let mut ticker = Ticker::every(BLINK_PERIOD);
    loop {
        ticker.next().await;
        output.toggle();
    }
}
```

`#[embassy_executor::task]` keeps your function's body and changes what calling it
does. Calling `blink(output)` no longer runs anything. It builds the future and puts it
into storage that the macro created for this function, a `static` named `POOL` inside
the `blink` that the macro writes in place of yours, and gives you a `SpawnToken` for
it. Handing the token to a `Spawner` puts the task into the executor's run queue:

```rust
spawner.spawn(blink(output).expect("blink is spawned once"));
```

### Static pools

The pool is the important part. Each task function gets its own `static`, sized to
hold its future, and by default it holds one instance. `#[embassy_executor::task(
pool_size = 4)]` allows four instances of the same function to run at once. Since
embassy-executor 0.8 there is no other storage: the old `task-arena-size-*` features,
which reserved one arena for all tasks, are gone, and every pool is a static sized at
compile time.

So a task's memory cost is in the ELF before the program runs. `xtensa-esp32s3-elf-nm
-C -S --size-sort`, from the GNU binutils that espup installed (Chapter 2), lists this
chapter's pools; it reads the S31's ELF too, and the pools are the same size on both
chips:

| Task | Pool size, S3 and S31 |
| --- | --- |
| `blink` | 72 bytes |
| `heartbeat` | 72 bytes |
| `main` (as `__main::__embassy_main`) | 72 bytes |
| `button` | 104 bytes |

`button` holds a GPIO future and a timer at once, as you will see, so its state is
larger. Each pool also holds the executor's bookkeeping for the task, so even an almost
stateless task costs a few dozen bytes; a thread would need a stack of kilobytes.

### `SpawnToken` and `SpawnError`

When a pool is full, the task function cannot build another future, and in
embassy-executor 0.10 it says so right away: calling the task function returns
`Result<SpawnToken<_>, SpawnError>`, and `SpawnError::Busy` means the pool is full.
`Spawner::spawn` takes the token and returns nothing. `SpawnError` implements `Display`
and `core::error::Error`, so `?` works on it.

This book spawns its fixed set of tasks with `expect` and a message that says why it
cannot fail: each task is spawned once into a pool of one. A program that spawns on
demand, say a task per connection, should handle `Busy` instead. And never drop a
`SpawnToken` unspawned: its `Drop` panics, because the token holds a pool slot.

> [!NOTE]
> **Changed in esp-hal 1.x:** Code for embassy-executor 0.9 and earlier writes
> `spawner.spawn(task(...)).unwrap()`: there the task function returned the token
> directly, and `spawn` returned the `Result`. Code from before 0.8 also enables a
> `task-arena-size-*` feature. Appendix C lists both.

### Why task arguments must be `'static`

A spawned task outlives the function that spawned it: `spawn` returns at once, and the
task runs for as long as it likes. A borrow of the spawner's local variable would
dangle, so the macro refuses non-`'static` arguments: "Arguments for tasks must live
forever. Try using the `'static` lifetime." That leaves three kinds:

- **Owned values.** Moving a driver such as `Output<'static>` into the task is the
  normal way to give a task its hardware; the `'static` says it borrows its pin from
  no one.
- **References to statics**, such as a `&'static str`.
- **Values created at run time and made `'static` on purpose**, with the crate
  `static_cell`. A `StaticCell<T>` is an empty `static` slot; `init` moves a value in
  once and returns `&'static mut T`:

```rust
use static_cell::StaticCell;

// Illustrative: a buffer that a task fills, created once at start-up.
static BUFFER: StaticCell<[u8; 256]> = StaticCell::new();

let buffer: &'static mut [u8; 256] = BUFFER.init([0; 256]);
spawner.spawn(recorder(buffer).expect("recorder is spawned once"));
```

A second `init` panics, so the `&'static mut` stays unique. Chapter 6 uses
`StaticCell` for an I²C bus that two tasks share, and Chapter 8 shows where such
statics live.

Tasks do *not* need to be `Send`: a thread-mode executor runs its tasks on one core,
one at a time. tokio's `spawn` requires `Send` because a task may move between worker
threads. (Embassy's `SendSpawner`, for spawning from another executor, does; Chapter
22 needs it.)

### Cooperative, not preemptive

The executor cannot take the core away from a task. A task runs from one `.await` to
the next, and if it busy-waits 300 ms in Chapter 3's `Delay`, every other task waits
300 ms (Exercise 1). So wait with `.await`, never by spinning, and let long
computations yield with `embassy_futures::yield_now().await`. Chapter 7 finds a task
that hogs the core with the emulator's profiler.

## esp-rtos: the scheduler under the executor

An executor needs three things from the platform: a way to sleep until an interrupt, a
way for a waker to say "there is work", and a time driver for `Timer`. On these chips,
all three come from esp-rtos 0.5.0, a small real-time operating system for esp-hal. It
schedules threads with their own stacks, which esp-radio needs for Wi-Fi (Chapter 18),
and with its `embassy` feature it hosts Embassy's executors and provides Embassy's time
driver.

esp-rtos needs one peripheral from you, handed over once after `esp_hal::init`: a
hardware timer for its time driver. It switches between threads in an interrupt that
esp-hal keeps for itself: on the S3 one of the Xtensa core's own software interrupts
(`Software0`), with `FROM_CPU_INTR0` and `FROM_CPU_INTR1` kept for requests from the
other core, and on the S31 the core's machine software interrupt, the CLINT's:

```rust
let timg0 = TimerGroup::new(peripherals.TIMG0);
esp_rtos::start(timg0.timer0);
```

The timer may be any timer that esp-hal offers for it (esp-rtos's `TimerSource`): a
timer of a timer group, as here, or a SYSTIMER alarm. The first argument decides which
hardware raises the alarms that wake your tasks, which mattered on the emulated S3
until recently, as the next section shows.

### What `#[esp_rtos::main]` writes for you

A program with Embassy starts from an `async fn main` with the attribute
`#[esp_rtos::main]`:

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    // ...
}
```

The macro (in esp-hal-procmacros 0.24.0) turns your function into a task and writes the
real entry point around it. Trimmed of attributes, the expansion has this shape:

```rust
#[embassy_executor::task()]
async fn __embassy_main(spawner: Spawner) {
    // your function's body
}

#[esp_hal::main]
fn main() -> ! {
    let mut executor = esp_rtos::embassy::Executor::new();
    let executor = unsafe { __make_static(&mut executor) };
    executor.run(|spawner| {
        spawner.spawn(__embassy_main(spawner).unwrap());
    })
}
```

So your `main` is a task like the others: the 72-byte `__main::__embassy_main::POOL`
in the table above. (The macro puts the whole expansion in a hidden module, `__main`,
which the sketch leaves out.) It takes exactly one argument, the `Spawner`, and it
cannot return a `Result`: task futures must resolve to `()` or `!`, so errors in `main`
are handled inside it. The executor lives on the stack of the real `main`, which never
returns, so it lives as long as a static, which `__make_static` asserts. Your body, and
its call of `esp_rtos::start`, run inside the executor; esp-rtos makes the code that
calls `start` its main thread, and the executor stays on it.

### Sleeping, and waking

`Executor::run` in esp-rtos is the loop from the previous section:

```rust
// esp-rtos 0.5.0, src/embassy/mod.rs, trimmed.
loop {
    hooks.before_poll();
    unsafe { executor.poll() };
    hooks.on_idle();
    // Wait for work to become available.
    flags.wait();
}
```

`executor.poll()` polls every task in the run queue. `flags.wait()` puts the main
thread to sleep until a waker has signaled it; a waker calls Embassy's *pender*, which
esp-rtos implements by setting that flag. Chapter 4 promised that this closes the
lost-wake-up hole: the flag is checked and the thread suspended while esp-rtos holds its
scheduler's lock, and a signal that arrives before the thread is suspended is
remembered rather than lost.

With the main thread asleep and nothing else to run, esp-rtos runs its idle hook. In
esp-rtos 0.5.0 that is one line in a loop, `esp_hal::interrupt::wait_for_interrupt()`,
which executes `waiti 0` on the S3 and `wfi` on the S31, the same idle instructions
Chapter 4 used by hand. The core stops until an interrupt arrives. The interrupt
handler wakes a waker, the waker sets the flag, esp-rtos switches back to the main
thread with a software interrupt, and the executor polls the woken task.

You can see this in the emulator. With `--profile`, esp32sim counts the instructions
executed at each program counter, and keeps stepping a core that waits, so a sleeping
core shows up as a hot idle instruction. For this chapter's program over its 3.25
seconds, 99.79% of the S3's count is at `idle_hook+0x6`, the `waiti`, and 99.86% of the
S31's at `idle_hook+0x22`, the instruction after its `wfi`, where a core waiting in
`wfi` sits.

> [!NOTE]
> **Changed in esp-hal 1.x:** Older code uses the crate `esp-hal-embassy`, with
> `#[esp_hal_embassy::main]` and `esp_hal_embassy::init(timg0.timer0)`. It was merged
> into esp-rtos (esp-rtos 0.1.0). In esp-rtos 0.4, `start` took the `FROM_CPU_INTR0`
> peripheral as well; since 0.5 (with esp-hal 1.3) it takes only the timer, and esp-hal
> keeps the interrupts it needs. esp-rtos also says not to enable any `arch-*` feature
> of embassy-executor (`platform-*` since embassy-executor 0.10): esp-rtos provides the
> executor. Appendix C has the full mapping.

### Core 1 stays idle

The S3 and the S31 both have two cores, and everything in this chapter runs on core 0.
`esp_rtos::start` runs the scheduler on the core that calls it; starting the second
core is a separate call (`start_second_core`) that this chapter does not make. The
emulator's report shows it: core 1 executes no instructions at all, on either chip,
as in Chapter 1. Core 1 stays idle until Chapter 22, which gives it an executor of its
own.

## Time: `Timer`, `Ticker`, `Instant` and `Duration`

embassy-time gives you four types:

- `Instant`, a point in time: `Instant::now()`, and `as_millis()` or `as_micros()` for
  the time since the clock's zero.
- `Duration`, a span of time. `Duration::from_millis(250)` and `from_secs` are `const
  fn`, so durations can be constants, as in this chapter's program.
- `Timer`, a future that completes at a point in time: `Timer::after(duration)`,
  `Timer::after_millis(20)`, `Timer::at(instant)`.
- `Ticker`, a stream of ticks at a fixed period: `Ticker::every(duration)`, then
  `ticker.next().await` in a loop.

Both clocks count in ticks, and esp-rtos enables embassy-time-driver's feature
`tick-hz-1_000_000`, so a tick is one microsecond.

Why `Ticker` and not a loop of `Timer::after`? A loop that does some work and then waits
250 ms runs every 250 ms *plus* the time the work took, and the error accumulates. A
`Ticker` keeps a deadline that it advances by exactly one period each tick, so the
ticks stay on a fixed grid however long the work takes. If a task falls behind by more
than a period, `next()` returns at once for each missed tick until it has caught up.
`Ticker::next` is also cancel-safe, as its documentation says: dropping the future it
returns loses no tick.

Two more helpers are worth knowing: `with_timeout(duration, future)` runs a future
with a time limit and returns `Err(TimeoutError)` if the time runs out first, and
`with_deadline` does the same with an `Instant`.

### Which hardware keeps the time

There are two jobs here, and on these chips two different timers do them.

**Reading the clock.** esp-rtos's time driver answers `now()` with esp-hal's
`Instant::now()`, in microseconds. On both chips, esp-hal 1.3.0 reads that from the
SYSTIMER, a counter that runs at 16 MHz, and converts its count to microseconds.
It is the same clock as `esp_hal::time::Instant`, which Chapter 1 used.

**Waking up.** The alarms that wake tasks come from the timer you passed to
`esp_rtos::start`: in this chapter, timer 0 of timer group 0. Each time the earliest
deadline changes, esp-rtos programs that timer to fire at it. When the interrupt
arrives, esp-rtos compares the deadline with the SYSTIMER's time, wakes the tasks that
are due, and programs the next deadline.

So the clock and the alarm are different counters. That does not matter on a board,
where both count real time. In an emulator, it matters whether both models count at
the right rate, and for a while one did not.

> [!NOTE]
> **Emulator:** before esp32sim's pull request #480, its S3 timer-group model counted
> the 80 MHz APB clock whatever clock the timer selected, while esp-hal selects
> the 40 MHz crystal clock for the S3's timer groups. An alarm set for 250 ms fired
> after 125 ms. Programs still printed the right times: esp-rtos checks every alarm
> against the SYSTIMER, so it found each one early and programmed the timer again for
> what remained, which again fired at half of it. Only the interrupt count gave it
> away, 329 in three seconds of this program on the S3 against 95 on the S31. Chapter 7
> shows how such a count points to a limit, and Chapter 26 how the report went
> upstream. The fix came with revision `09d66784`, first released in 0.5.0, where the
> chips take 95 and 97.

> [!NOTE]
> **S31:** esp32sim counts the S31's timer-group timers since its pull request #392.
> Before that, the timer passed to `esp_rtos::start` never fired on the emulated S31,
> and no `Timer` ever completed.

### Where the clock starts

Chapter 1 noticed that about 6 ms of the S3's run had passed before its program
started counting, and promised an explanation. Here it is, measured on this chapter's
program, whose first line prints `Instant::now()` right after starting esp-rtos:

```text
ch05_tasks: on the esp32s3, the clock reads 6 ms
ch05_tasks: on the esp32s31, the clock reads 0 ms
```

Where does each clock start, and what happens before? esp32sim's `--break PC` halts a
run at an address and reports the emulated time. Stopping at the application's entry
point (from `xtensa-esp32s3-elf-readelf -h`) and at `main` (from
`xtensa-esp32s3-elf-nm`), and following the SYSTIMER through esp-hal's source, gives
this:

| Moment | S3 | S31 |
| --- | --- | --- |
| Application entry, after the ROM and the bootloader | 4.02 ms | 3.58 ms |
| `main` starts | 4.05 ms | 3.60 ms |
| Where `Instant` counts from | power-on | the start of `esp_hal::init` |
| `Instant::now()` after `esp_hal::init` | about 6.4 ms | under 1 ms |

The two chips differ in three ways.

**Where the count starts.** On the S3, the SYSTIMER runs from power-on, as on silicon:
the ROM leaves it running, and esp-hal 1.3.0 does not restart it, so `Instant` counts
from power-on. (esp32sim models it that way since pull request #281.) On the S31, the
ROM leaves the SYSTIMER's clocks gated. The first thing `esp_hal::init` does on the S31
is the chip's `pre_init`, which enables the SYSTIMER's clock, pulses its reset and
starts it, so `Instant` counts from that moment, about 3.6 ms after power-on. Every
timestamp the S31 prints is therefore about 3.6 ms behind emulated time: the press that
the script makes at 0.300 s prints as 296 ms on the S31 and 300 ms on the S3.

**How long the boot took.** The mask ROM and the second-stage bootloader ran for
4.02 ms on the S3 and 3.58 ms on the S31 before the application's first instruction.
That includes checking the image's hash, so a larger image boots a little later:
Chapter 1's smaller `ch01_hello` reaches `main` at 3.66 ms on the S3.

**How long `esp_hal::init` took.** On the S3 it took about 2.4 ms, and nearly all of
it is waiting. With `--trace-fn 'ets_delay_us$'`, esp32sim logs every call of the
ROM's delay function: eighteen calls during `init`, ten of them of 1 µs, adding up to
2.43 ms. The longest, 1.87 ms, and one of 0.12 ms come from calibrating the RTC's slow
and fast clocks against the crystal while esp-hal sets up the clocks; another 0.30 ms
is spent while it configures the slow clock. On the S31, `init` took about half a
millisecond in a test program.

That also explains Trial T1's program (`code/firmware/trials/t1-embassy`), whose
`Ticker` tasks printed ticks at 100, 200, 300 ms on the S31 and at 106, 206, 306 ms on
the S3. Both started their tickers right after `init`; the S3's numbers include the
boot and its slower `init`, the S31's do not. The printed 6 ms are emulated time, not
what a real chip spends there.

On a board, the mechanism is the same: the S3's SYSTIMER counts from power-on on
silicon too, and the S31's `pre_init` restarts it. The durations are not. esp32sim runs
the ROM and the bootloader at a fixed instruction rate, while a real chip waits for its
flash, crystal and clock calibration, so a board shows a different offset: the
Freenove ESP32-S3 printed its first line at 125 ms where esp32sim prints 6 ms
(Appendix I).

> [!NOTE]
> **S31:** Because the S31's SYSTIMER is gated until `esp_hal::init`, reading the clock
> before `init` does not work there: esp-hal reads the counter in a loop that waits for
> a "value valid" flag, and a stopped counter never sets it. On the S3 the same read
> returns, but in raw 16 MHz ticks rather than microseconds, because esp-hal sets up the
> conversion in `init`. Exercise 5 shows both.

## Waiting for pins, racing and canceling

esp-hal 1.3.0 gives `Input` (and `Flex`) async methods that wait for a pin:

- `wait_for_low()` and `wait_for_high()`, which wait for a level;
- `wait_for_falling_edge()`, `wait_for_rising_edge()` and `wait_for_any_edge()`,
  which wait for a change;
- `wait_for(event)`, the general form, with a `gpio::Event`.

Each is the `PinFuture` from the beginning of the chapter. No handler of yours is
involved: `esp_hal::init` binds esp-hal's own GPIO handler, unless you have bound one,
and that handler wakes the waiting pins.

> [!NOTE]
> **S31:** GPIO waits work on the emulated S31 since esp32sim's pull request #396.
> Before it, the S31's pin model dropped the register write with which esp-hal's
> `listen` arms a pin's interrupt, so an async GPIO wait slept forever.

### Levels, not edges

Chapter 4 counted falling edges. This chapter waits for *levels*, because each wait
arms the pin's interrupt when it starts and disarms it when it ends. An edge that
happens while no wait is active, say while the task prints, is recorded nowhere, and a
later `wait_for_falling_edge` waits for the *next* edge. A level wait cannot miss that
way: if the pin is already low, `wait_for_low()` completes at once.

### `select`: whichever comes first

The crate `embassy-futures` has the combinators. `select(a, b)` polls two futures and
completes as soon as one of them does, with `Either::First(output)` or
`Either::Second(output)`; `select3` to `select6`, `select_array` and `select_slice` take
more. Debouncing is a race: after the pin goes low, either it goes high again within
20 ms (a bounce) or the 20 ms pass first (a press). Here is the button task:

```rust
#[embassy_executor::task]
async fn button(mut input: Input<'static>) {
    loop {
        input.wait_for_low().await;
        let start = Instant::now();
        // Pressed, or bouncing? A press is still low when the debounce time is up.
        match select(input.wait_for_high(), Timer::after(DEBOUNCE)).await {
            Either::First(()) => {
                println!("button: bounce at {} ms, ignored", start.as_millis());
                continue;
            }
            Either::Second(()) => {}
        }
        let presses = PRESSES.fetch_add(1, Ordering::Relaxed) + 1;
        println!("button: press {presses} at {} ms", start.as_millis());
        input.wait_for_high().await;
    }
}
```

Read it as the button's life: wait until it is low, note the time, then race "it went
high" against "20 ms passed". A bounce goes back to the top. A press is counted and
printed, and the task waits for the release, so a long press counts once. Chapter 4
needed a handler, a timestamp in a `static` and checks in the main loop for this (its
Exercise 4); here the state lives in the task's state machine, which, while `select`
waits, holds both the `PinFuture` and the `Timer`.

### Cancellation is dropping

When `select` returns, it drops the future that lost. That is how you cancel anything
in async Rust: there is no `cancel` method, only `Drop`. A dropped `Timer` has
nothing to clean up: it never completes, and if the time driver still wakes the task
at the old deadline, the task is polled once, finds nothing ready, and waits again. A
dropped `PinFuture` runs its `Drop`, which switches off the pin's interrupt and clears
its async bit, so the GPIO handler will not wake anyone for it.

Ask of every future you race whether dropping it can lose something; esp-hal
documents it per method. Its GPIO waits are "not cancellation-safe": an event after
the drop is ignored by the next wait. With level waits that is harmless: if the button
was released after the timer won, the next `wait_for_high()` returns at once, where an
edge wait could wait forever. Drivers that move data, such as I²C, SPI and UART, need
the same question, starting with I²C in Chapter 9. `with_timeout` is `select` with a
timer, packaged; Exercise 2 debounces with it.

### `join`: all of them

`join(a, b)` polls both futures until *both* are done and returns both outputs;
`join3` to `join5` and `join_array` take more. Use it when a task needs several things
to finish, in any order, such as a reading and a minimum interval:

```rust
use embassy_futures::join::join;

// Illustrative: `sensor` stands for an async driver like those of Chapter 9.
let (reading, ()) = join(sensor.read(), Timer::after_millis(100)).await;
```

Neither `select` nor `join` creates a task. Both futures run inside the task that awaits
them, in its state machine, on its pool's memory. Chapter 6 uses `join` to run a
producer and a consumer inside one task.

## Embassy and tokio

If you know tokio, most of Embassy will feel familiar: `async fn`, `.await`, `select`,
`join`, timers, and channels (Chapter 6). The differences come from having no
operating system and no heap.

| Question | tokio | Embassy on esp-rtos |
| --- | --- | --- |
| Where a task lives | on the heap, one allocation per `spawn` | in a static pool per task function, sized at compile time |
| How many tasks | as many as memory allows | `pool_size` per function; then `SpawnError::Busy` |
| What wakes a task | a reactor thread, from `epoll` or `kqueue` | interrupt handlers inside drivers and the time driver |
| Where time comes from | the operating system's clock | the SYSTIMER for `now()`, a hardware alarm for deadlines |
| Threads | a pool of worker threads; tasks must be `Send` | one executor per thread or core; tasks need not be `Send` |
| Blocking code | `spawn_blocking` moves it to another thread | nowhere to move it: it stalls the executor |

The last row bites. On tokio, a blocking call is a performance bug; here it stops every
other task. Embassy's answer to "this must not be delayed" is more executors: an
`InterruptExecutor` runs its tasks from an interrupt handler at a higher priority, and
esp-rtos can run an executor on each core. Both wait until Chapter 22.

## Putting it together: `ch05_tasks`

`ch05_tasks` is Chapter 4's edge counter rewritten as three tasks on one core, plus a
blinking output that Chapter 4 did not have. *blink* toggles an output every 250 ms
from a `Ticker`. *button* waits for presses on GPIO 7, debounces them, and counts them.
*heartbeat* reports the time and the count every 500 ms. The main task starts the
others, waits 3.25 seconds and prints a done line.

The program is in `code/firmware/ch05-embassy/src/bin/ch05_tasks.rs`. The crate depends
on Chapter 1's set plus four crates from the workspace: `esp-rtos` (with its `embassy`
feature), `embassy-executor`, `embassy-time` and `embassy-futures`. The chip features
`s3` and `s31` forward to esp-rtos as well as to esp-hal.

### The board

The program runs on both chips, on esp32sim's boards from Chapter 3: `atech14` for the
S3 and `mosaico` for the S31. The button is on GPIO 7 on both, as in Chapter 4: the
ESP-Mosaico's AI key, and a free pin on the `atech14`. The output is GPIO 21 on the S3,
Chapter 3's indicator, and GPIO 8 on the S31, the Mosaico's vibration motor. As in
Chapter 3, the pins are chosen in one place, by a `From<Peripherals>` implementation
that takes what the program needs out of `Peripherals`:

```rust
/// What this program takes from the chip.
struct Board {
    /// A push button from GPIO 7 to ground, as in Chapter 4. On the ESP-Mosaico
    /// (S31) it is the AI key; on the S3 the `atech14` leaves GPIO 7 free.
    button: AnyPin<'static>,
    /// The output to blink: GPIO 21, a free pin on the `atech14` (S3), or GPIO 8,
    /// the ESP-Mosaico's vibration motor (S31).
    blink: AnyPin<'static>,
    /// The timer group whose first timer drives esp-rtos and Embassy's time.
    timg0: TIMG0<'static>,
}

impl From<Peripherals> for Board {
    fn from(peripherals: Peripherals) -> Self {
        Self {
            button: peripherals.GPIO7.into(),
            #[cfg(feature = "s3")]
            blink: peripherals.GPIO21.into(),
            #[cfg(feature = "s31")]
            blink: peripherals.GPIO8.into(),
            timg0: peripherals.TIMG0,
        }
    }
}
```

### What the tasks share

```rust
/// How often the blink task toggles its output.
const BLINK_PERIOD: Duration = Duration::from_millis(250);
/// How often the heartbeat reports.
const HEARTBEAT_PERIOD: Duration = Duration::from_millis(500);
/// A press is a low level that lasts this long; a shorter one is a bounce.
const DEBOUNCE: Duration = Duration::from_millis(20);
/// How long the main task lets the others run before it reports and stops: six
/// heartbeats, and a quarter of a second more.
const RUN_TIME: Duration = Duration::from_millis(3_250);

/// Presses the button task has counted, for the others to read.
static PRESSES: AtomicU32 = AtomicU32::new(0);
```

The only shared state left is the press count, written by one task and read by two:
an `AtomicU32`, with `Relaxed` ordering because it publishes no other data (Chapter 4).

### The tasks

`blink` you have seen: a `Ticker` and a toggle. Its `Output` was created in `main` and
moved in, so the task owns the pin. `button` is the debouncer from the previous
section. `heartbeat` reads the clock and the counter at every tick:

```rust
#[embassy_executor::task]
async fn heartbeat() {
    let mut ticker = Ticker::every(HEARTBEAT_PERIOD);
    loop {
        ticker.next().await;
        println!(
            "heartbeat: {} ms, {} presses",
            Instant::now().as_millis(),
            PRESSES.load(Ordering::Relaxed)
        );
    }
}
```

### The main task

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let board = Board::from(peripherals);
    let timg0 = TimerGroup::new(board.timg0);
    esp_rtos::start(timg0.timer0);
    println!(
        "ch05_tasks: on the {}, the clock reads {} ms",
        esp_hal::chip!(),
        Instant::now().as_millis()
    );

    let input = Input::new(board.button, InputConfig::default().with_pull(Pull::Up));
    let output = Output::new(board.blink, Level::Low, OutputConfig::default());

    // A task's pool holds one instance unless `pool_size` says otherwise: a
    // second call of the same task function would return `SpawnError::Busy`.
    spawner.spawn(blink(output).expect("blink is spawned once"));
    spawner.spawn(button(input).expect("button is spawned once"));
    spawner.spawn(heartbeat().expect("heartbeat is spawned once"));

    Timer::after(RUN_TIME).await;
    println!(
        "ch05_tasks: {} presses at {} ms",
        PRESSES.load(Ordering::Relaxed),
        Instant::now().as_millis()
    );
    // Last, and on a line of its own: `--exit-on` stops the run at these words.
    println!("ch05_tasks: done");
}
```

`main` starts esp-rtos, creates the two drivers (the input with its pull-up, so an
open button reads high) and moves each into its task. The `spawn` calls only queue the
tasks; none runs until `main` reaches `Timer::after(RUN_TIME).await` and returns
`Pending`. After the done line the other tasks keep running; the emulated run ends
because of `--exit-on`, and a board keeps blinking and counting.

### Running it

The button presses come from a script, the same presses as Chapter 4's:

```text
# Presses of a button wired from GPIO 7 to ground: the same presses as Chapter 4's
# script. Times are seconds of emulated time since power-on; `press PIN MS` pulls the
# pin low for MS milliseconds. On the ESP-Mosaico, GPIO 7 is the AI key.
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

From the root of the book's repository:

```sh
tools/fw.py s3 run -p ch05-embassy --bin ch05_tasks -- --board atech14 \
    --script code/firmware/ch05-embassy/scripts/presses.txt \
    --exit-on "ch05_tasks: done" --max-seconds 5
```

For the S31, replace `s3` with `s31` and `atech14` with `mosaico`. Here is what the S3
printed (emulated, esp32sim 0.5.0, the S3 image built with `esp-1.100`, as every run in
this chapter):

```text
ch05_tasks: on the esp32s3, the clock reads 6 ms
button: press 1 at 300 ms
heartbeat: 506 ms, 1 presses
button: press 2 at 800 ms
heartbeat: 1006 ms, 2 presses
button: press 3 at 1200 ms
heartbeat: 1506 ms, 3 presses
button: bounce at 1700 ms, ignored
button: bounce at 1702 ms, ignored
button: press 4 at 1704 ms
heartbeat: 2006 ms, 4 presses
button: press 5 at 2300 ms
heartbeat: 2506 ms, 5 presses
heartbeat: 3006 ms, 5 presses
ch05_tasks: 5 presses at 3256 ms
ch05_tasks: done
```

The clean presses count once each. The bouncing press at 1.7 s, three edges in
Chapter 4, is two bounces and one press here: the low levels at 1.700 and 1.702 s
lasted a millisecond, the one at 1.704 s lasted. The heartbeats keep the grid that
started at 6 ms.

The S31's run:

```text
ch05_tasks: on the esp32s31, the clock reads 0 ms
button: press 1 at 296 ms
heartbeat: 500 ms, 1 presses
button: press 2 at 796 ms
heartbeat: 1000 ms, 2 presses
button: press 3 at 1196 ms
heartbeat: 1500 ms, 3 presses
button: bounce at 1696 ms, ignored
button: bounce at 1698 ms, ignored
button: press 4 at 1700 ms
heartbeat: 2000 ms, 4 presses
button: press 5 at 2296 ms
heartbeat: 2500 ms, 5 presses
heartbeat: 3000 ms, 5 presses
ch05_tasks: 5 presses at 3250 ms
ch05_tasks: done
```

The same events, in the same order, with every press 4 ms earlier and every tick 6 ms
earlier: the S31's clock started about 3.6 ms after power-on, so the script's presses
read 3.6 ms early (and `as_millis` rounds down), and its tasks started their tickers
at 0 ms instead of 6 ms.

The blink is not in the console. On the S31, the board report at the end of the run
says `motor on, 7 starts, 1500 ms on`: six 250 ms runs, and a seventh just begun. On
the S3, record the pins with `--vcd ch05.vcd` and open the file in a waveform viewer
such as GTKWave: GPIO 21 changes at 256.4 ms, 506.4 ms, and every 250 ms after.

Each chip's console is the program's golden file, and `tools/run_examples.py --only
ch05` checks a fresh run against it (Chapter 10 explains golden files).

### Against Chapter 4: code, RAM and power

**Code.** Both programs are about a hundred lines without comments. Chapter 4's has
four statics, two of them drivers behind `Mutex<RefCell<Option<_>>>`, and five critical
sections. This one has one atomic, no critical section and no handler of its own, and
it also debounces and blinks. Each activity is a function that owns its driver; another
one is a function and a `spawn` (Exercise 4).

**Memory.** Embassy is not free. The image sizes from `espflash save-image`, and the
RAM sections from `xtensa-esp32s3-elf-size -A`:

| | Chapter 4, S3 | Chapter 5, S3 | Chapter 4, S31 | Chapter 5, S31 |
| --- | --- | --- | --- | --- |
| Application image | 97,600 B | 104,848 B | 58,480 B | 75,664 B |
| Code in RAM (`.rwtext`, `.trap`) | 7,996 B | 10,760 B | 9,916 B | 13,808 B |
| Data (`.data`, `.bss`) | 2,468 B | 7,292 B | 2,392 B | 7,392 B |

Most of the data is esp-rtos's: the stacks its scheduler switches on, 3,072 bytes, and
the scheduler itself, 1,408 bytes on the S3 and 1,584 on the S31, plus the task pools,
320 bytes on both. The code in RAM grows by about 2.7 KiB on the S3 and 3.8 KiB on the
S31: esp-rtos keeps its interrupt and thread-switching code in RAM, where it runs
without waiting for flash. These numbers are the statics only; Chapter 8 looks at the
stack.

**Power.** esp32sim does not model current. It can measure what costs power, a core
that executes instead of sleeping. Each program ran for exactly 3 s and for 0.1 s (past
the boot); the difference is what it executed in between:

| | Chapter 4 | Chapter 5 |
| --- | --- | --- |
| S3 instructions, 0.1 s to 3.0 s | 15,866 | 118,525 |
| S3 interrupts, first 3 s | 12 | 95 |
| S31 interrupts, first 3 s | 12 | 97 |

118,525 instructions in 696 million cycles is about one cycle in 5,900, where
Chapter 1's `Delay` loop executed in every cycle. The S31's profile agrees: 99.86% of
the run, boot included, at the idle hook. Chapter 5's program executes more than
Chapter 4's because it does more (it blinks, and waits for releases too) and the
executor has its own cost. Before esp32sim's fix for the S3's timer groups (the note
under "Which hardware keeps the time"), the S3's alarms fired early and its numbers
were 345,167 instructions and 329 interrupts. What a sleeping core draws can only be
measured on a board.

> [!NOTE]
> **Emulator:** on the S31, the report's instruction count includes the cycles the core
> spends waiting in `wfi`: esp32sim's RISC-V core adds idle cycles to its instruction
> counter when it skips ahead, so `insns` equals the cycle count, 960,000,000 for
> 3.000 s at 320 MHz, whether the core sleeps or not. Do not read it as a busy core.
> To see whether an S31 program sleeps, use `--profile` and look for the idle hook, as
> in the previous section, or the run's wall time.

### The shape the Lab Monitor keeps

Every later program has this shape, the Lab Monitor most of all: one task per
activity, each owning its hardware and waiting for its own events. What `ch05_tasks`
cannot do is pass data between tasks beyond one counter; Chapter 6 adds channels for
that.

## On a board

Flash `ch05_tasks` to an S3 board as Chapter 1 showed, with a push button from GPIO 7
to ground and, if you like, an LED with a resistor on GPIO 21. On the ESP-Mosaico, the
S31 program uses the AI key and the vibration motor as they are. Then compare with the
emulator:

- **Timestamps.** The heartbeats still come every 500 ms, because both the clock and
  the alarms count real time. The first line will differ: the S3's real boot takes a
  different time than the emulated one, so its offset will not be 6 ms (the note
  below has the board's figure).
- **Bounces.** A real button bounces in its own way. Watch the bounce lines: a worn
  contact may bounce for longer than 20 ms, and then a bounce counts as a press. Raise
  `DEBOUNCE` until it does not.
- **Sleeping.** Measure the board's supply current while it runs `ch05_tasks`, and
  again with Chapter 3's busy loop. The difference is what the idle hook saves. Note
  that on the RISC-V chips, esp-hal's `wait_for_interrupt` returns at once while a
  debugger is attached (unless the CPU's wait mode is forced on), so with a probe
  connected to the S31, the core spins instead of sleeping.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), the first line
> of `ch05_tasks` read "the clock reads 125 ms", against 6 ms in esp32sim: the real boot
> takes that long, mostly the ROM and the bootloader reading the image from flash. The
> heartbeats then came every 500 ms, at 626, 1126 and so on. No button was wired, so
> they counted 0 presses. The supply current has not been measured.

## Common pitfalls

- **Blocking in a task.** `Delay`, a busy loop or a long computation in a task stops
  every task on the executor. In Exercise 1, a 300 ms `Delay` after each press makes the
  heartbeats of the S3 come at 620, 1,120, 1,520, 2,024 and 2,620 ms instead of every
  500 ms. Await instead, and yield in long computations.
- **Spawning a task twice.** With the default pool of one, the second call of the task
  function returns `SpawnError::Busy`, and the `expect` panics. Give the task
  `pool_size = N` if you want N of them.
- **Borrowing locals in a task.** Task arguments must be `'static`. Move owned values
  in, or use statics and `StaticCell`.
- **Waiting for an edge that already happened.** An edge wait that starts after the
  edge waits for the next one. Wait for a level, or keep the wait running.
- **Racing something that is not cancel-safe.** The loser of a `select` is dropped.
  Check the driver's documentation before you race a transfer.
- **Reading the clock before `esp_hal::init`.** It hangs on the S31 and gives raw ticks
  on the S3 (Exercise 5).
- **Comparing timestamps across chips.** The S3's `Instant` counts from power-on, the
  S31's from `esp_hal::init`. For times that mean the same on both, measure from your
  own start, as Chapter 6's programs do.
- **Trusting an interrupt count from an older esp32sim.** Before its pull request #480,
  the emulated S3's timer-group alarms fired early: the times were right, the interrupt
  count was not. With an esp32sim release before 0.5.0, count interrupts with a
  SYSTIMER alarm.

## Summary

- A `Future` is polled; `Pending` means it stored the `Waker` from its `Context`, and
  someone, usually an interrupt handler, will call it. An `async fn` is a state machine
  of known size whose fields are what lives across its `.await`s.
- An executor polls woken tasks and sleeps when none are. esp-rtos's thread-mode
  executor sleeps on a flag under its scheduler's lock, which closes Chapter 4's
  lost-wake-up hole, and its idle hook executes `waiti` on the S3 and `wfi` on the S31.
- `#[embassy_executor::task]` gives each task function a static pool; `pool_size` sets
  how many instances can run. In embassy-executor 0.10 the task function returns
  `Result<SpawnToken, SpawnError>`, and `spawn` takes the token. Task arguments must be
  `'static`, but need not be `Send`.
- `#[esp_rtos::main]` makes your `async fn main(spawner: Spawner)` the first task of an
  executor on the main thread; it cannot return a `Result`. `esp_rtos::start` takes a
  timer.
- `Instant::now()` reads the SYSTIMER; the alarms come from the timer given to `start`.
  A tick is a microsecond. `Ticker` keeps a fixed grid; `with_timeout` limits a wait.
- The S3's clock counts from power-on, the S31's from `esp_hal::init`. That, plus the
  S3's 2.4 ms of clock calibration in `init`, is why the S3's first timestamp is 6 ms
  and the S31's 0.
- esp-hal's `Input` has `wait_for_low`, `wait_for_high` and edge waits. `select` races
  futures and drops the loser; `join` waits for all. Canceling is dropping, and the
  GPIO waits are not cancel-safe, which level waits make harmless.
- Rewritten with Embassy, Chapter 4's program needs one atomic and no critical section,
  costs a few kilobytes of flash and RAM, and still sleeps nearly all the time.
  Core 1 stays idle until Chapter 22.

## Exercises

1. **Starve the heartbeat.** In `button`, after the press is printed, add
   `esp_hal::delay::Delay::new().delay_millis(300);` and run the program on the S3.
   Before you run it, predict when each heartbeat will print, and whether the
   heartbeats after a late one are late too. Then replace the `Delay` with
   `Timer::after_millis(300).await` and run it again.
   *Hint:* the heartbeat's `Ticker` keeps its grid at 506, 1,006, 1,506 ms and so on,
   but its task can only run when `button` reaches an `.await`. A press at 300 ms is
   counted at 320 ms, after the debounce.

2. **`with_timeout` instead of `select`.** Rewrite the debounce in `button` with
   `embassy_time::with_timeout`, without `select` and `Either`, and check that both
   goldens still pass with `python3 tools/run_examples.py --only ch05`.
   *Hint:* `with_timeout(DEBOUNCE, input.wait_for_high()).await` returns `Ok(())` when
   the button went high in time, which is a bounce, and `Err(TimeoutError)` when it
   stayed low, which is a press.

3. **Wake from the SYSTIMER.** Give `Board` a field `systimer: SYSTIMER<'static>` and
   start esp-rtos with an alarm of the system timer instead of TIMG0:
   `esp_rtos::start(SystemTimer::new(board.systimer).alarm0)`. Run the S3 program for
   exactly three seconds (`--max-seconds 3`, without `--exit-on`) before and after the
   change, and compare the interrupts and instructions in the `stop:` line of the
   report.
   *Hint:* `SystemTimer` is in `esp_hal::timer::systimer`. Before the change the S3
   takes 95 interrupts in three seconds, and about as many after it, since both timers
   keep time; read the per-line counts below the `stop:` line to see the source move
   from TIMG0 to the SYSTIMER.

4. **A second button.** Add a second button on GPIO 15, counted by a second instance
   of the same task function. Give the task a `name: &'static str` argument and print
   it instead of `button:`, and add `press 15 100` lines to a copy of the script at
   1.00 s and 2.60 s. What happens if you forget `pool_size`?
   *Hint:* `#[embassy_executor::task(pool_size = 2)]`, and a second `Input` from
   `peripherals.GPIO15` in `Board`. Both instances add to the same `PRESSES`. Without
   `pool_size`, the second call of `button(...)` returns `Err(SpawnError::Busy)`, and
   the `expect` tells you which task it was.

5. **The clock before `init`.** At the top of `main`, before `esp_hal::init`, store
   `let before = Instant::now();`, and print `before.as_micros()` after starting
   esp-rtos. Run it on both chips with `--max-seconds 2`. Explain the S3's number, and
   why the S31 prints nothing at all.
   *Hint:* the S3 has been running for about 4.0 ms when `main` starts; esp-hal reads
   the SYSTIMER's 16 MHz count and converts it to microseconds only after `init` has set
   up the conversion. On the S31, the SYSTIMER's clock is off until `init` turns it on.
