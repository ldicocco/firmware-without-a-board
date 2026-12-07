# Chapter 6 · Tasks That Talk

> [!NOTE]
> **Sketch, 7 December 2026.** Part I, sixth chapter. Builds on Chapter 4 (critical
> sections) and Chapter 5 (tasks, `Spawner`, `'static` arguments, `select`). Chips: S3
> yes, S31 yes (T1). Boards: none needed for the pipeline, whose sensor is simulated; the
> shared-bus preview uses `custom` with two I²C devices (S3). Crates: `embassy-sync`
> 0.8.0, `embassy-embedded-hal` (0.6.0 in the lock file; the plan says to pin it in T1),
> `static_cell` 2.1.1, `heapless` 0.9.3. Trials: T1 only. Plan: Sections 4.3, 7, 10 and
> 11 (Chapter 6).

Chapter 5's three tasks were independent: the blink task never needed to know how many
times the button was pressed, and the heartbeat read a counter through an atomic. Real
firmware is not like that. A sensor task produces readings that a filter wants, a
threshold check turns the filtered values into alarms, and a display and a network task
both want the latest value and every alarm. The tasks have to pass data to each other,
and how they do it decides what happens when one of them is slow.

On a desktop you would reach for `std::sync::mpsc`, `tokio::sync::watch` or an actor
framework. Embassy's `embassy-sync` crate offers the same ideas without an allocator: a
bounded `Channel`, a `Signal` that holds one value, a `Watch` that many tasks can read, a
`PubSubChannel` that delivers every message to every subscriber, and an async `Mutex`.
Each one has a fixed capacity, chosen at compile time, and each one makes you decide what
happens when that capacity is reached.

This chapter builds the first piece of the Lab Monitor with them: a pipeline that samples
a simulated sensor, filters the samples, checks thresholds and reports. It is small, but
it has every question a larger firmware has: which messages may be lost, which must
wait, and which task should feel the backpressure.

**In this chapter you will learn:**
- what `Channel`, `Signal`, `Watch`, `PubSubChannel` and the async `Mutex` each guarantee
- how to choose between `CriticalSectionRawMutex` and `NoopRawMutex`, and why one of them
  cannot live in a `static`
- the difference between latest-value and queued semantics, and where backpressure goes
- how to fan one stream out to several consumers
- how several drivers share one bus, as a preview of Chapter 9
- how to design firmware as tasks plus messages, and how that compares with actors

## Why tasks need to talk

Draft: Every message between tasks answers three questions, whether the code says so or
not. Does the receiver need every value, or only the latest? What happens to the sender
when the receiver is behind: does it wait, does it drop the new value, or does it
overwrite an old one? And how many receivers are there? A temperature shown on a screen
needs only the latest value, and nobody should wait for the screen. An alarm must not be
lost. A log line may be dropped, but you want to know that it was. The primitives of
`embassy-sync` are these answers, packaged.

## The primitives

| Primitive | Holds | Receivers | When full or slow | Typical use |
| --- | --- | --- | --- | --- |
| `Channel<M, T, N>` | up to N values, in order | one value to one receiver | `send` waits; `try_send` fails | samples into a filter |
| `Signal<M, T>` | the latest value | one waiter | a new value replaces the old | "new reading ready" |
| `Watch<M, T, N>` | the latest value | up to N receivers | replaced; each sees changes | the current temperature |
| `PubSubChannel<M, T, CAP, SUBS, PUBS>` | CAP messages | every subscriber | publishers wait, or `publish_immediate` overwrites; a slow subscriber sees `Lagged` | alarms to display and network |
| `Mutex<M, T>` | one value | whoever holds the lock | `lock` waits | a shared driver or bus |

Plan:
- `Channel`: `send(...).await`, `receive().await`, `try_send`, `try_receive`, `sender()`
  and `receiver()` handles to pass to tasks; capacity as a const generic.
- `Signal`: `signal`, `wait`, `try_take`, `reset`; one waiter only.
- `Watch`: `sender()`, `receiver()` (an `Option`, since there are N receiver slots),
  `changed().await`, `get().await`, `try_get`; `send_modify` and `send_if_modified`.
- `PubSubChannel`: `publisher()` and `subscriber()` return `Result`s (a fixed number of
  each), `publish().await` against `publish_immediate`, `next_message()` returning
  `WaitResult::Message` or `WaitResult::Lagged(n)`, and `next_message_pure` when lag
  does not matter.
- The async `Mutex`: `lock().await` and its guard; why holding it across an `await` is
  fine here and is not with a blocking mutex.
- Other primitives named once: `zerocopy_channel`, `priority_channel`, `pipe`,
  `rwlock`, `semaphore`, `once_lock` and `lazy_lock` exist in 0.8.0.

## Raw mutex kinds

Draft: Every primitive takes a raw mutex type `M`, which decides how it protects its own
state while a value goes in or out. `CriticalSectionRawMutex` takes a critical section,
as Chapter 4 did by hand: interrupts are masked and, on two cores, the other core is held
off. It is `Sync`, so a primitive built on it can be a `static` shared by anything,
interrupt handlers and the second core included. `NoopRawMutex` does nothing, which is
correct only while every user runs on the same executor. It is deliberately not `Sync`,
so the compiler refuses it in a `static`: you create it with a `StaticCell` and hand
`&'static` references to the tasks that use it.

Plan:
- The rule of thumb: `CriticalSectionRawMutex` for statics and for anything an interrupt
  or another executor touches; `NoopRawMutex` inside one executor when the critical
  sections show up in a measurement.
- `ThreadModeRawMutex` exists for Cortex-M only (`cfg(cortex_m)` in embassy-sync 0.8.0),
  so ESP code does not use it, although Embassy examples for other chips do.
- Chapter 22 returns to this with two cores and interrupt executors.

## Backpressure, latest values and fan-out

Plan:
- Backpressure: a full `Channel` makes the producer wait. Good when the producer can wait
  (a filter), bad when it cannot (an interrupt-driven sampler, which should `try_send`
  and count drops).
- Latest value against queued: the display wants a `Watch`; the logger wants a queue.
  The same reading can go to both.
- Fan-out: one producer, several consumers, each with its own pace. `PubSubChannel` with
  lag reporting, or one `Watch` per kind of value.
- How to size capacities: from rates, not by guessing. A sensor at 10 Hz and a consumer
  that may stall for 500 ms need a queue of at least five.

## One bus, several drivers

Plan (a preview; Chapter 9 does it for real):
- An I²C bus is one peripheral value, owned once; two drivers cannot both own it.
- `embassy-embedded-hal`'s `shared_bus::asynch::i2c::I2cDevice` wraps a reference to an
  async `Mutex` holding the bus, and implements the `embedded-hal-async` `I2c` trait, so
  each driver gets a device of its own (`I2cDeviceWithConfig` when devices need different
  bus settings). The SPI equivalent adds chip select.
- A two-sensor run on the S3's `custom` board (for example `--device 0:0x48:tmp102
  --device 0:0x76:bmp280`) to show two tasks taking turns on one bus.

## Designing firmware as tasks and messages

Plan:
- Draw the firmware as a graph: tasks are nodes, channels are edges labeled with their
  semantics (queued, latest, fan-out). The Lab Monitor's first graph as a Graphviz diagram
  (`book/diagrams/ch06-pipeline.dot`).
- Compared with actors (each task owns its state and talks only through messages) and
  with message queues on a server. What Embassy adds: every queue has a fixed capacity,
  and every task is known at compile time.
- When a shared `Mutex` is simpler than a message, and when it hides a design problem.

## The example: `ch06_sensor_pipeline`

Plan: four tasks on both chips. *sample* reads a simulated sensor every 100 ms (a
deterministic waveform with noise from a seeded generator, so runs are repeatable) and
sends into a `Channel`; *filter* smooths it (a moving average or exponential filter) and
publishes to a `Watch`; *threshold* applies limits with hysteresis and publishes alarms on
a `PubSubChannel`; *report* prints the latest value once a second and every alarm as it
comes. The filter and the threshold logic live in `ch06-sensor-pipeline-logic`, a
`no_std` crate tested on the host (Chapter 10 adds the tests). A second run makes the
report task slow on purpose and shows lag and backpressure in the console.

## The Lab Monitor

Plan: this pipeline is the Lab Monitor's skeleton. Chapter 9 replaces the simulated
sensor with drivers, Chapter 11 puts the `Watch` on a screen, and Chapters 18 and 19 add a
network subscriber to the alarms.

## On a board

Plan: nothing changes on silicon for the pipeline itself. With real sensors (Chapter 9),
the sampling task meets real noise and real bus errors, so the error path through the
channels should already exist here.

> [!IMPORTANT]
> **Open questions.** Pin `embassy-embedded-hal` (0.6.0, which depends on embassy-sync
> 0.8.0) in the workspace. Check `PubSubChannel`'s exact behavior when a publisher meets a
> full queue with a lagging subscriber, and the `Watch` receiver API names, against
> embassy-sync 0.8.0 when writing. Decide the filter (moving average or exponential) with
> Chapter 10's tests in mind. Confirm that two tasks sharing an async I²C bus run on the
> emulated S3 (`custom`), which is Chapter 9's ground too. Keep `NoopRawMutex` out of the
> first examples unless a measurement motivates it.
