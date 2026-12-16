# Chapter 6 · Tasks That Talk

Chapter 5's tasks mostly kept to themselves. Each one waited for its own timer or its
own pin, did its work and went back to sleep, and what little they shared fit in a
single number. Real firmware is rarely like that. A sensor task produces readings that a
filter wants, a threshold check turns the filtered values into alarms, and a display and
a network link both want the current value and every alarm. The tasks have to pass data
to each other, and how they do it decides what happens when one of them falls behind.

On a desktop you would reach for `std::sync::mpsc`, for tokio's channels, or for an
actor framework, and you would rarely think about capacity: queues grow on the heap
until memory runs out. Embassy's `embassy-sync` crate offers the same ideas with no
allocator at all. A `Channel` queues messages, a `Signal` and a `Watch` hold the latest
value, a `PubSubChannel` hands every message to every subscriber, and an async `Mutex`
guards something tasks share. Each has a capacity fixed in its type, and each makes you
decide, in the code, what happens when that capacity is reached.

This chapter builds the first piece of the Lab Monitor with them: a pipeline that
samples a simulated temperature sensor, smooths the samples, raises and clears an alarm,
and reports. It is small, but it has every question a larger firmware has: which
messages may be lost, which must wait, and which task should feel it when another is
slow. At the end you will share one I²C bus between two sensor tasks, a short preview of
Chapter 9.

**In this chapter you will learn:**

- what `Channel`, `Signal`, `Watch`, `PubSubChannel` and the async `Mutex` each
  guarantee, and how they map to tokio's channels
- how to choose between `CriticalSectionRawMutex` and `NoopRawMutex`, and why the
  compiler refuses one of them in a `static`
- what backpressure is, and how queued, latest-value and fan-out delivery behave when a
  receiver is slow
- how to build firmware as tasks joined by messages, and how that compares with actors
  and message queues
- how the Lab Monitor's first pipeline is put together, tested on the host, and run on
  both chips
- how two drivers share one I²C bus through `embassy-embedded-hal`

## Why tasks need to talk

Every message between two tasks answers three questions, whether the code says so or
not.

1. **Does the receiver need every value, or only the latest?** A filter that averages
   samples needs every one of them, in order. A display that shows the temperature
   needs only the current value; showing a reading from two seconds ago, because it was
   still in a queue, would be worse than skipping it.
2. **What happens to the sender when the receiver is behind?** It can wait until there
   is room, it can drop the new message, or it can overwrite an old one. Waiting is the
   only choice that loses nothing, and it is called *backpressure*: the slow receiver
   pushes back on the sender and slows it down to its own pace. It is the right choice
   only if the sender can afford to wait.
3. **How many receivers are there?** A sample goes to one filter. An alarm goes to the
   display, the status light and the network, and each of them must see it.

On a desktop, the standard library and tokio each give you a type per answer, and the
table shows how they line up with `embassy-sync`:

| You want | std or tokio | embassy-sync |
| --- | --- | --- |
| every value, one receiver, bounded | `std::sync::mpsc::sync_channel`, `tokio::sync::mpsc::channel` | `Channel` |
| the latest value, one receiver | a `Mutex<Option<T>>` and a notification | `Signal` |
| the latest value, many receivers | `tokio::sync::watch` | `Watch` |
| every value, every receiver | `tokio::sync::broadcast` | `PubSubChannel` |
| a shared resource across `.await` | `tokio::sync::Mutex` | `embassy_sync::mutex::Mutex` |

Two things differ from the desktop. First, nothing allocates. Each primitive is a value
whose size is known at compile time: the queue's slots, the receivers' bookkeeping and
the wakers of the tasks waiting on it are all inside it. You usually put it in a
`static`, so it costs RAM in the image's `.bss` and nothing at run time. Second, there
are no unbounded queues. Every capacity is a const generic parameter you choose, so
every primitive also forces the second question on you.

## The primitives

All five live in `embassy-sync` 0.8.0, and all five take a type parameter `M`, a *raw
mutex*, which the next section explains. Until then, read `M` as "the lock that protects
the primitive's own bookkeeping", and note that the book uses
`CriticalSectionRawMutex` unless it says otherwise.

### `Channel`: a bounded queue

`Channel<M, T, N>` holds up to `N` messages of type `T` in the order they were sent,
in a ring buffer inside the channel. Its methods are the ones you expect:

- `send(message).await` puts a message in, and waits while the channel is full.
- `receive().await` takes the oldest message out, and waits while the channel is empty.
- `try_send(message)` returns `Err(TrySendError::Full(message))` instead of waiting,
  handing the message back so you can decide what to do with it; `try_receive()` returns
  `Err(TryReceiveError::Empty)`.
- `sender()` and `receiver()` return small handles, `Sender` and `Receiver`, that
  borrow the channel and offer only one side. Both are `Copy`. Passing a task a
  `Sender` instead of the whole channel documents, in its signature, that the task only
  sends.

Any number of tasks may send into one channel and any number may receive from it, but
each message goes to exactly one receiver: two tasks receiving from one channel share
the work, as two consumers of a work queue do. There is no `close`. A channel lives as
long as the program, like the tasks around it.

### `Signal`: one slot, one waiter

`Signal<M, T>` holds at most one value. `signal(value)` stores it, replacing any value
that was there, and wakes the waiting task; `wait().await` takes the value out, waiting
until there is one; `try_take()` takes it without waiting, and `signaled()` asks whether
there is one. Its documentation describes it as a channel of one whose sender overwrites
instead of waiting. A `Signal` is for one consumer: if a second task waits on the same
signal, the two keep displacing each other's wakers, and which one gets the value is
not something to rely on.

The typical use is a command or a setting where only the latest matters: "sample faster
now", "the new brightness is 40 %". If the sender changes its mind twice before the
receiver looks, the receiver sees only the second request, which is what you want.

### `Watch`: the latest value, for several receivers

`Watch<M, T, N>` also holds one value, but up to `N` receivers can follow it, and each
one keeps track of which version it has seen. `T` must be `Clone`, because every
receiver gets its own copy.

- `sender()` returns a `Sender` whose `send(value)` replaces the value and wakes every
  receiver. `send_modify` and `send_if_modified` change the value in place.
- `receiver()` returns `Option<Receiver>`: `None` once all `N` slots are taken. Dropping
  a receiver frees its slot.
- On a receiver, `changed().await` waits for a value newer than the last one this
  receiver saw; `get().await` returns the current value at once if there is one, and
  waits for the first otherwise; `try_changed()` and `try_get()` do the same without
  waiting.
- `anon_receiver()` gives a receiver that takes no slot but cannot wait, and the watch
  itself has `try_get()` for a quick look.

A slow receiver never holds anyone up: it simply skips the versions it was too slow to
see. That is the whole point. `Watch` arrived in embassy-sync 0.6.1 (November 2024), so
older Embassy code uses a `Signal` or a blocking mutex for the same job.

### `PubSubChannel`: every message to every subscriber

`PubSubChannel<M, T, CAP, SUBS, PUBS>` is a queue of `CAP` messages that every
subscriber reads in full. It has a fixed number of subscriber slots (`SUBS`) and
publisher slots (`PUBS`): `subscriber()` and `publisher()` return a `Result`, with
`Error::MaximumSubscribersReached` or `Error::MaximumPublishersReached` when the slots
are used up. `immediate_publisher()` gives a publisher that takes no slot.

A message stays in the queue until every subscriber has read it, so the slowest
subscriber decides when there is room. A publisher chooses what happens when there is
none:

- `publish(message).await` waits for room: backpressure from the slowest subscriber.
- `publish_immediate(message)` never waits. If the queue is full it drops the oldest
  message, and a subscriber that had not read that message is told it missed it.
- `try_publish(message)` returns `Err(message)` if the queue is full.

A subscriber's `next_message().await` returns a `WaitResult`: `WaitResult::Message(m)`,
or `WaitResult::Lagged(n)` when `n` messages were dropped before it could read them.
`next_message_pure().await` skips the lag reports and returns only messages.

Two rules in the source are easy to trip over. A subscriber receives only what is
published *after* it subscribed. And a message published while there are no subscribers
at all is discarded, with `Ok(())`: nothing tells you it went nowhere.

### The async `Mutex`

`embassy_sync::mutex::Mutex<M, T>` guards a value that several tasks use in turn.
`lock().await` waits until the mutex is free and returns a guard that dereferences to
`T`; the mutex unlocks when the guard is dropped. `try_lock()` returns
`Err(TryLockError)` instead of waiting.

The word "async" is what matters. Chapter 4's `critical_section::Mutex` and
embassy-sync's own `blocking_mutex::Mutex` hand you the value inside a closure, and the
closure cannot `.await`: they hold off everything else while it runs, so it must be
short. An async mutex holds off only the tasks that want the same mutex, and they wait
the way tasks wait for anything else, so you can hold its guard across an `.await`. That
is exactly what a shared bus needs, as the end of this chapter shows: a driver locks the
bus, waits for a transfer to finish, and unlocks it.

### And the rest

embassy-sync 0.8.0 has more, which the book does not need yet: `zerocopy_channel` (a
queue whose slots you fill and read in place, for large messages), `priority_channel`
(a queue that delivers in priority order), `pipe` (a byte stream), `rwlock` (an async
read-write lock), `semaphore`, `once_lock` and `lazy_lock`.

## Raw mutex kinds

Every primitive above has state of its own to protect: the queue's indices, the
version counter of a `Watch`, the list of waiting tasks. Updating that state takes a few
instructions, and nothing else may touch it halfway. The type parameter `M` decides how
that is guaranteed. It implements `embassy_sync::blocking_mutex::raw::RawMutex`, a trait
with one method that runs a closure under the lock:

```rust
pub unsafe trait RawMutex {
    const INIT: Self;
    fn lock<R>(&self, f: impl FnOnce() -> R) -> R;
}
```

That lock is held only for those few instructions, never while a task waits. A task
waiting in `receive().await` has registered its waker and given the CPU back; the lock
was taken and released while it did so.

Two implementations matter on the ESP32-S3 and the ESP32-S31.

**`CriticalSectionRawMutex`** runs the closure inside `critical_section::with`, the
critical section Chapter 4 used. esp-hal provides the implementation, and because both
chips have two cores, it does two things: it masks interrupts on the current core, and
it takes a spinlock, an atomic word that holds the owning core's number, so that the
other core waits too. Nothing can interleave with the update: not an interrupt handler,
not a task on another executor, not the second core. The type is `Sync`, so a primitive
built on it can be a `static` that any part of the program uses.

**`NoopRawMutex`** runs the closure and does nothing else. That is correct only when
every user of the primitive runs on the same executor, where tasks take turns and none
can interrupt another between two instructions. The type contains a
`PhantomData<*mut ()>`, which makes it deliberately `!Sync`, and with it every primitive
built on it. Try to put one in a `static` and the compiler refuses, because a `static`
can be reached from anywhere:

```rust
static SAMPLES: Channel<NoopRawMutex, Reading, 8> = Channel::new();
// error[E0277]: `*mut ()` cannot be shared between threads safely
//   = note: shared static variables must have a type that implements `Sync`
```

So a `NoopRawMutex` primitive lives where the compiler can see that only one executor
reaches it. One place is a local variable of a single task, shared by futures that the
task runs together with `join`; this chapter's `ch06_backpressure` does that. The other
is a `StaticCell` (Chapter 5), which turns a value created at run time into a
`&'static` reference you hand to tasks on the same executor. Because the reference is
not `Send`, it cannot be handed to another executor or core.

What does `NoopRawMutex` save? A critical section on these chips is a handful of
instructions to mask interrupts and an atomic exchange, per operation. For a sensor
pipeline that sends ten messages a second, that is nothing. The book therefore uses
`CriticalSectionRawMutex` by default, everywhere, and keeps `NoopRawMutex` for the
cases where it costs no thought, like locals of one task. If a measurement on a board
ever shows the critical sections in a profile, you know where to look.

Two more names you will meet. Embassy's examples for ARM chips often use
`ThreadModeRawMutex`; embassy-sync compiles it only for Cortex-M (and with its `std`
feature), so it does not exist for these chips. And `esp-sync`, which esp-hal builds on,
has a `RawMutex` of its own that implements embassy-sync's trait with a lock per
primitive rather than one global critical section, which matters when both cores are
busy. Chapter 22 comes back to the choice when the second core and interrupt executors
run.

## Backpressure, latest values and fan-out

The behavior of each primitive under load is easiest to understand by watching it. The
program `ch06_backpressure` runs four short experiments, one after the other, inside
its `main` task. Each pairs a fast producer with a consumer that takes 100 ms over every
message, and prints the time of each step in milliseconds since the experiment started.
The producer and the consumer are two `async` blocks that the task runs together with
`join` from `embassy-futures`, which Chapter 5 introduced. Because both are futures of
one task, the primitives are local variables built on `NoopRawMutex`, exactly the case
the previous section described.

### Queued: the sender waits

The first experiment gives a queue of three to a producer that sends six numbers as
fast as it can:

```rust
/// `send` on a full queue waits: the consumer sets the producer's pace.
async fn queued() {
    // Both ends are futures of this one task, so no lock is needed: `NoopRawMutex`.
    let queue = Channel::<NoopRawMutex, u32, 3>::new();
    let start = Instant::now();
    let producer = async {
        for n in 1..=6 {
            queue.send(n).await;
            println!("queued: sent {n} at {} ms", since(start));
        }
    };
    let consumer = async {
        for _ in 1..=6 {
            let n = queue.receive().await;
            println!("queued: received {n} at {} ms", since(start));
            Timer::after(SLOW).await;
        }
    };
    join(producer, consumer).await;
}
```

The run, on either chip:

```text
queued: sent 1 at 0 ms
queued: sent 2 at 0 ms
queued: sent 3 at 0 ms
queued: received 1 at 0 ms
queued: sent 4 at 0 ms
queued: received 2 at 100 ms
queued: sent 5 at 100 ms
queued: received 3 at 200 ms
queued: sent 6 at 200 ms
queued: received 4 at 300 ms
queued: received 5 at 400 ms
queued: received 6 at 500 ms
```

The first three sends complete at once and fill the queue. The fourth waits until the
consumer takes a message out, and from then on the producer sends one message each time
the consumer takes one: it runs at the consumer's pace. Nothing is lost, and the queue
never holds more than three messages. That is backpressure, and it is the right
behavior whenever the producer can afford to slow down, as a filter that waits for its
input can.

`send` is also cancel-safe in a useful way: the message lives inside the future that
`send` returns until the channel accepts it. If you drop that future, for instance
because it lost a `select`, the message is dropped with it, and the channel is unchanged.

### Dropped: the sender refuses to wait

Some producers cannot wait. A task that copies samples out of a sensor's small hardware
FIFO must keep emptying it, or the sensor overwrites samples on its own; an interrupt
handler cannot `.await` at all. Those use `try_send`, and decide what to do with a
message that does not fit:

```rust
/// `try_send` on a full queue fails at once and hands the message back: the
/// producer keeps its pace and counts what it had to drop.
async fn dropped() {
    let queue = Channel::<NoopRawMutex, u32, 3>::new();
    let start = Instant::now();
    let producer = async {
        let mut refused = 0;
        for n in 1..=8 {
            if let Err(TrySendError::Full(n)) = queue.try_send(n) {
                refused += 1;
                println!(
                    "dropped: {n} refused at {} ms, the queue is full",
                    since(start)
                );
            }
            Timer::after_millis(30).await;
        }
        println!("dropped: {refused} of 8 refused");
    };
    let consumer = async {
        // Stop once nothing has arrived for half a second.
        while let Ok(n) =
            with_timeout(Duration::from_millis(500), queue.receive()).await
        {
            println!("dropped: received {n} at {} ms", since(start));
            Timer::after(SLOW).await;
        }
    };
    join(producer, consumer).await;
}
```

`with_timeout`, from `embassy-time`, ends the consumer's loop once nothing has arrived
for half a second. The producer offers a number every 30 ms:

```text
dropped: received 1 at 0 ms
dropped: received 2 at 100 ms
dropped: 6 refused at 150 ms, the queue is full
dropped: 7 refused at 180 ms, the queue is full
dropped: received 3 at 200 ms
dropped: 2 of 8 refused
dropped: received 4 at 300 ms
dropped: received 5 at 400 ms
dropped: received 8 at 500 ms
```

The producer kept its pace, and paid for it with two messages. What matters is that it
knows: `TrySendError::Full` hands the message back, and the program counts it. Firmware
that drops data silently is much harder to debug than firmware that reports "2 of 8
refused".

### Latest: the slow receiver skips

The third experiment sends six numbers 30 ms apart into a `Watch`:

```rust
/// A watch holds one value: a slow receiver sees the latest and skips the rest.
async fn latest() {
    let watch = Watch::<NoopRawMutex, u32, 1>::new();
    let sender = watch.sender();
    let mut receiver = watch.receiver().expect("one receiver slot");
    let start = Instant::now();
    let producer = async {
        for n in 1..=6 {
            sender.send(n);
            Timer::after_millis(30).await;
        }
    };
    let consumer = async {
        loop {
            let n = receiver.changed().await;
            println!("latest: saw {n} at {} ms", since(start));
            if n == 6 {
                break;
            }
            Timer::after(SLOW).await;
        }
    };
    join(producer, consumer).await;
}
```

```text
latest: saw 1 at 0 ms
latest: saw 4 at 100 ms
latest: saw 6 at 200 ms
```

The receiver never sees 2, 3 or 5. The sender never waited and never failed; each
`send` simply replaced the value. For a reading on a screen this is perfect, and for a
filter it would be a bug.

### Fan-out: every subscriber, unless it lags

The last experiment publishes six numbers with `publish_immediate` into a
`PubSubChannel` that holds two messages, read by a fast subscriber and a slow one:

```rust
/// Every subscriber gets every message, unless it falls behind by more than the
/// queue holds: `publish_immediate` then drops the oldest, and the slow subscriber
/// is told how many it missed.
async fn fan_out() {
    let channel = PubSubChannel::<NoopRawMutex, u32, 2, 2, 1>::new();
    let publisher = channel.publisher().expect("one publisher slot");
    let mut fast = channel.subscriber().expect("two subscriber slots");
    let mut slow = channel.subscriber().expect("two subscriber slots");
    let start = Instant::now();
    let producer = async {
        for n in 1..=6 {
            publisher.publish_immediate(n);
            Timer::after_millis(30).await;
        }
    };
    let fast_reader = async {
        while let WaitResult::Message(n) = fast.next_message().await {
            println!("fan-out: fast got {n} at {} ms", since(start));
            if n == 6 {
                break;
            }
        }
    };
    let slow_reader = async {
        loop {
            match slow.next_message().await {
                WaitResult::Lagged(missed) => {
                    println!("fan-out: slow missed {missed} at {} ms", since(start));
                }
                WaitResult::Message(n) => {
                    println!("fan-out: slow got {n} at {} ms", since(start));
                    if n == 6 {
                        break;
                    }
                    Timer::after(SLOW).await;
                }
            }
        }
    };
    join3(producer, fast_reader, slow_reader).await;
}
```

```text
fan-out: fast got 1 at 0 ms
fan-out: slow got 1 at 0 ms
fan-out: fast got 2 at 30 ms
fan-out: fast got 3 at 60 ms
fan-out: fast got 4 at 90 ms
fan-out: slow missed 1 at 100 ms
fan-out: slow got 3 at 100 ms
fan-out: fast got 5 at 120 ms
fan-out: fast got 6 at 150 ms
fan-out: slow missed 1 at 200 ms
fan-out: slow got 5 at 200 ms
fan-out: slow got 6 at 300 ms
```

The fast subscriber sees everything. At 90 ms the queue holds 2 and 3, both unread by
the slow subscriber, so publishing 4 drops 2; when the slow subscriber next asks, it is
told it missed one message, then gets 3. The same happens to 4 at 150 ms. Had the
producer used `publish(n).await` instead, it would have waited for the slow subscriber
at 90 ms, and every subscriber would have seen every message, at the slowest one's pace.

The whole output of the program is its golden file,
`code/firmware/ch06-sensor-pipeline/golden/ch06_backpressure-s31.txt`, and the S3's
differs only in the chip's name on its first line. (All runs in this chapter are
emulated: esp32sim at revision `09d66784`, on `--board none` unless a section says
otherwise, with the S3 image built with `esp-1.100`.)

### Sizing a queue

Capacities come from rates, not from guesses. If a sensor produces ten samples a second
and the consumer can stall for up to half a second, say while a display refreshes, the
queue needs at least five slots to absorb the stall without backpressure, plus a margin.
If the consumer is slower *on average* than the producer, no capacity is enough: a
bigger queue only delays the moment it fills, and adds latency until then. Then the
design has to change: a faster consumer, a slower producer, or a decision to drop.

## The pipeline

Now the Lab Monitor's first piece. Five tasks, joined by four primitives, each chosen by
the three questions:

![The tasks of ch06_sensor_pipeline and the messages between them. A channel queues raw samples for the filter, a watch publishes the latest filtered reading, a publish-subscribe channel delivers every alarm to the reporter and the status light, and a signal asks the sampler to change its rate.](../images/ch06-pipeline.svg)

- The **sampler** reads a simulated sensor every 100 ms and sends each sample to the
  filter through a `Channel`. The filter needs every sample, in order: queued delivery.
- The **filter** keeps a moving average of the last four samples and publishes each
  result in a `Watch`. Whoever looks wants the current value: latest-value delivery.
- The **checker** follows the `Watch`, raises an alarm above 28 °C and clears it below
  27 °C, and publishes each change on a `PubSubChannel`. Alarms must reach every
  interested task and must not be lost: fan-out with waiting.
- While an alarm is raised, the checker asks the sampler to sample every 50 ms, through
  a `Signal`. Only the latest request matters.
- The **reporter** prints the latest reading once a second and every alarm as it comes.
  The **status light**, a stand-in for the status ring of Chapter 12, shows red or green.

### The logic, on its own

Everything in the pipeline that is not about tasks lives in a separate crate,
`ch06-sensor-pipeline-logic`: the temperature type, the simulated sensor, the filter,
the threshold and the messages. It depends on nothing chip-specific, only on `heapless`,
so it builds for both chips and for your computer. This pattern returns in every
chapter from here on, and Chapter 10 is built on it: logic you can test with
`cargo test` in a second, and a thin firmware crate that wires it to tasks and
hardware.

Temperatures are whole numbers of hundredths of a degree:

```rust
/// A temperature in hundredths of a degree Celsius: 28.12 °C is 2812.
///
/// Whole numbers keep every chip's arithmetic identical to the host's, so a run
/// in the emulator and a test on your computer compute the same values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Temperature(i32);

impl Temperature {
    pub const fn from_centi(centi: i32) -> Self {
        Self(centi)
    }

    pub const fn centi(self) -> i32 {
        self.0
    }
}

impl fmt::Display for Temperature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        write!(f, "{sign}{}.{:02} °C", abs / 100, abs % 100)
    }
}
```

Integers rather than `f32` keep every computation identical on the host, on the Xtensa
core and on the RISC-V core, and make the console output exactly repeatable. The
`Display` implementation prints `28.12 °C`; `unsigned_abs` handles negative values,
including `i32::MIN`, without overflow.

The simulated sensor follows a profile, a lab bench whose heater warms it from 22 °C to
30 °C and lets it cool again:

```rust
/// A lab bench with a heater: 22 °C for a second, up to 30 °C over three seconds,
/// held for a second, then back to 22 °C over three seconds. Points are
/// (milliseconds, temperature), with the times strictly increasing.
pub const HEATER_PROFILE: [(u32, Temperature); 5] = [
    (0, Temperature::from_centi(2200)),
    (1000, Temperature::from_centi(2200)),
    (4000, Temperature::from_centi(3000)),
    (5000, Temperature::from_centi(3000)),
    (8000, Temperature::from_centi(2200)),
];
```

```rust
/// A sensor that follows a profile and adds noise of up to `noise` hundredths of a
/// degree either way.
#[derive(Clone, Debug)]
pub struct SimulatedSensor {
    profile: &'static [(u32, Temperature)],
    noise: i32,
    rng: XorShift32,
}

impl SimulatedSensor {
    pub const fn new(
        profile: &'static [(u32, Temperature)],
        noise: i32,
        seed: u32,
    ) -> Self {
        Self {
            profile,
            noise,
            rng: XorShift32::new(seed),
        }
    }

    /// The profile's temperature at `at_ms`, without noise: interpolated between
    /// two points, and the last point's value after the profile ends.
    pub fn true_value(&self, at_ms: u32) -> Temperature {
        let segment = self.profile.windows(2).find(|pair| at_ms < pair[1].0);
        match segment {
            Some(&[(t0, v0), (t1, v1)]) => {
                let done = i64::from(at_ms.saturating_sub(t0));
                let span = i64::from(t1 - t0);
                let delta = i64::from(v1.centi() - v0.centi());
                let step = (delta * done).checked_div(span).unwrap_or_default();
                let centi = i64::from(v0.centi()) + step;
                Temperature::from_centi(
                    i32::try_from(centi).expect("lies between two i32 temperatures"),
                )
            }
            _ => self
                .profile
                .last()
                .map(|&(_, value)| value)
                .unwrap_or_default(),
        }
    }

    /// One sample at `at_ms`: the profile's value plus noise.
    pub fn read(&mut self, at_ms: u32) -> Temperature {
        // The generator's top byte as a signed number, -128 to 127, scaled to the
        // noise amplitude.
        let [top, ..] = self.rng.next_u32().to_be_bytes();
        let unit = i32::from(i8::from_be_bytes([top]));
        let noise = unit * self.noise / 128;
        Temperature::from_centi(self.true_value(at_ms).centi() + noise)
    }
}
```

`windows(2)` walks the profile's segments, and the slice pattern
`Some(&[(t0, v0), (t1, v1)])` takes the first segment that ends after `at_ms` apart in
one step. The noise comes from xorshift32, a three-line pseudo-random generator in the
same file: its top byte, read as an `i8`, gives a number from -128 to 127, scaled to at
most 0.30 °C either way. A seeded generator makes the "noise" the same on every run and
every chip, which a golden file needs.

The filter is a moving average over a `heapless::HistoryBuf`, a ring buffer of fixed
size that overwrites its oldest entry when full:

```rust
/// The mean of the last `N` values pushed, in a fixed-size ring buffer.
#[derive(Clone, Debug, Default)]
pub struct MovingAverage<const N: usize> {
    window: HistoryBuf<i32, N>,
}

impl<const N: usize> MovingAverage<N> {
    pub const fn new() -> Self {
        Self {
            window: HistoryBuf::new(),
        }
    }

    /// Adds `value`, dropping the oldest once the window is full, and returns the
    /// mean of the window (of fewer than `N` values until it fills).
    pub fn push(&mut self, value: Temperature) -> Temperature {
        self.window.write(value.centi());
        let sum: i64 = self.window.iter().copied().map(i64::from).sum();
        let count = i64::try_from(self.window.len()).expect("a window fits in an i64");
        let mean = i32::try_from(sum / count).expect("a mean of i32 values is an i32");
        Temperature::from_centi(mean)
    }
}
```

The threshold has two limits, and the gap between them is the *hysteresis*:

```rust
/// What happened to the alarm on a new value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Raised,
    Cleared,
}

/// Raises an alarm when a value goes above one limit, and clears it only when a
/// value falls below a second, lower limit. The gap between the two is the
/// hysteresis: it keeps a noisy value near one limit from raising and clearing the
/// alarm on every sample.
#[derive(Clone, Debug)]
pub struct Threshold {
    raise_above: Temperature,
    clear_below: Temperature,
    raised: bool,
}

impl Threshold {
    pub fn new(
        raise_above: Temperature,
        clear_below: Temperature,
    ) -> Result<Self, InvalidLimits> {
        if clear_below > raise_above {
            return Err(InvalidLimits {
                raise_above,
                clear_below,
            });
        }
        Ok(Self {
            raise_above,
            clear_below,
            raised: false,
        })
    }

    /// Feeds one value, and returns the transition it caused, if any.
    pub fn update(&mut self, value: Temperature) -> Option<Transition> {
        let transition = match self.raised {
            false if value > self.raise_above => Transition::Raised,
            true if value < self.clear_below => Transition::Cleared,
            _ => return None,
        };
        self.raised = transition == Transition::Raised;
        Some(transition)
    }
}
```

With a single limit, a filtered value that hovers around 28 °C with a little noise
would raise and clear the alarm on every other sample. With two, the alarm is raised
above 28 °C and stays raised until the value drops below 27 °C. `new` refuses limits in
the wrong order with an error type that implements `Display` and `core::error::Error`.
`update` is a three-way `match` on the current state with guards, which returns early
when nothing changes.

Finally, the messages:

```rust
/// One temperature and when it was measured, in milliseconds since sampling began.
/// The sampler sends raw readings to the filter, and the filter publishes
/// smoothed ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub at_ms: u32,
    pub value: Temperature,
}

/// An alarm raised or cleared, with the reading that caused it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alarm {
    pub transition: Transition,
    pub reading: Reading,
}

/// How often the sampler measures: faster while an alarm is raised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleRate {
    Normal,
    Fast,
}
```

`SampleRate` implements `From<Transition>`, so the checker can turn "alarm raised" into
"sample fast" with `SampleRate::from(transition)`, and `period_ms` keeps the numbers in
one place. Messages are small and `Copy`: a `Reading` is eight bytes. A channel stores
its messages by value, so small messages keep its capacity cheap.

The crate's tests run on your computer, from `code/firmware`:

```sh
cargo +stable test -p ch06-sensor-pipeline-logic
```

They check the profile's interpolation, that the noise stays within its amplitude and
repeats for a seed, that the filter follows a step in four samples and smooths noise,
that the threshold raises and clears where it should and that hysteresis stops chatter,
and, end to end, that the heater profile through the filter and the threshold raises
exactly one alarm and clears it once. They pass in a fraction of a second, with no
emulator involved:

```text
test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

(Chapter 10 adds property tests to the crate, in `tests/properties.rs`, so the command
prints a second result line for those.)

The crate's first line, `#![cfg_attr(not(test), no_std)]`, is what makes that work: the
crate is `no_std` except when it is compiled as a test, where the test harness brings
`std` (and `Vec`, which the tests use freely).

### Wiring the tasks

The firmware crate, `ch06-sensor-pipeline`, declares the primitives as statics:

```rust
/// The lock every primitive below uses for its own state: a critical section,
/// safe whichever task, interrupt handler or core touches it.
type Shared = CriticalSectionRawMutex;

/// Raw samples, queued in order, from the sampler to the filter.
const SAMPLE_QUEUE: usize = 8;
static SAMPLES: Channel<Shared, Reading, SAMPLE_QUEUE> = Channel::new();

/// The latest filtered reading, for the checker and the reporter.
const READING_RECEIVERS: usize = 2;
static FILTERED: Watch<Shared, Reading, READING_RECEIVERS> = Watch::new();

/// Alarms, each delivered to every subscriber: the reporter and the status light.
const ALARM_QUEUE: usize = 4;
const ALARM_SUBSCRIBERS: usize = 2;
const ALARM_PUBLISHERS: usize = 1;
static ALARMS: PubSubChannel<
    Shared,
    Alarm,
    ALARM_QUEUE,
    ALARM_SUBSCRIBERS,
    ALARM_PUBLISHERS,
> = PubSubChannel::new();

/// The rate the sampler should switch to: only the latest request matters.
static RATE: Signal<Shared, SampleRate> = Signal::new();
```

Each capacity is a named constant, so the reason for its value sits next to it. The
statics need no `StaticCell` and no `unsafe`: `Channel::new()` and the other
constructors are `const fn`, and `CriticalSectionRawMutex` makes the types `Sync`.

The tasks do not use these statics directly. Each one receives the ends it needs as
arguments, and a few type aliases keep the signatures readable:

```rust
type SampleSender = channel::Sender<'static, Shared, Reading, SAMPLE_QUEUE>;
type SampleReceiver = channel::Receiver<'static, Shared, Reading, SAMPLE_QUEUE>;
type ReadingSender = watch::Sender<'static, Shared, Reading, READING_RECEIVERS>;
type ReadingReceiver = watch::Receiver<'static, Shared, Reading, READING_RECEIVERS>;
type AlarmPublisher = pubsub::Publisher<
    'static,
    Shared,
    Alarm,
    ALARM_QUEUE,
    ALARM_SUBSCRIBERS,
    ALARM_PUBLISHERS,
>;
type AlarmSubscriber = pubsub::Subscriber<
    'static,
    Shared,
    Alarm,
    ALARM_QUEUE,
    ALARM_SUBSCRIBERS,
    ALARM_PUBLISHERS,
>;
type RateSignal = &'static Signal<Shared, SampleRate>;
```

Passing handles costs nothing, since each is a reference, and it makes the wiring
visible in one place, `main`. A task's signature says what it consumes and what it
produces, and the only way to give a task another input is to change that signature.

### The tasks

The sampler:

```rust
/// Reads the sensor on every tick and queues the sample for the filter. A new rate
/// from the checker restarts the ticker with the new period.
#[embassy_executor::task]
async fn sampler(mut sensor: SimulatedSensor, samples: SampleSender, rate: RateSignal) {
    let mut period_ms = SampleRate::Normal.period_ms();
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(period_ms)));
    let mut at_ms = 0;
    loop {
        // `select` polls in order: the rare rate change first, so that a ticker
        // that is always ready cannot hide it.
        match select(rate.wait(), ticker.next()).await {
            Either::First(new_rate) => {
                period_ms = new_rate.period_ms();
                ticker = Ticker::every(Duration::from_millis(u64::from(period_ms)));
                println!("sampler: every {period_ms} ms after {at_ms} ms");
            }
            Either::Second(()) => {
                at_ms += period_ms;
                let sample = Reading {
                    at_ms,
                    value: sensor.read(at_ms),
                };
                // Waits while the queue is full: backpressure from the filter.
                samples.send(sample).await;
            }
        }
    }
}
```

It waits for whichever comes first, its next tick or a new rate, with `select` from
Chapter 5. The order of the two arguments matters, and the comment says why. `select`
polls its futures in order, and returns the first that is ready. Normally the ticker is
ready only at its tick, and the order makes no difference. But if the sampler falls
behind, because `send` waited on a full queue, the `Ticker` catches up by being ready at
once for every tick it missed, and with the ticker first, a rate change would never win.
The first version of this program had the ticker first, and Exercise 1 shows what
happened. Both futures are safe to drop: neither `Signal::wait` nor `Ticker::next`
consumes anything until it completes, which is what makes them safe to race.

The sampler keeps its own notion of time, `at_ms`, advanced by the period on every
tick. The sensor is read "at" that time, so the samples are the same on every chip and
every run, whatever else the CPU was doing.

The filter is four lines of work:

```rust
/// Smooths every sample and publishes the result as the latest reading.
#[embassy_executor::task]
async fn filter(samples: SampleReceiver, filtered: ReadingSender) {
    let mut average = MovingAverage::<4>::new();
    loop {
        let sample = samples.receive().await;
        let value = average.push(sample.value);
        filtered.send(Reading { value, ..sample });
    }
}
```

`Reading { value, ..sample }` is struct-update syntax: a copy of the sample with a new
value. `send` on a `Watch` never waits.

The checker follows the `Watch` with `changed().await`:

```rust
/// Watches the filtered value, publishes every alarm transition, and asks the
/// sampler to sample faster while an alarm is raised.
#[embassy_executor::task]
async fn checker(
    mut threshold: Threshold,
    mut filtered: ReadingReceiver,
    alarms: AlarmPublisher,
    rate: RateSignal,
) {
    loop {
        let reading = filtered.changed().await;
        if let Some(transition) = threshold.update(reading.value) {
            rate.signal(SampleRate::from(transition));
            // An alarm must not be lost: wait for room rather than drop it.
            alarms
                .publish(Alarm {
                    transition,
                    reading,
                })
                .await;
        }
    }
}
```

Should the checker get every filtered value through a queue instead? It could, but the
threshold is a question about the current temperature, and a checker that fell behind
would rather judge the newest value than work through stale ones. If it does fall
behind, it skips values; with filtered data that changes slowly, that is harmless. The
alarm itself is the opposite case: it is published with `publish(...).await`, which
waits for room rather than drop an alarm.

The reporter waits for two things at once: its once-a-second tick, and the next alarm.

```rust
/// Once a second, prints the latest reading; in between, prints every alarm as it
/// arrives, and says so if it missed any.
#[embassy_executor::task]
async fn reporter(mut filtered: ReadingReceiver, mut alarms: AlarmSubscriber) {
    let mut ticker = Ticker::every(Duration::from_secs(1));
    loop {
        match select(ticker.next(), alarms.next_message()).await {
            Either::First(()) => match filtered.try_changed() {
                Some(reading) => println!("reporter: {reading}"),
                None => println!("reporter: no new reading"),
            },
            Either::Second(WaitResult::Message(alarm)) => println!("reporter: {alarm}"),
            Either::Second(WaitResult::Lagged(missed)) => {
                println!("reporter: missed {missed} alarms");
            }
        }
    }
}
```

On the tick it calls `try_changed`, which returns a reading only if one arrived since
the last report; if the pipeline upstream had stalled, the reporter would say "no new
reading" instead of repeating an old value as if it were fresh. An alarm is printed as
it comes, and a `Lagged` result is reported rather than ignored.

The status light only cares about the current state, so it uses `next_message_pure`,
which skips lag reports:

```rust
/// A stand-in for the Lab Monitor's status light (Chapter 12): it only needs to know
/// whether an alarm is raised.
#[embassy_executor::task]
async fn status_light(mut alarms: AlarmSubscriber) {
    loop {
        let alarm = alarms.next_message_pure().await;
        let color = match alarm.transition {
            Transition::Raised => "red",
            Transition::Cleared => "green",
        };
        println!("status: {color}");
    }
}
```

### Starting it

`main` starts esp-rtos as in Chapter 5, then creates every receiving end before it
spawns anything:

```rust
let threshold = Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
println!(
    "ch06_sensor_pipeline on the {}: alarm above {}, cleared below {}",
    esp_hal::chip!(),
    threshold.raise_above(),
    threshold.clear_below()
);

// Every receiving end exists before the first message is sent: a subscriber
// sees only what is published after it subscribed.
let reading_to_checker = FILTERED.receiver().expect("a slot for the checker");
let reading_to_reporter = FILTERED.receiver().expect("a slot for the reporter");
let alarms_out = ALARMS.publisher().expect("one publisher slot");
let alarms_to_reporter = ALARMS.subscriber().expect("a slot for the reporter");
let alarms_to_status = ALARMS.subscriber().expect("a slot for the status light");

let sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
spawner.spawn(sampler(sensor, SAMPLES.sender(), &RATE).expect("one sampler"));
spawner.spawn(filter(SAMPLES.receiver(), FILTERED.sender()).expect("one filter"));
spawner.spawn(
    checker(threshold, reading_to_checker, alarms_out, &RATE).expect("one checker"),
);
spawner.spawn(
    reporter(reading_to_reporter, alarms_to_reporter).expect("one reporter"),
);
spawner.spawn(status_light(alarms_to_status).expect("one status light"));
```

The order is not cosmetic. A subscriber sees only what is published after it
subscribed, and a message published with no subscriber at all is discarded. If the
status light subscribed inside its own task, after the checker had already published,
it would miss that alarm, and nothing would tell you. Creating the receivers in `main`,
before the first task runs, rules that out. It also moves every capacity failure to
start-up: if `ALARM_SUBSCRIBERS` were one too small, the `expect` would stop the program
in its first millisecond with a message that names the missing slot, instead of a task
finding out an hour later. (Exercise 2 does exactly that.)

`main` itself then sleeps for 9.5 seconds and prints the last line. Its task ends there,
and the other tasks keep running.

### What it prints

```sh
tools/fw.py s3 run -p ch06-sensor-pipeline --bin ch06_sensor_pipeline -- \
    --exit-on "ch06_sensor_pipeline: done" --max-seconds 15
```

The program's lines, which are its golden file:

```text
ch06_sensor_pipeline on the esp32s3: alarm above 28.00 °C, cleared below 27.00 °C
reporter: 22.12 °C (sampled at 900 ms)
reporter: 24.02 °C (sampled at 1900 ms)
reporter: 26.61 °C (sampled at 2900 ms)
reporter: alarm raised at 28.11 °C (sampled at 3400 ms)
status: red
sampler: every 50 ms after 3400 ms
reporter: 29.57 °C (sampled at 3950 ms)
reporter: 29.94 °C (sampled at 4950 ms)
reporter: 27.66 °C (sampled at 5950 ms)
status: green
reporter: alarm cleared at 26.91 °C (sampled at 6200 ms)
sampler: every 100 ms after 6200 ms
reporter: 25.31 °C (sampled at 6900 ms)
reporter: 22.73 °C (sampled at 7900 ms)
reporter: 22.07 °C (sampled at 8900 ms)
ch06_sensor_pipeline: done
```

Read it as a timeline. The reporter's first line, one second in, shows the sample taken
at 900 ms, not at 1000 ms. At 1000 ms both the sampler's tenth tick and the reporter's
first tick are due; the executor runs the reporter before the filter has handled the
new sample, so the latest reading at that instant is still the one from 900 ms. A
latest-value primitive gives you the newest value that exists *when you look*, which is
not always the newest sample.

The filtered temperature crosses 28 °C with the sample at 3400 ms. Within the same
millisecond the checker publishes the alarm, the reporter and the status light both
print it, and the sampler switches to 50 ms; the next reports show samples at 3950 and
4950 ms, on the faster grid. The alarm clears with the sample at 6200 ms, at 26.91 °C,
below the lower limit, and the sampler slows down again. Between 28 and 27 °C on the way
down, around 5950 ms, the alarm stayed raised: that is the hysteresis at work.

The S31's output is the same line for line, except for the chip's name. Every time in
it is computed from the program's own counters or measured relative to its own start,
so neither the different moments at which the two chips start their clocks (Chapter 5)
nor anything else about the chip shows up. That makes it a good golden file: Chapter 10
boots this program from a Rust test and checks, among other lines, `reporter: alarm
raised at 28.11 °C (sampled at 3400 ms)`.

> [!NOTE]
> **S31:** `ch06_sensor_pipeline` and `ch06_backpressure` run on both chips, from the
> same source, and print the same lines. Neither touches a peripheral other than the
> timer esp-rtos uses, which esp32sim models on the S31 since its pull request #392.

### What it costs

The primitives are statics, so their size is in the ELF's symbol table.
`xtensa-esp32s3-elf-nm -C -S --size-sort` lists them, as it listed Chapter 5's task
pools; on both chips they are the same size:

| Static | Type | Bytes |
| --- | --- | --- |
| `SAMPLES` | `Channel` of eight `Reading`s | 96 |
| `ALARMS` | `PubSubChannel` of four `Alarm`s | 136 |
| `FILTERED` | `Watch` of one `Reading` | 56 |
| `RATE` | `Signal` of one `SampleRate` | 12 |

Three hundred bytes for all of the pipeline's messaging, fixed at link time. The five
tasks' pools (Chapter 5) sit beside them in the same list, from 88 to 136 bytes each.

## One bus, several drivers

The pipeline's sensor is simulated. Chapter 9 replaces it with real ones on I²C, and
the first problem it meets is ownership. An I²C bus is one peripheral, `I2C0`, and
esp-hal's driver for it, `I2c`, is one value. A temperature sensor's driver wants to own
a bus, and so does a humidity sensor's, and Rust will not let two tasks own one value.

The answer is the async `Mutex`. Put the bus driver inside a mutex, give each sensor a
small device type that holds a reference to the mutex, and have that device lock the
bus for each transaction. `embassy-embedded-hal` 0.6.0 provides that device:
`shared_bus::asynch::i2c::I2cDevice`. It implements the `I2c` trait of
`embedded-hal-async`, the same trait the bus driver implements, so a sensor driver
written against the trait cannot tell a shared bus from a bus of its own.

This preview runs on esp32sim's `custom` board, a bare S3 with the parts you name on the
command line: a TMP102 thermometer at address 0x48 and an AHT20 temperature and humidity
sensor at 0x38, both on bus 0. The program is `ch06_shared_bus`:

```rust
/// The bus: one I²C driver behind an async mutex, in a static made at run time.
type Bus = Mutex<CriticalSectionRawMutex, I2c<'static, Async>>;
/// One sensor's view of the bus: it locks the mutex for each transaction.
type Device = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;

static BUS: StaticCell<Bus> = StaticCell::new();
```

```rust
let i2c = I2c::new(peripherals.I2C0, Config::default())
    .expect("the default configuration is valid")
    .with_sda(peripherals.GPIO8)
    .with_scl(peripherals.GPIO9)
    .into_async();
let bus: &'static Bus = BUS.init(Mutex::new(i2c));

let start = Instant::now();
spawner.spawn(thermometer(I2cDevice::new(bus), start).expect("one thermometer"));
spawner.spawn(hygrometer(I2cDevice::new(bus), start).expect("one hygrometer"));
```

The bus is configured once, with esp-hal's default of 100 kHz, on GPIO 8 and 9, and
moved into a mutex in a `StaticCell`, since `I2c::new` runs at start-up and cannot be
a `const`. Each task gets its own `I2cDevice` over the same `&'static` mutex.

The thermometer reads the TMP102's temperature register every 250 ms:

```rust
/// Reads the TMP102's temperature register four times, every 250 ms.
#[embassy_executor::task]
async fn thermometer(mut bus: Device, start: Instant) {
    let mut ticker = Ticker::every(Duration::from_millis(250));
    for _ in 0..4 {
        ticker.next().await;
        let mut raw = [0; 2];
        match bus.write_read(TMP102, &[0x00], &mut raw).await {
            // A 12-bit two's complement value in the top bits, 0.0625 °C a step.
            Ok(()) => {
                let steps = i32::from(i16::from_be_bytes(raw) >> 4);
                let temperature = Temperature::from_centi(steps * 625 / 100);
                println!("tmp102: {temperature} at {} ms", since(start));
            }
            Err(error) => println!("tmp102: {error:?}"),
        }
    }
}
```

The AHT20 works differently: you send it a command to start a measurement, wait 80 ms
while it converts, and then read the result. While it converts, it needs nothing from
the bus:

```rust
/// Starts an AHT20 measurement, waits the 80 ms the datasheet gives it, and reads
/// the result; twice, 500 ms apart. The bus is free while it waits.
#[embassy_executor::task]
async fn hygrometer(mut bus: Device, start: Instant) {
    Timer::after_millis(200).await;
    for _ in 0..2 {
        if let Err(error) = bus.write(AHT20, &[0xac, 0x33, 0x00]).await {
            println!("aht20: {error:?}");
            return;
        }
        println!("aht20: measuring from {} ms", since(start));
        Timer::after_millis(80).await;
        // A status byte, 20 bits of humidity, 20 bits of temperature and a CRC,
        // which Chapter 9's driver checks.
        let mut frame = [0; 7];
        match bus.read(AHT20, &mut frame).await {
            Ok(()) => {
                let [_, h0, h1, mixed, t1, t2, _] = frame.map(u32::from);
                let humidity = (h0 << 12) | (h1 << 4) | (mixed >> 4);
                let temperature = ((mixed & 0x0f) << 16) | (t1 << 8) | t2;
                // Both are fractions of 2^20: of 100 % and of 200 °C from -50 °C.
                let per_mille = u64::from(humidity) * 1000 / (1 << 20);
                let centi = i64::from(temperature) * 20_000 / (1 << 20) - 5_000;
                let temperature = Temperature::from_centi(
                    i32::try_from(centi).expect("between -50 and 150 °C"),
                );
                println!(
                    "aht20: {temperature}, {}.{} % humidity at {} ms",
                    per_mille / 10,
                    per_mille % 10,
                    since(start)
                );
            }
            Err(error) => println!("aht20: {error:?}"),
        }
        Timer::after_millis(420).await;
    }
}
```

`frame.map(u32::from)` widens the seven bytes losslessly, and one slice pattern names
the ones that matter. These are not drivers yet: they skip the AHT20's calibration
check and its CRC, and neither has an error type of its own. Chapter 9 writes the TMP102
driver properly and uses crates for the others.

Run it on the S3:

```sh
tools/fw.py s3 run -p ch06-sensor-pipeline --bin ch06_shared_bus -- \
    --board custom --device 0:0x48:tmp102 --device 0:0x38:aht20 \
    --exit-on "ch06_shared_bus: done" --max-seconds 5
```

```text
ch06_shared_bus on the esp32s3
aht20: measuring from 200 ms
tmp102: 25.00 °C at 250 ms
aht20: 25.00 °C, 50.0 % humidity at 281 ms
tmp102: 25.00 °C at 500 ms
aht20: measuring from 701 ms
tmp102: 25.00 °C at 750 ms
aht20: 25.00 °C, 50.0 % humidity at 782 ms
tmp102: 25.00 °C at 1000 ms
ch06_shared_bus: done
```

The AHT20 starts a measurement at 200 ms. At 250 ms, in the middle of its conversion,
the thermometer takes the bus and reads; at 281 ms the AHT20 takes it back and reads its
result. The bus is locked for one transaction at a time, not for the 80 ms of a
measurement, so neither task waits for the other's sensor, only for the bus. The AHT20's
times creep by a millisecond each round: each transaction takes time on the wire at
100 kHz, and the task's timers start after it. The emulated models answer with fixed
values (25 °C and 50 % humidity here), so do not expect the numbers to change.

`embassy-embedded-hal` has the same for SPI, `shared_bus::asynch::spi::SpiDevice`,
which also drives a chip-select pin per device, and both have a `WithConfig` variant
for devices that need different bus settings, such as a slower clock.

> [!NOTE]
> **Emulator:** the `custom` board, and its `--device` option, exist for the S3 only:
> esp32sim describes it as a bare S3 with the parts you wire on it. The spec is
> `BUS:ADDR:MODEL`, with bus 0 or 1 and an address from 0x08 to 0x77, and the emulator
> refuses two devices at one address on one bus. On the S31, the Mosaico board's own I²C
> sensors are Chapter 9's subject, which is why `ch06_shared_bus` names `chips=s3` in
> its harness line.

## Designing firmware as tasks and messages

Step back from the code and look at the shape. Each task owns its state: the filter's
window lives in the filter, the threshold's state in the checker, and no other task can
reach them, because no other task has a reference to them. Tasks influence each other
only by sending messages, and each kind of message travels through a primitive chosen
for its semantics. That is the *actor* model, which you may know from Erlang, Akka or
Rust's actix: an actor is a piece of state with a mailbox, and it changes only in
response to the messages it receives.

Embassy's version is stricter, in ways that suit a microcontroller:

- **Every mailbox is bounded.** An actor framework on a server typically gives each actor
  an unbounded mailbox, and a slow actor shows up as growing memory. Here a slow task
  shows up as a full queue, at a capacity you chose, and the sender's code says what
  happens then.
- **Every task exists at compile time.** There is no spawning an actor per request. The
  tasks and their pools are statics, and so are the queues between them. The firmware's
  whole message graph is in `main`, and its memory is in the link map.
- **There is no supervisor.** In Erlang, a crashed actor is restarted by its
  supervisor. Here a panic stops the chip (Chapter 7 shows what it prints), and a
  watchdog that resets it is Chapter 23's subject. Design so that tasks do not fail:
  errors are values, passed on as messages like anything else.

A message broker on a server, such as RabbitMQ or Kafka, offers delivery choices that
map onto the same table: a work queue (one consumer per message, like `Channel`), a
fan-out exchange or topic (every subscriber, like `PubSubChannel`), and compacted
topics that keep the latest value per key (like `Watch`). What firmware gives up is
persistence and delivery across machines; what it gains is that every message costs a
copy of a few bytes and no system call.

A few rules of thumb follow from this chapter:

- **Draw the graph first.** Tasks are nodes, primitives are edges, and each edge gets a
  label: queued, latest or fan-out, and what happens when it is full. The diagram above
  is that drawing for the pipeline.
- **Decide what may be lost.** If a message must not be lost, its sender must be able to
  wait (`send().await`, `publish().await`). If its sender cannot wait, it must count what
  it drops. If only the latest value matters, use a `Watch` or a `Signal` and let the
  old values go.
- **One owner per resource.** A peripheral belongs to one task, or sits behind one
  mutex. When several tasks need a sensor's readings, one task owns the sensor and
  publishes; the others subscribe.
- **Create receivers before senders send.** In `main`, before spawning.

Is a shared `Mutex` ever simpler than a message? Yes: for a resource that several tasks
use in turn and that has no owner of its own, such as a bus, or a configuration that
many tasks read and one rarely changes. A mutex hides a design problem when a task holds
it for long, for instance across a slow sensor's conversion, or when two tasks each hold
one mutex and wait for the other's. If you find yourself holding a lock across a long
`.await`, a task that owns the resource and receives requests is usually the better
design.

## Putting it together: the Lab Monitor's first pipeline

The chapter's crate holds three programs, and its logic crate the tests:

| Program | Chips | What it shows |
| --- | --- | --- |
| `ch06_sensor_pipeline` | S3, S31 | the pipeline: `Channel`, `Watch`, `PubSubChannel`, `Signal` |
| `ch06_backpressure` | S3, S31 | each primitive under a slow consumer |
| `ch06_shared_bus` | S3 (`custom`) | two sensor tasks on one I²C bus behind an async `Mutex` |

Run all of them, on every chip each names, and the logic crate's tests, with one
command from the repository's root:

```sh
tools/run_examples.py --only ch06 --tests
```

```text
PASS  emulate    s3  ch06-sensor-pipeline/ch06_sensor_pipeline            0.4s  matches ch06_sensor_pipeline-s3.txt
PASS  emulate    s31 ch06-sensor-pipeline/ch06_sensor_pipeline            2.2s  matches ch06_sensor_pipeline-s31.txt
PASS  emulate    s3  ch06-sensor-pipeline/ch06_backpressure               0.4s  matches ch06_backpressure-s3.txt
PASS  emulate    s31 ch06-sensor-pipeline/ch06_backpressure               0.7s  matches ch06_backpressure-s31.txt
PASS  emulate    s3  ch06-sensor-pipeline/ch06_shared_bus                 0.7s  matches ch06_shared_bus-s3.txt
PASS  tests      host ch06-sensor-pipeline-logic       test result: ok. 17 passed; ...
```

(The last line is shortened; the times are wall time on the author's laptop.)

This pipeline is the Lab Monitor's skeleton, and later chapters change its ends, not
its middle. Chapter 9 replaces the simulated sensor with a driver for a real one; the
sampler's `send` stays the same. Chapter 11 folds the pipeline into one sampler task
that feeds the first screen through a `Watch`. Chapter 12 turns the status light into
a ring of LEDs. Chapters 18 and 19 send the readings over the network, Chapter 19
through a `PubSubChannel` with a subscriber per client. None of these changes
`MovingAverage` or `Threshold`, which is the point of keeping the logic in its own
crate and building the firmware from tasks and messages.

## On a board

Nothing in `ch06_sensor_pipeline` or `ch06_backpressure` depends on the board: flash
either one to any ESP32-S3 or ESP32-S31 board as in Chapter 1, and you should see the
same lines. Times that a program measures on the clock, as `ch06_backpressure` does,
may come a millisecond or two later, because a real core takes longer over each step
than esp32sim's one cycle per instruction (Chapter 7). The order of lines due at the same millisecond, such
as the reporter's first line, comes from the executor, not from the emulator, so it
should match too; if it does not, that is worth a report.

For `ch06_shared_bus` you need a TMP102 and an AHT20 breakout on one I²C bus: SDA to
GPIO 8, SCL to GPIO 9, power from 3.3 V, and pull-up resistors on SDA and SCL, which
most breakouts carry. Real sensors give real values, a few tenths of a degree apart
from each other. Watch for two things the emulator does not show you: a sensor that
does not answer at all (wrong address, missing pull-ups), which shows up as an
acknowledge error in the task's output, and the AHT20's status byte, which on silicon
can report that the sensor needs calibration after power-up. Chapter 9's driver checks
it; this preview does not.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I),
> `ch06_sensor_pipeline` printed the same lines as in esp32sim, in the same order and
> with the same timestamps. `ch06_backpressure` printed the same lines in the same
> order, each a millisecond or two later. `ch06_shared_bus` had no sensors on its bus,
> so both tasks reported `I2c(AcknowledgeCheckFailed(Address))`, the error this
> section describes for a sensor that does not answer.

## Common pitfalls

- **A subscriber that never reads.** A `PubSubChannel` keeps every message until every
  subscriber has read it. A subscriber that was created and then forgotten, or whose
  task stopped, fills the queue, and from then on `publish().await` waits forever.
  Drop subscribers you do not use; their slots, and their unread messages, are freed.
- **Publishing before anyone subscribed.** A message published with no subscribers is
  discarded, silently. Create subscribers before the first publish.
- **Two waiters on one `Signal`.** A `Signal` has room for one waiting task. Use a
  `Watch` for several.
- **`NoopRawMutex` in a `static`.** The compiler refuses it with E0277, "`*mut ()`
  cannot be shared between threads safely". Use `CriticalSectionRawMutex`, or keep the
  primitive local to one executor.
- **A ready future that hides another in `select`.** `select` polls in order, and a
  `Ticker` that has fallen behind is ready at once. Put the rare future first, or check
  it with `try_take` and friends on every round.
- **A `Watch` for something that must not be lost.** A receiver that is slow skips
  values. Commands and events belong in a `Channel` or a `PubSubChannel`.
- **Queues sized by hope.** If the consumer is slower on average than the producer, no
  capacity helps. Measure the rates, then size for the longest stall.
- **Holding the bus across a wait.** With a shared bus, lock it for transactions, not for
  a sensor's whole measurement. `I2cDevice` does this for you; code that locks the
  mutex itself must do the same.

## Summary

- Every message between tasks answers three questions: every value or the latest, what
  the sender does when the receiver is behind, and how many receivers there are.
- `Channel` queues messages for one receiver each; `send` waits when full (backpressure)
  and `try_send` hands the message back. `Signal` keeps the latest value for one waiter;
  `Watch` keeps it for up to `N` receivers, each of which skips what it was too slow to
  see. `PubSubChannel` delivers every message to every subscriber, and its publisher
  either waits for the slowest or drops the oldest and reports `Lagged`. The async
  `Mutex` guards a resource across `.await`.
- Every primitive has a fixed capacity in its type and no allocator. As statics, the
  pipeline's four cost 300 bytes of RAM on both chips.
- The raw mutex `M` protects each primitive's bookkeeping. `CriticalSectionRawMutex` is
  safe everywhere and is the book's default; `NoopRawMutex` is for primitives that
  provably stay on one executor, and the compiler keeps it out of statics.
- Firmware built as tasks and messages is the actor model with bounded mailboxes and a
  static graph. Draw the graph, decide what may be lost, give every resource one owner,
  and create receivers before anyone sends.
- Logic that does not need the chip goes in a `no_std` crate tested on the host; the
  firmware wires it to tasks. The pipeline prints the same deterministic lines on both
  chips, ready for Chapter 10's golden tests.
- Several drivers share one bus through an async mutex and `embassy-embedded-hal`'s
  `I2cDevice`, which locks the bus per transaction (Chapter 9).

## Exercises

1. **A slow filter.** Add `Timer::after_millis(150).await;` to the filter's loop, right
   after `samples.receive().await`, and run `ch06_sensor_pipeline` on the S31. Which
   task feels the backpressure, and how far behind real time does the reporter's last
   reading fall? Then move `ticker.next()` back in front of `rate.wait()` in the
   sampler's `select`, run it again, and find the line that disappears. Explain both
   with what you know about `Ticker` and `select`.
   *Hint:* in the author's run, the reporter at 9 s showed a sample from 5150 ms, and
   the sampler switched to 50 ms only after its sample at 4400 ms, a second of samples
   after the one that raised the alarm.

2. **A third receiver.** A display task, like the one behind Chapter 11's first
   screen, would follow `FILTERED` too. Before changing `READING_RECEIVERS`, add
   `let display = FILTERED.receiver().expect("a slot for the display");` to `main`,
   next to the other receivers, and run the program. Read the panic message, then fix
   the program by raising the capacity, and print the display's readings from a new
   task.
   *Hint:* the panic comes from your own `expect`, in the first millisecond; esp-backtrace
   prints it (Chapter 7 explains the rest of its output).

3. **Two thermometers.** Add a second TMP102 at 0x49 to `ch06_shared_bus`
   (`--device 0:0x49:tmp102`). Give the `thermometer` task an `address: u8` argument and
   `#[embassy_executor::task(pool_size = 2)]`, and spawn it twice. Why does the second
   thermometer report its readings one millisecond after the first?
   *Hint:* both tasks wake on the same tick; what does the second one wait for, and how
   long does a two-byte register read take at 100 kHz?

4. **Remove the lock.** Change `type Shared = CriticalSectionRawMutex;` in
   `ch06_sensor_pipeline` to `embassy_sync::blocking_mutex::raw::NoopRawMutex` and
   build it. How many errors do you get, and why exactly that many? Then sketch how you
   would make the program compile with `NoopRawMutex` anyway, and say what you would
   give up.
   *Hint:* count the statics that use `Shared`; `StaticCell` makes a `&'static`
   reference to a value created at run time.

5. **A low alarm.** The Lab Monitor should also warn when the bench gets too cold. Extend
   `Threshold` in the logic crate with a low limit and its own hysteresis, add a
   `Transition` for it, and write the tests first: a value that falls below the low
   limit, one that hovers just above it, and a reversed pair of limits. Then change the
   heater profile so that the run dips below 20 °C at its end, and check the new alarm
   in the emulator on both chips.
   *Hint:* `cargo +stable test -p ch06-sensor-pipeline-logic` runs the tests in a
   second; the `match` in `update` needs a third state, so consider an `enum` for it
   instead of the `bool`.
