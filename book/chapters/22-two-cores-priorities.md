# Chapter 22 · Two Cores and Priorities

> [!NOTE]
> **Sketch, 7 December 2026.** Part IV, fifth chapter. Builds on Chapters 4 (interrupts
> and priorities), 5 (executors and esp-rtos), 6 (channels and raw mutex kinds) and 19
> (the TLS handshake whose cost this chapter fixes). Chips: S3 and S31, per Trial T9
> for the second core; interrupt-priority executors already run on the emulated S31
> (cube-exploration, D-95). Boards: `none`, `waveshare-lcd4b` (S3), `mosaico` (S31).
> Crates: `esp-rtos` 0.4.0 (`start_second_core`, `embassy::InterruptExecutor`),
> `esp-hal` 1.2.3, `embassy-executor` 0.10.0, `embassy-sync` 0.8.0, `embedded-tls`
> 0.19.0. Plan: Sections 5.2 (the case study), 5.3 and 6.

At the end of Chapter 19 the Lab Monitor had a problem you could measure. While it
opened a TLS connection, a task that wanted to run every 10 ms ran up to 256 ms late on
the emulated S3 and 100 ms late on the S31; a dashboard on the same executor would
stop its clock, then jump. Nothing was broken. The handshake simply computed for a long time without returning to
the executor, and on a cooperative executor a task that does not yield holds every
other task hostage. Chapter 5 promised that async tasks are cheap because they
cooperate; this chapter is about what to do when one of them cannot.

There are two answers, and both chips offer both. The first is priority: run the work
that must be on time in an executor driven by an interrupt, so that it preempts the
ordinary executor whenever it has something to do, as an interrupt handler preempts
the main loop. The second is parallelism: both the S3 and the S31 have two cores, and
the second can run an executor of its own. The chapter starts with a measured case:
cube-exploration's display loop, on the emulated S31, woke up to 96 ms late during a TLS
handshake that computed for 120 to 270 ms without yielding, and an interrupt executor
kept it on time.

Two cores bring their own questions. Data shared between them needs a lock that works
across cores, channels must use the right mutex, flash writes must park the other core,
and the emulator runs the two cores in turn, not at the same time. The chapter shows
what the emulator can tell you about two cores and what it cannot.

**In this chapter you will learn:**
- why a long computation on a cooperative executor delays every other task, and how to
  measure the delay in emulated time
- how esp-rtos's interrupt executors run tasks at a hardware priority
- how to hand drivers to another executor when async drivers are not `Send`
- how to start the second core and run an executor on it
- how to share data and channels between cores and priorities safely
- how to decide between a priority and a core for a given task
- what the emulator's interleaving of two cores shows and what it hides

## Case study: late frames during a handshake

cube-exploration's firmware drew a frame every 33 ms from a `Ticker` on the same
executor as its Wi-Fi, IP and TLS tasks. When it opened a TLS 1.3 connection,
embedded-tls computed the handshake's key agreement and certificate checks in one call,
for 120 to 270 ms of emulated time, and the ticker's wake-ups waited behind it. The
firmware printed a line for every frame that woke a whole period late, and during the
second handshake of a test two frames woke 96 and 64 ms late. Yielding inside the
handshake was not an option, since the computation is one call into a library.

Plan:
- The detector: a task that knows when it should have woken (`Ticker`'s schedule) and
  compares with `Instant::now()`; one line per late wake-up, so the golden file shows
  lateness and the fix shows its absence.
- Reproducing it in `ch22_late_frames` with Chapter 19's TLS fetch (`ch19_fetch`, whose
  10 ms ticker already measures the worst lateness) against the harness's `Lan` with a
  `TlsServer`, then the fix.

## Interrupt executors

Plan:
- The model: a thread-mode executor polls tasks from the main loop; an interrupt
  executor polls them from a software interrupt's handler, so its tasks preempt
  thread-mode tasks the moment they are woken, and lower-priority interrupt executors
  as well. Each is still cooperative inside.
- esp-rtos 0.4: `InterruptExecutor::new(peripherals.FROM_CPU_INTR1)`, kept in a
  `StaticCell`, then `start(Priority::Priority1)`, which returns a `SendSpawner`. At most
  one per software interrupt; `FROM_CPU_INTR0` already belongs to `esp_rtos::start`.
- Drivers: esp-hal's async drivers are not `Send`, so they cannot cross to another
  executor. Create them in blocking mode, send them, and call `into_async` inside the
  task that uses them (D-95).
- Interrupt priorities of the drivers themselves: esp-hal binds a driver's interrupt
  at the lowest priority, so a driver used from a priority-2 executor needs its
  interrupt raised to match (cube-exploration's UART, whose 128-byte receive FIFO
  overflowed during a handshake until both its reader and its interrupt ran at
  priority 2).
- `Spawner::for_current_executor` is `unsafe`; a `Signal` carries a start event instead.

## The second core

Plan:
- `esp_rtos::start_second_core::<N>(peripherals.CPU_CTRL, peripherals.FROM_CPU_INTR1,
  stack, closure)`, after `esp_rtos::start`; the stack is an `esp_hal::system::Stack<N>`
  in a `StaticCell`, and the closure (`Send + 'static`) creates an `Executor` and runs
  it. Signature checked in esp-rtos 0.4.0.
- Software interrupts are a budget: the scheduler takes INTR0 and the second core INTR1,
  which leaves INTR2 and INTR3 for interrupt executors in a firmware that uses both.
- Which core runs esp-radio's tasks, and whether that can be chosen (check).

> [!NOTE]
> **S31:** both chips are dual-core in esp-hal 1.2.3's metadata, and esp-rtos's
> `start_second_core` exists for both. Whether the second hart starts and runs an
> executor in the emulator is Trial T9; cube-exploration did not need it.

## Sharing between cores and priorities

Plan:
- Critical sections on a dual-core chip disable interrupts on this core and take a
  lock against the other (esp-sync's multi-core lock, which esp-hal uses), so
  `CriticalSectionRawMutex` channels and `Watch`es cross both cores and priorities.
  `NoopRawMutex` is safe only inside one executor.
- Atomics on both architectures (Chapter 4) and what `portable-atomic` is for.
- Flash writes and the other core: esp-storage fails a write while the second core runs
  unless told to park it (`multicore_auto_park`), Chapter 21.
- Long critical sections are the new late frames: keep them to a few instructions.

## Choosing: a priority, a core, or both

Plan:
- A priority when the urgent work is small and the long work is long: the display loop
  and a UART reader above the network. A core when both halves are heavy: LVGL
  rendering on one core, Wi-Fi and TLS on the other.
- The costs: a second stack, a second executor's arena, and every shared resource
  behind a multicore lock. A table of the Lab Monitor's tasks with the place each gets.

## Measuring with emulated time

Plan:
- Every measurement in this chapter is in emulated time: `Instant` differences printed
  by the firmware, and the emulator's profile (`--profile-blocks`, Chapter 7).
- Lateness of a task, busy time of an executor (a counter of the time spent polling),
  and idle time per core.

> [!NOTE]
> **Emulator:** esp32sim runs the two cores in turn, 64 instructions each natively, and
> shares memory, atomics and interrupts between them correctly. It does not model bus
> arbitration, cache contention or measured parallel execution. A race that needs both
> cores to touch memory in the same cycle may never show; a correct program behaves
> correctly, but timings across cores are functional, not cycle-accurate.

## The example

- `ch22_late_frames` (S3 and S31; TLS 1.3 runs on both, Chapter 19): a display loop on a `Ticker` and a TLS fetch
  on one executor, with the late-frame detector; then the same with the display loop on
  an interrupt executor. Two golden files, one with late frames and one without.
- `ch22_split_cores` (S3, S31 per T9): the UI loop on the second core, the sensors and
  the network on the first, a `Watch` and a `Channel` between them, and a busy-time
  report per core.

## The Lab Monitor

The task map of the capstone: the display and touch on an interrupt executor (or on the
second core where LVGL rendering is heavy), sensors and storage on the thread-mode
executor, network and TLS below them. Chapter 25 uses this map on both chips.

## On a board

- Real parallelism: two cores do touch memory in the same cycle, and contention changes
  timings; measure the late-frame detector on silicon too.
- A logic analyzer on a GPIO toggled by each task shows preemption directly.
- Debugging two cores with a JTAG probe (the S3's built-in USB-JTAG), and halting one
  core while the other runs.

> [!IMPORTANT]
> **Open questions.** T9: does `start_second_core` start the second core and run an
> executor on both emulated chips; does esp-storage's auto-park work in the emulator.
> Check: that the critical-section implementation is esp-sync's on both chips; how to
> raise a driver's interrupt priority in 1.2.3;
> which core esp-radio's tasks run on. Decide whether `ch22_late_frames` needs a
> network (the harness's TLS server) or a stand-in computation of the same length, so it
> also runs on the S3 before TLS is confirmed there. Risk: the emulator's interleaving may hide or invent
> timing effects; every figure in the chapter is labeled as emulated.
