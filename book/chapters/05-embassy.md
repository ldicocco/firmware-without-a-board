# Chapter 5 · Embassy: Async on a Microcontroller

> [!NOTE]
> **Sketch, 7 December 2026.** Part I, fifth chapter. Builds on Chapter 3 (peripherals as
> owned values, the blinky and the button) and Chapter 4 (interrupts, critical sections,
> timer alarms, and the list of problems it ends with). Chips: S3 yes, S31 yes (Trial T1
> passed, plan Appendix B). Boards: `atech14` (S3), `mosaico` (S31). Crates:
> `embassy-executor` 0.10.0, `embassy-time` 0.5.1, `embassy-futures` 0.1.2, `esp-rtos`
> 0.4.0 (`embassy`), `esp-hal` 1.2.3. Trials: T1 only. Plan: Sections 4.1, 5.2, 6, 7 and
> 11 (Chapter 5).

Chapter 4 ended with a working program and a list of complaints. The edge counter and the
reporting timer each needed a handler, a `static` behind a `Mutex<RefCell<Option<T>>>`,
and a critical section around every access. The main loop either spun, wasting the CPU,
or slept and had to work out on waking which of several things had happened. Adding a
third activity meant touching all of them. None of this is special to microcontrollers:
it is the problem every program with several things to wait for has, and on a desktop you
would reach for threads or for tokio.

A microcontroller has no operating system to give you threads, and each thread would need
a stack of its own, sized for its worst case, out of a few hundred kilobytes of RAM. Rust's
`async` offers something cheaper. An `async fn` compiles to a state machine that holds
only what must survive across its `await` points, and an executor runs many of them on one
stack. When none can make progress, the executor puts the core to sleep until an interrupt
says that one of them can. Embassy is that executor, plus the timers, channels and drivers
built around it.

This chapter shows what is underneath first: what a future is, what polling means, and
what a waker does. Then it puts Embassy on esp-rtos and rewrites Chapter 4's program as
three tasks. From here on, every program in the book is async.

**In this chapter you will learn:**
- what `Future`, `poll` and `Waker` are, and how an executor sleeps until an interrupt
  wakes a task
- how Embassy stores tasks statically, what `#[embassy_executor::task]` generates, and why
  task arguments must be `'static`
- how esp-rtos starts the scheduler and Embassy's time driver on both chips
- how to wait with `Timer`, `Ticker`, `Instant` and `Duration`, and which hardware keeps
  that time
- how to wait for a pin edge, race two futures with `select`, run them together with
  `join`, and cancel by dropping
- how Embassy compares with tokio, and what the rewrite of Chapter 4 saves

## Futures without an operating system

Draft: A `Future` is a value with one method, `poll`. Calling it asks "are you done?". The
answer is `Poll::Ready(value)` or `Poll::Pending`, and a future that answers `Pending` has
promised one thing: it has stored the `Waker` from the `Context` it was given, and it will
call `wake` on it when it is worth polling again. The future does not run by itself, and
nothing polls it in a loop. Something outside it, an interrupt handler or another task,
calls the waker, and the executor polls only the tasks that were woken.

Plan:
- A hand-written future in a few lines (`rust,ignore`, illustrative): a flag set by an
  interrupt handler, and a `poll` that checks it and stores the waker. Tie it to Chapter
  4's `Mutex<RefCell<Option<T>>>`: the same shared state, now with a waker beside it.
- `async fn` and `.await` as sugar for that state machine; why the state machine's size is
  known at compile time, and what that means for RAM.
- The executor as a loop: poll the woken tasks, and when none is woken, wait for an
  interrupt (the idle instruction is `waiti` on Xtensa and `wfi` on RISC-V; check where
  esp-rtos issues it). A diagram: interrupt → waker → run queue → poll.
- `Pin` in one paragraph: a state machine may hold references into itself, so it must not
  move once polled; the task storage pins it for you.

## Embassy's executor

Plan:
- `#[embassy_executor::task]` on an `async fn` creates a static pool for that task's
  future. `pool_size = N` allows N instances at once (T1 uses `pool_size = 2` for two
  tickers). Since embassy-executor 0.8 every pool is a static sized at compile time;
  the older `task-arena-size-*` features are gone (the crate's changelog). So the RAM a
  task costs shows up in the image's `.bss`, not at run time.
- **In 0.10 the task function returns a `Result`**: calling it gives
  `Result<SpawnToken<_>, SpawnError>`, and `Spawner::spawn` takes the token and returns
  nothing (changelog, 0.10.0: the error comes when the token is created).
  `SpawnError::Busy` means the pool is full. T1 writes
  `spawner.spawn(ticker("fast", Duration::from_millis(100), 5).unwrap())`. Code for 0.9
  and older writes `spawner.spawn(task(...)).unwrap()`, where `spawn` returned the
  `Result`; Appendix C lists it.
- `Spawner` is `Copy`, so tasks can spawn tasks. `SendSpawner` exists for spawning from
  another executor or interrupt context (Chapter 22).
- Why `'static` arguments: a task outlives the function that spawned it, so it cannot
  borrow from that function's stack. `&'static str`, owned values, and references from
  `static_cell::StaticCell` (introduced here, explained in Chapter 8).
- One executor, cooperative: a task that never awaits starves the others. A short
  demonstration: a busy loop inside a task stops the heartbeat (Chapter 7 finds the same
  bug with the emulator's profiler).

## esp-rtos: the scheduler under the executor

Draft: esp-rtos is a small real-time operating system for esp-hal: a scheduler with
threads, queues and time, which esp-radio needs for Wi-Fi and which hosts Embassy's
executors. It needs two things from you: a hardware timer to drive its time and alarms,
and the software interrupt `FROM_CPU_INTR0` to switch threads. You hand both over once,
after `esp_hal::init`, with `esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0)`.
With the `embassy` feature, `#[esp_rtos::main]` turns an `async fn main(spawner: Spawner)`
into the first task of a thread-mode executor on the main thread.

Plan:
- The start-up sequence of `t1-embassy`, line by line: `esp_hal::init` with
  `CpuClock::max()`, `TimerGroup::new(peripherals.TIMG0)`, `esp_rtos::start`, then spawning.
- **Changed in esp-hal 1.x:** `esp-hal-embassy` became esp-rtos; in esp-rtos 0.4,
  `start` takes the `FROM_CPU_INTR0` peripheral directly, not a `SoftwareInterruptControl`
  (T1). esp-rtos says not to enable any `arch-*` feature of embassy-executor.
- Other executors (`InterruptExecutor`, the second core): named, left to Chapter 22.

## Time: `Timer`, `Ticker`, `Instant` and `Duration`

Plan:
- `Timer::after(Duration)` (and `after_millis`, `at`), `Ticker::every` with `next()`, and
  `with_timeout`. Why a `Ticker` does not drift where a loop of `Timer::after` does.
- The tick rate: esp-rtos enables embassy-time-driver's `tick-hz-1_000_000`, so a tick is
  a microsecond.
- Which hardware keeps the time: `Instant::now()` comes from esp-hal's `Instant`, which
  reads SYSTIMER on both chips; the alarms that wake tasks are on the timer you passed to
  `start`, TIMG0's timer 0 in this book (check both claims against esp-rtos 0.4.0 once
  more when writing).
- **S31:** esp32sim counts the S31's timer-group timers since #392; before that,
  esp-rtos had no working alarm for Embassy on the emulated S31.
- **Emulator:** emulated time is deterministic. A `Ticker` of 100 ms fires at exactly
  100 ms of emulated time on every run, which is what makes golden files possible
  (Chapter 10), and what makes the emulator silent about timing jitter (Chapter 7).

### What T1 printed

Trial T1 ran two `Ticker` tasks (100 ms five times, 250 ms twice) beside a main task that
waits 600 ms. In esp32sim at `50efed94` the ticks fell at these emulated times:

| Line | ESP32-S31 | ESP32-S3 |
| --- | --- | --- |
| fast ticks 1–5 | 100, 200, 300, 400, 500 ms | 106, 206, 306, 406, 506 ms |
| slow ticks 1–2 | 250, 500 ms | 256, 506 ms |
| done | 600 ms | 606 ms |

Plan: the chapter shows its own run of `ch05_tasks` instead, and explains the 6 ms. The
likely reason, to confirm: `Instant::now()` counts from the moment SYSTIMER started, which
on the emulated S3 is power-on, before the mask ROM and the bootloader ran (esp32sim #281,
from the author's report #280, made SYSTIMER count from reset, as silicon does). On the
S31 the clock appears to start with the application; find out why from the emulated boot
(`--console all` shows the ROM's and bootloader's lines).

## Waiting for pins, racing and cancelling

Plan:
- `Input::wait_for_falling_edge` (also `wait_for_rising_edge`, `wait_for_any_edge`,
  `wait_for_low`) on esp-hal 1.2.3: the GPIO interrupt that Chapter 4 wrote by hand,
  now inside the driver. **S31:** esp-hal's GPIO interrupts arm on the emulated S31 since
  esp32sim #396.
- `select` and `join` from embassy-futures (`select3`, `join3`, `join_array` exist);
  `Either` for the result. A debounced button as "wait for an edge, then `select` against
  a 20 ms timer".
- Cancellation by drop: when `select` returns, the losing future is dropped and its
  waiting ends. What that means for a driver mid-transfer, and why esp-hal's async drivers
  are written to be cancel-safe or document when they are not (check which, for I²C and
  SPI, before Chapter 9).

## Embassy and tokio

Plan: a table comparing task storage (static pools against the heap), spawning (a pool
size against unbounded), the reactor (interrupts against epoll), time (a hardware timer
against the OS clock) and threads (an executor per priority or core against a pool).
What carries over: `async fn`, `select`, channels; what does not: blocking freely.

## Chapter 4 again: code, RAM and power

Plan:
- `ch04_edge_counter` and `ch05_tasks` side by side: handlers and shared statics against
  three tasks and no `unsafe`.
- RAM: the task pools' sizes read from the ELF's symbols (check the tool: `nm --size-sort`
  on the task statics, or `cargo size`), against Chapter 4's statics and its busy loop.
- Power: the emulator does not measure current. `--profile` shows the core idling (a hot
  idle instruction); the saving itself is measured on a board.

## The example: `ch05_tasks`

Plan: three tasks on both chips. *blink* toggles the output Chapter 3 used, from a
`Ticker`; *button* waits for a falling edge, debounces with `select`, and counts presses;
*heartbeat* prints uptime and the press count every second. A script presses the button
(`--script`, `press btn1` on `atech14`, `press ai` on `mosaico`), and the run ends with
`--exit-on`. Each chip's console becomes a golden file (Chapter 10).

## The Lab Monitor

Plan: no code yet; the shape it keeps: one task per activity (sensors, display, network,
alarms), and messages between them, which Chapter 6 adds.

## On a board

Plan: flash `ch05_tasks` and compare the timestamps with the emulated ones; the button
bounces for real. Measure the current with Chapter 4's busy loop and with Embassy idle.

> [!IMPORTANT]
> **Open questions.** Explain the 6 ms offset on the S3 from the emulated boot before
> quoting T1, and check whether the S31's clock really starts at the application. Confirm
> where esp-rtos 0.4.0 idles (`waiti`/`wfi`) and which timer backs `Instant` on each chip.
> Check the cancel-safety of esp-hal 1.2.3's async GPIO, I²C and SPI. Decide how the book
> handles `SpawnError` (unwrap with a message, or `?` from an async `main` that returns a
> `Result`; check that `#[esp_rtos::main]` allows one). Find a way to report task RAM that
> works for both toolchains. Choose the S3 blink output with Chapter 3 (`atech14` has no
> plain GPIO LED; its LEDs are WS2812 on RMT).
