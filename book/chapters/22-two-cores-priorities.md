# Chapter 22 · Two Cores and Priorities

At the end of Chapter 19 the Lab Monitor had a problem you could measure. While it
opened a TLS connection, a task that wanted to run every 10 ms woke up to 256 ms late on
the emulated S3 and 100 ms late on the S31. A display loop on the same executor would
freeze for a quarter of a second, and the dashboard's clock would stop, then jump.
Nothing was broken. The handshake computes for a long time without returning to the
executor, and on a cooperative executor a task that does not yield holds every other
task back. Chapter 5 said async tasks are cheap because they cooperate. This chapter is
about what to do when one of them cannot.

Both chips offer two answers. The first is priority: run the work that must be on time
in an executor driven by an interrupt, so that it preempts the ordinary executor
whenever it has something to do, as an interrupt handler preempts the main loop. The
second is parallelism: the S3 and the S31 have two cores each, and the second can run
an executor of its own. You will measure the problem first, with a display loop that
reports every frame that woke late, then fix it both ways and compare.

Two cores bring their own questions. Data shared between them needs a lock that works
across cores, a channel needs the right kind of mutex, and a flash write must pause the
other core. The emulator runs the two cores in turn, not at the same time, so the
chapter also says what it can tell you about two cores and what it cannot.

**In this chapter you will learn:**

- why a long computation on a cooperative executor delays every other task, and how to
  measure the delay in emulated time
- how esp-rtos's interrupt executors run tasks at a hardware priority
- how to hand drivers to another executor when async drivers are not `Send`
- how to start the second core and run an executor on it, and how busy each core is
- how to share data and channels between cores and priorities safely
- how to choose between a priority and a core for a given task
- what the emulator's interleaving of two cores shows and what it hides

## What runs where

Every run in this chapter is emulated, in esp32sim 0.5.0, on the bare module
(`--board none`).

| Program | ESP32-S3 | ESP32-S31 | What it shows |
| --- | --- | --- | --- |
| `ch22_late_frames` | yes | yes | late frames during a handshake, and an interrupt executor that has none |
| `ch22_split_cores` | yes | yes | the display loop on the second core, and how busy each core is |
| `ch22_shared` | yes | yes | one counter, two cores, three ways to add to it |

Everything in this chapter works the same on both chips. The S3's two cores are Xtensa
LX7s and the S31's are RISC-V, but esp-hal and esp-rtos give them the same API, and
esp32sim runs two cores on both. Trial T9 checked that before this chapter was written
(`code/firmware/trials/t9-cores`).

Two crates hold the code:

- `ch22-cores-logic` has no chip in it: a frame clock that tells which frames came late,
  the share of time an executor is busy, and the elliptic-curve work of a TLS handshake
  without its network. Its tests run on your computer.
- `ch22-cores` is the firmware: a meter that measures an executor's load, shared by the
  three programs.

The tests that run the programs in the emulator are in
`code/host/firmware-tests/tests/ch22_cores.rs`.

One crate is new, the elliptic-curve arithmetic itself:

```toml
# Two cores and priorities (Chapter 22). p256 is the curve of Chapter 19's TLS
# handshakes, from the crate embedded-tls computes with: here it is the
# handshake's work without the network.
p256 = { version = "0.13.2", default-features = false, features = ["ecdh", "ecdsa"] }
```

## Late frames

Start with the problem, measured. A display loop wants to wake every 33 ms, 30 frames a
second, and draw. If a frame comes a couple of milliseconds late nobody notices; if it
comes a hundred milliseconds late, an animation stutters and a clock skips a second.
So the first thing you need is a loop that knows when it should have woken and says
when it did not.

### A frame clock

embassy-time's `Ticker` keeps a schedule: each deadline is the previous deadline plus
the period, not the time the loop last woke plus the period. That matters here. A loop
that is held up for 300 ms does not lose those frames; when it gets to run again, every
deadline in the past has already passed, so `ticker.next()` returns at once for each of
them, and the loop runs the missed frames back to back. Each one is a little less late
than the one before, until the loop has caught up.

`FrameClock` keeps the same schedule, so it knows what each wake-up was due:

```rust
/// The schedule of a loop that runs once every `period_us`, kept as
/// embassy-time's `Ticker` keeps it: each deadline is the previous one plus the
/// period. A loop that was held up therefore wakes for every frame it missed,
/// one right after the other, each a little less late than the one before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameClock {
    period_us: u64,
    late_after_us: u64,
    due_us: u64,
    report: Report,
}

/// What a [`FrameClock`] has seen so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub frames: u32,
    /// Frames that woke more than the clock's tolerance after their deadline.
    pub late: u32,
    /// The latest any frame woke, in microseconds.
    pub worst_us: u64,
}

impl FrameClock {
    /// A loop that starts at `start_us`, whose first frame is due one period
    /// later. A frame that wakes more than `late_after_us` after its deadline
    /// counts as late.
    #[must_use]
    pub const fn new(start_us: u64, period_us: u64, late_after_us: u64) -> Self {
        Self {
            period_us,
            late_after_us,
            due_us: start_us + period_us,
            report: Report {
                frames: 0,
                late: 0,
                worst_us: 0,
            },
        }
    }

    /// The loop woke at `now_us` for its next frame. Returns how late the frame
    /// was, in microseconds, if it was late.
    pub fn woke(&mut self, now_us: u64) -> Option<u64> {
        let late_us = now_us.saturating_sub(self.due_us);
        self.due_us += self.period_us;
        self.report.frames += 1;
        self.report.worst_us = self.report.worst_us.max(late_us);
        if late_us > self.late_after_us {
            self.report.late += 1;
            Some(late_us)
        } else {
            None
        }
    }

    #[must_use]
    pub const fn report(&self) -> Report {
        self.report
    }
}
```

It takes plain microseconds, not `Instant`s, so it runs on your computer, and its tests
describe the catch-up exactly:

```rust
#[test]
fn frames_on_time_are_not_late() {
    let mut clock = FrameClock::new(0, 33_000, 2_000);
    for frame in 1..=10 {
        assert_eq!(clock.woke(frame * 33_000 + 150), None);
    }
    let report = clock.report();
    assert_eq!((report.frames, report.late, report.worst_us), (10, 0, 150));
}

#[test]
fn a_stall_makes_every_missed_frame_late_in_turn() {
    // Due at 33, 66, 99 and 132 ms; held up until 120 ms, the loop wakes
    // for the first three in a burst, then is on time again.
    let mut clock = FrameClock::new(0, 33_000, 2_000);
    let late: [_; 4] = [120_000, 120_100, 120_200, 132_050].map(|t| clock.woke(t));
    assert_eq!(late, [Some(87_000), Some(54_100), Some(21_200), None]);
    assert_eq!(clock.report().late, 3);
    assert_eq!(clock.report().worst_us, 87_000);
}
```

The second test is the shape you will see in the emulator in a moment: a stall, then a
burst of late frames, each one period less late than the last.

The tolerance, 2 ms, decides what counts as late. Waking from a timer always takes a
few microseconds, an interrupt and a poll, and you do not want those in the report.

### A handshake without a network

Chapter 19's `ch19_fetch` measured the problem with a real TLS 1.3 handshake against
the harness's server. That needs a network, a server and a certificate, and the thing
that makes the frames late is none of those: it is arithmetic. A handshake's client
does four big computations on the P-256 elliptic curve, in software: it makes its key
share, combines it with the server's into a shared secret, and checks two signatures,
the certificate's and the handshake's. embedded-tls does them with the `p256` crate.

`Handshake` does the same four computations with the same crate, and nothing else:

```rust
/// The keys of both sides, made once; each [`Handshake::run`] then does a
/// handshake's elliptic-curve work.
pub struct Handshake {
    client: SecretKey,
    server: PublicKey,
    authority: VerifyingKey,
    transcript: [u8; 32],
    signature: Signature,
}

impl Handshake {
    /// The keys, and a signature for the client to check.
    pub fn new() -> Result<Self, p256::elliptic_curve::Error> {
        let signing = SigningKey::from(SecretKey::from_slice(&AUTHORITY)?);
        let transcript = *b"ClientHello..ServerHello..Finish";
        Ok(Self {
            client: SecretKey::from_slice(&CLIENT)?,
            server: SecretKey::from_slice(&SERVER)?.public_key(),
            authority: *signing.verifying_key(),
            signature: signing.sign(&transcript),
            transcript,
        })
    }

    /// What the client computes in a handshake: its key share (one point
    /// multiplication), the shared secret with the server's share (one more),
    /// and two signatures checked, the certificate's and the handshake's (two
    /// double multiplications). Returns the shared secret.
    pub fn run(&self) -> Result<[u8; 32], p256::ecdsa::Error> {
        let _share = self.client.public_key();
        let shared = ecdh::diffie_hellman(
            self.client.to_nonzero_scalar(),
            self.server.as_affine(),
        );
        for _ in 0..2 {
            self.authority.verify(&self.transcript, &self.signature)?;
        }
        Ok((*shared.raw_secret_bytes()).into())
    }
}
```

The keys are fixed, because nothing here is secret and every run must repeat exactly.
The host tests check that both sides of the key agreement find the same secret and that
a changed transcript fails the signature check, so the work is real, not a loop that
burns time.

How long does it take? The program measures it first:

```rust
let Ok(handshake) = Handshake::new() else {
    println!("late_frames: the fixed keys are not valid");
    return;
};
let start = Instant::now();
let _ = handshake.run();
println!(
    "late_frames: one handshake computes for {} ms on the {}",
    start.elapsed().as_millis(),
    esp_hal::chip!()
);
```

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| `Handshake::run`, emulated time | 313 ms | 128 ms |
| Chapter 19's TLS handshake, emulated time | 320 ms | 132 ms |

Almost all of a real handshake's time is these four computations; the hashing, the AES
and the network add a few milliseconds. The stand-in is close enough to reproduce the
problem, and it runs without a network on any board.

Why is the S31 more than twice as fast? Two reasons multiply. The emulator clocks the
S31 at 320 MHz and the S3 at 240 MHz, and it counts one cycle per instruction. And the
S31's build of the curve arithmetic needs fewer instructions: about 41 million for a
handshake, against about 75 million on the S3. On silicon the ratio will differ, since
real instructions take different numbers of cycles; Chapter 26's checklist includes
measuring it on a board.

### One executor, one long computation

Here is the display loop, without the drawing:

```rust
/// A display loop without the drawing: it wakes for every frame, notes how
/// late it woke, and prints the frames that came late.
#[embassy_executor::task]
async fn display_loop(executor: &'static str) {
    let start = Instant::now();
    let mut ticker = Ticker::every(Duration::from_millis(PERIOD_MS));
    ticker.reset_at(start);
    let mut clock = FrameClock::new(start.as_micros(), PERIOD_MS * 1000, TOLERANCE_US);
    for frame in 1..=FRAMES {
        ticker.next().await;
        // The frame would be drawn here (Chapters 11 to 17).
        if let Some(late_us) = clock.woke(now_us()) {
            println!(
                "late_frames: {executor}: frame {frame} woke {} ms late",
                late_us / 1000
            );
        }
    }
    DONE.signal(clock.report());
}
```

`ticker.reset_at(start)` makes the ticker's schedule and the clock's start at the same
instant, so the clock knows exactly what each wake-up was due. The loop runs 60 frames,
two seconds, then signals its report.

The other half is a device that connects to two servers, 400 ms apart:

```rust
/// Two handshakes 400 ms apart, as a device that connects to two servers.
async fn handshakes(handshake: &Handshake) {
    for _ in 0..2 {
        Timer::after_millis(400).await;
        if let Err(error) = handshake.run() {
            println!("late_frames: handshake failed: {error}");
        }
    }
}
```

`main` spawns the display loop on the thread-mode executor, the one that
`#[esp_rtos::main]` made, and does the handshakes itself, on the same executor:

```rust
spawner.spawn(display_loop("thread mode").expect("one display loop"));
handshakes(&handshake).await;
println!("late_frames: thread mode: {}", DONE.wait().await);
```

On the S3:

```text
late_frames: one handshake computes for 313 ms on the esp32s3
late_frames: thread mode: frame 13 woke 284 ms late
late_frames: thread mode: frame 14 woke 251 ms late
late_frames: thread mode: frame 15 woke 218 ms late
late_frames: thread mode: frame 16 woke 185 ms late
late_frames: thread mode: frame 17 woke 152 ms late
late_frames: thread mode: frame 18 woke 119 ms late
late_frames: thread mode: frame 19 woke 86 ms late
late_frames: thread mode: frame 20 woke 53 ms late
late_frames: thread mode: frame 21 woke 20 ms late
late_frames: thread mode: frame 34 woke 305 ms late
...
late_frames: thread mode: frame 43 woke 8 ms late
late_frames: thread mode: 60 frames, 19 late, worst 305794 us
```

Read it against the timeline. The first handshake starts 400 ms after the loop, and
frame 13 was due at 429 ms (13 × 33). The handshake ran until 713 ms, so frame 13 woke
284 ms late, and frames 14 to 21, all due during the handshake, woke right after it, one
after the other. The second handshake starts 400 ms after the first ends, at 1,113 ms,
and frame 34, due at 1,122 ms, waits for all of it. Nineteen of sixty frames were late,
and for about a third of a second at a time the display showed nothing new.

The S31's handshake is shorter, so fewer frames wait:

```text
late_frames: one handshake computes for 128 ms on the esp32s31
late_frames: thread mode: frame 13 woke 99 ms late
late_frames: thread mode: frame 14 woke 66 ms late
late_frames: thread mode: frame 15 woke 33 ms late
late_frames: thread mode: frame 29 woke 99 ms late
late_frames: thread mode: frame 30 woke 66 ms late
late_frames: thread mode: frame 31 woke 33 ms late
late_frames: thread mode: 60 frames, 6 late, worst 99120 us
```

The burst is worth a second look. A display loop that is a quarter of a second behind
does not need to draw nine frames to catch up; it needs to draw the current one. If
your loop draws something expensive, skip the frames you missed (Exercise 1). That
treats the symptom, though. The cause is that nothing else on this executor can run
while `Handshake::run` runs, and no `await` you write can change it, because the long
computation is one call into a library.

## Interrupt executors

An Embassy executor is a loop: poll the tasks that are ready, then sleep until
something wakes one of them. Chapter 5's executor runs that loop in *thread mode*, the
ordinary execution of the program, which every interrupt handler can interrupt. That
suggests the fix. If the loop that polls the display's task ran inside an interrupt
handler instead, it would interrupt thread mode, handshake and all, the moment the
display's task was woken.

That is what `esp_rtos::embassy::InterruptExecutor` does. It takes one of the chip's
*software interrupts*, interrupts that no peripheral raises but code can, and makes its
handler the executor's poll. When one of its tasks is woken (by its timer, a driver's
interrupt, or a channel another task sent to), the waker raises the software interrupt.
If the interrupt's priority is higher than what the core is doing, the core stops,
polls the ready tasks, and goes back to what it was doing when they all wait again.

If you know threads, think of a thread with a real-time priority: whenever it can run,
it runs, and lower-priority threads wait. The difference is that nothing is saved but
registers. There is no stack per task and no time slicing; the interrupt executor's
tasks are polled from a handler, and use the stack a handler uses.

### Starting one

The fix for `ch22_late_frames` is four lines, plus the same two calls as before:

```rust
static HIGH: StaticCell<InterruptExecutor<2>> = StaticCell::new();
let high = HIGH.init(InterruptExecutor::new(peripherals.FROM_CPU_INTR2));
let high_spawner = high.start(Priority::Priority2);
high_spawner.spawn(display_loop("interrupt executor").expect("one display loop"));
handshakes(&handshake).await;
println!("late_frames: interrupt executor: {}", DONE.wait().await);
```

- `InterruptExecutor::<2>::new(peripherals.FROM_CPU_INTR2)` takes software interrupt 2.
  The const parameter must match the interrupt's number, and the compiler checks that
  it does; esp-rtos uses it to find the executor from the handler.
- The executor must live for the rest of the program, because its handler can run at
  any moment. A `StaticCell` gives the `&'static mut` that `start` takes.
- `start(Priority::Priority2)` installs the handler at priority 2, on the core that
  calls it, and returns a `SendSpawner`.
- The display loop is spawned on the new executor. `main`, still on the thread-mode
  executor, runs the same two handshakes.

The result on the S3, and the same on the S31 with 5 µs:

```text
late_frames: interrupt executor: 60 frames, 0 late, worst 7 us
```

Those few microseconds are the time from the timer's alarm to the task's first line:
the timer's interrupt, esp-rtos's time driver waking the task, the software interrupt,
and the poll. Both handshakes ran while the loop ran, and neither delayed it.

### Priority, preemption, and what still waits

The priorities are the ones Chapter 4 described: `Priority1` to `Priority3` on the S3,
up to `Priority8` on the S31, and code for both uses 1 to 3. A higher number preempts a
lower one, and every priority preempts thread mode. So the ordering in this program is:

1. The interrupt executor, at priority 2: the display loop.
2. Handlers at priority 1: esp-rtos's timer interrupt, whose handler wakes the display
   loop when its deadline comes, and every async driver's interrupt (below).
3. Thread mode: `main` and its handshakes.

The timer's handler is short: it wakes the task and raises the software interrupt, and
the executor runs as soon as the handler returns.

Three consequences follow, and all three matter when you design with this.

**Inside an executor, nothing changed.** The interrupt executor is still cooperative.
If you spawn a second task on it that computes for 100 ms, the display loop waits for
it exactly as it waited for the handshake before. An interrupt executor is for tasks
that do a little and wait again.

**Its tasks starve everything below.** While an interrupt-executor task runs, thread
mode does not. A task at priority 2 that loops without awaiting stops thread mode
completely, and with it every task there. That was always true of interrupt handlers,
and it is true of this one.

**The time goes somewhere.** The handshakes are now interrupted for a few
microseconds 30 times a second, so they take slightly longer. That is the trade: the
urgent work is on time, and the long work absorbs the delay.

### The software-interrupt budget

Each chip has four software interrupts, `FROM_CPU_INTR0` to `FROM_CPU_INTR3`, and each
interrupt executor needs one of its own. On the S3, esp-hal keeps two for itself:

| Software interrupt | S3 | S31 |
| --- | --- | --- |
| `FROM_CPU_INTR0` | esp-hal: requests from core 1 to core 0, thread switches included | free |
| `FROM_CPU_INTR1` | esp-hal: the same, from core 0 to core 1 | free |
| `FROM_CPU_INTR2` | free: an interrupt executor | free |
| `FROM_CPU_INTR3` | free: an interrupt executor | free |

On the S3 each core switches its own threads in `Software0`, an interrupt inside the
core. The S31 does both, its own switches and the requests between the cores, in each
core's machine software interrupt, the CLINT's (esp32sim has modeled it since pull
request #505, for issue #504), so all four are left. The book's programs run on both
chips, so they keep to the S3's budget: two interrupt executors, on `FROM_CPU_INTR2`
and `FROM_CPU_INTR3`, whether one core runs or two. Chapters 16 and 17 put the executor
that runs LVGL's flush on `FROM_CPU_INTR2`. The type system keeps count for you: each
is a peripheral singleton, so you cannot hand one to two owners, and the S3's two
reserved ones are not in `Peripherals` at all.

### Drivers on another executor

The display loop in this program draws nothing. A real one owns an SPI bus and a
display, and the UART reader that must not lose bytes owns a UART. Moving such a task
to an interrupt executor runs into a rule of esp-hal's that the compiler enforces.

A `SendSpawner` only spawns tasks whose arguments are `Send`, because the executor may
run them in another context. esp-hal's async drivers are not `Send`: the `Async` mode
marker contains a raw pointer type on purpose. The documentation explains why: "The
driver's interrupt handlers run on the same core as the driver was initialized on. This
means that the driver can not be sent across threads, to prevent incorrect concurrent
access to the peripheral." `into_async` binds the driver's
interrupt to the core that calls it, and moving the driver to the other core afterwards
would leave its interrupts on the wrong one.

Blocking drivers are `Send`. So the rule for a driver that belongs to another executor
is: create it in blocking mode where you have the peripherals, pass the blocking driver
to the task, and call `into_async` inside the task, which runs where the driver will
live.

```rust
// Illustrative: a UART reader on the interrupt executor.
#[embassy_executor::task]
async fn console(uart: Uart<'static, Blocking>) {
    let mut uart = uart.into_async();   // binds UART0's interrupt on this core
    // ...
}

let uart = Uart::new(peripherals.UART0, Config::default())?  // blocking
    .with_rx(peripherals.GPIO44)
    .with_tx(peripherals.GPIO43);
high_spawner.spawn(console(uart).expect("one console"));
```

There is a second, quieter rule. `into_async` registers the driver's interrupt handler
at the lowest priority, `Priority1`, whichever executor the task runs on. The task is
now at priority 2, but its driver's interrupt, which moves bytes from the UART's
128-byte receive FIFO into the driver's buffer, is still at 1. While a priority-2 task
runs, that interrupt waits, and a fast stream of bytes can overflow the FIFO.
`esp_hal::interrupt::enable(Interrupt::UART0, Priority::Priority2)` after `into_async`
raises it to match. It is an unstable API in esp-hal 1.3.0, which the book's workspace
enables, so check it when you move to a newer release.

## The second core

An interrupt executor shares a core. When both halves of the work are heavy, a
renderer that draws LVGL frames and a network that does handshakes, preempting one with
the other only decides which of them waits. Both chips have a second core that, until
now, did nothing. Starting it gives the second half of the work a whole core.

### Starting it

esp-rtos runs a scheduler on each core it is started on, and a thread-mode executor
needs the scheduler on its core: esp-rtos refuses to start one on a core where it does
not run, with a panic that says so. `esp_rtos::start_second_core` starts the scheduler
on core 1 and runs a function there, as that core's main thread:

```rust
#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("split: main runs on {:?}", Cpu::current());

    static STACK: StaticCell<Stack<8192>> = StaticCell::new();
    let stack = STACK.init(Stack::new());
    esp_rtos::start_second_core(peripherals.CPU_CTRL, stack, || {
        static EXECUTOR: StaticCell<Executor> = StaticCell::new();
        EXECUTOR.init(Executor::new()).run_with_callbacks(
            |spawner| spawner.spawn(ui().expect("one display loop")),
            Meter(&CORE1),
        )
    });

    let handshake = Handshake::new().expect("the fixed keys are valid");
    static EXECUTOR: StaticCell<Executor> = StaticCell::new();
    EXECUTOR.init(Executor::new()).run_with_callbacks(
        |spawner| {
            spawner.spawn(sensors().expect("one sensors task"));
            spawner.spawn(network(handshake).expect("one network task"));
            spawner.spawn(report().expect("one report task"));
        },
        Meter(&CORE0),
    )
}
```

- `esp_rtos::start` comes first; the second core cannot start without it.
- `CPU_CTRL` is the peripheral that releases core 1 from reset. The interrupts core 1's
  scheduler needs are esp-hal's (the budget above), so the call does not take one.
- `Stack<8192>` is core 1's main stack, 8 KiB, in a `StaticCell` because it must outlive
  the call. Every task and every non-async function that core 1's executor runs uses
  it, so size it by the deepest call chain, and measure it, as Chapter 19 measured the
  main stack by painting it.
- The closure runs on core 1. It must be `Send`, since it crosses to the other core,
  and here it captures nothing. It creates an executor and runs it, so it never
  returns. A function that does return is allowed; core 1 then idles, still serving the
  interrupts registered on it.

Core 0 then runs its own executor. The program uses `#[esp_hal::main]` and builds the
executor itself, instead of `#[esp_rtos::main]`, which builds one for you, because both
executors run with callbacks, `run_with_callbacks`, that measure how busy they are.

### How busy is a core?

Before you move work around, you want to know how much of each core it takes. An
executor knows when it is working: it polls its ready tasks, then waits. esp-rtos's
`Callbacks` trait has two hooks for exactly those moments: `before_poll`, just before a
poll, and `on_idle`, after a poll when nothing is ready and the executor is about to
wait. The time between the first `before_poll` and the next `on_idle` was busy.

`Load` adds the busy stretches up, in plain microseconds, so that it runs and is
tested on your computer:

```rust
/// The busy time of one executor since a window began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    window_start_us: u64,
    busy_since_us: Option<u64>,
    busy_us: u64,
}

impl Load {
    #[must_use]
    pub const fn new(now_us: u64) -> Self {
        Self {
            window_start_us: now_us,
            busy_since_us: None,
            busy_us: 0,
        }
    }

    /// The executor is about to poll its tasks. It calls this before every
    /// poll, so only the first call after an idle moment starts a busy stretch.
    pub fn polling(&mut self, now_us: u64) {
        self.busy_since_us.get_or_insert(now_us);
    }

    /// The executor has no task ready and is about to wait.
    pub fn idle(&mut self, now_us: u64) {
        if let Some(start) = self.busy_since_us.take() {
            self.busy_us += now_us.saturating_sub(start);
        }
    }

    /// The window so far, and a new window from `now_us`.
    pub fn take(&mut self, now_us: u64) -> Share {
        let mut busy_us = self.busy_us;
        if let Some(start) = self.busy_since_us.as_mut() {
            busy_us += now_us.saturating_sub(*start);
            *start = now_us;
        }
        let total_us = now_us.saturating_sub(self.window_start_us);
        self.window_start_us = now_us;
        self.busy_us = 0;
        Share { busy_us, total_us }
    }
}

/// Busy time out of a window's time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    pub busy_us: u64,
    pub total_us: u64,
}

impl Share {
    /// The busy share in hundredths of a percent: 10,000 is all the time.
    #[must_use]
    pub fn basis_points(self) -> u64 {
        (self.busy_us * 10_000)
            .checked_div(self.total_us)
            .unwrap_or(0)
    }
}

impl fmt::Display for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let points = self.basis_points();
        write!(f, "{}.{:02} %", points / 100, points % 100)
    }
}
```

`polling` uses `get_or_insert`, so only the first `before_poll` after an idle moment
starts a stretch; esp-rtos polls again without going idle when a task woke during the
poll. `take` ends a window and starts the next, and counts a stretch that is still going
up to now, so a report printed from a busy executor is not short of its own time.

On the chip, the load must be readable from both cores: core 1's executor writes its
own, and core 0's report task reads both. So it lives behind a `Mutex` with
`CriticalSectionRawMutex`, which, as the next section shows, keeps out the other core
as well as interrupts:

```rust
/// An executor's load, which its callbacks update and which a task on either
/// core can read: behind a critical section, which on these chips locks out
/// the other core too.
pub struct LoadCell(Mutex<CriticalSectionRawMutex, RefCell<Load>>);

impl LoadCell {
    #[must_use]
    pub const fn new() -> Self {
        Self(Mutex::new(RefCell::new(Load::new(0))))
    }

    /// How much of the time since the last call the executor was busy.
    pub fn take(&self) -> Share {
        self.0.lock(|load| load.borrow_mut().take(now_us()))
    }
}

impl Default for LoadCell {
    fn default() -> Self {
        Self::new()
    }
}

/// The callbacks that keep a [`LoadCell`] up to date. Give them to
/// `Executor::run_with_callbacks`.
pub struct Meter(pub &'static LoadCell);

impl Callbacks for Meter {
    fn before_poll(&mut self) {
        self.0.0.lock(|load| load.borrow_mut().polling(now_us()));
    }

    fn on_idle(&mut self) {
        self.0.0.lock(|load| load.borrow_mut().idle(now_us()));
    }
}
```

`Meter` is the `Callbacks` value. It holds a `&'static LoadCell`, so each executor gets
its own meter on its own static.

What the meter cannot tell apart is time the executor spent preempted: interrupt
handlers and interrupt executors that run during a busy stretch count as the
executor's own time. For this chapter's programs that is microseconds a second.

## Putting it together: `ch22_split_cores`

`ch22_split_cores` is the Lab Monitor's layout in miniature: the display loop alone on
core 1, the sensors, the network and a report on core 0.

The two cores share three things:

```rust
/// One reading of the (pretend) sensors.
#[derive(Clone, Copy, Debug, Default)]
struct Reading {
    n: u32,
    centi_celsius: i32,
}

impl core::fmt::Display for Reading {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let (whole, hundredths) = (self.centi_celsius / 100, self.centi_celsius % 100);
        write!(f, "reading {} ({whole}.{hundredths:02} C)", self.n)
    }
}

/// The latest reading: the sensors on core 0 send, the display on core 1 reads.
static READINGS: Watch<CriticalSectionRawMutex, Reading, 2> = Watch::new();
/// Once a second, the display's frame report and the reading it showed.
static UI_REPORTS: Channel<CriticalSectionRawMutex, (Report, Reading), 4> =
    Channel::new();
/// How busy each core's executor is.
static CORE0: LoadCell = LoadCell::new();
static CORE1: LoadCell = LoadCell::new();
```

- `READINGS` is a `Watch` (Chapter 6): the sensors send the latest reading and the
  display reads it whenever it draws, without waiting. A display wants the newest value,
  not every value.
- `UI_REPORTS` is a `Channel`: once a second the display sends its frame report and the
  reading it showed, and core 0 prints them. Printing on core 1 would also work; keeping
  the console on one core keeps the lines whole.
- `CORE0` and `CORE1` are the two executors' loads.

All of them use `CriticalSectionRawMutex`, since tasks on two cores touch them.

Core 1 runs the display loop and nothing else:

```rust
/// Core 1: the display loop, with nothing else on its core.
#[embassy_executor::task]
async fn ui() {
    println!("split: the display loop runs on {:?}", Cpu::current());
    let start = Instant::now();
    let mut ticker = Ticker::every(Duration::from_millis(PERIOD_MS));
    ticker.reset_at(start);
    let mut clock = FrameClock::new(start.as_micros(), PERIOD_MS * 1000, TOLERANCE_US);
    let mut shown = Reading::default();
    let mut frame: u32 = 0;
    loop {
        ticker.next().await;
        frame = frame.wrapping_add(1);
        // What the frame would draw: the latest reading, without waiting.
        if let Some(reading) = READINGS.try_get() {
            shown = reading;
        }
        if let Some(late_us) = clock.woke(now_us()) {
            println!("split: frame {frame} woke {} ms late", late_us / 1000);
        }
        if frame.is_multiple_of(30) {
            UI_REPORTS.send((clock.report(), shown)).await;
        }
    }
}
```

Core 0 runs the rest. The network task does a handshake 700 ms after the last one
ended, as a device that reconnects often, and the report task prints what the display
sent:

```rust
/// Core 0: a reading every 100 ms.
#[embassy_executor::task]
async fn sensors() {
    let sender = READINGS.sender();
    let mut ticker = Ticker::every(Duration::from_millis(100));
    let mut n: u32 = 0;
    loop {
        ticker.next().await;
        n = n.wrapping_add(1);
        let centi_celsius = 2150 + i32::try_from(n % 10).unwrap_or(0);
        sender.send(Reading { n, centi_celsius });
    }
}

/// Core 0: a handshake 700 ms after the last one ended, as a device that
/// reconnects often.
#[embassy_executor::task]
async fn network(handshake: Handshake) {
    loop {
        Timer::after_millis(700).await;
        let start = Instant::now();
        match handshake.run() {
            Ok(_) => {
                println!("split: a handshake took {} ms", start.elapsed().as_millis())
            }
            Err(error) => println!("split: handshake failed: {error}"),
        }
    }
}

/// Core 0: what the display reported, and each core's load, once a second.
#[embassy_executor::task]
async fn report() {
    for second in 1..=3 {
        let (frames, shown) = UI_REPORTS.receive().await;
        println!(
            "split: {second} s: core 0 busy {}, core 1 busy {}",
            CORE0.take(),
            CORE1.take()
        );
        println!("split: {second} s: display {frames}, showing {shown}");
    }
    println!("split: done");
}
```

On the S3:

```text
split: main runs on ProCpu
split: the display loop runs on AppCpu
split: a handshake took 313 ms
split: 1 s: core 0 busy 26.48 %, core 1 busy 0.01 %
split: 1 s: display 30 frames, 0 late, worst 11 us, showing reading 6 (21.56 C)
split: a handshake took 313 ms
split: 2 s: core 0 busy 30.96 %, core 1 busy 0.01 %
split: 2 s: display 60 frames, 0 late, worst 11 us, showing reading 17 (21.57 C)
split: a handshake took 313 ms
split: 3 s: core 0 busy 30.96 %, core 1 busy 0.01 %
split: 3 s: display 90 frames, 0 late, worst 11 us, showing reading 27 (21.57 C)
split: done
```

The display loop is on core 1 (`AppCpu`; core 0 is `ProCpu`), and in three seconds,
with three handshakes on the other core, no frame woke more than 11 µs late. Core 1 is
almost idle: drawing nothing, a loop at 30 frames a second is a hundredth of a percent of
a core. Core 0 is busy about 31 % of each second, which is one 313 ms handshake per
second; the first window is longer, since it starts at boot, before the display's
first frame, so the same handshake is a smaller share of it.

On the S31 the handshake is 128 ms, so core 0 is about 13 % busy:

```text
split: 1 s: core 0 busy 12.93 %, core 1 busy 0.00 %
split: 1 s: display 30 frames, 0 late, worst 8 us, showing reading 9 (21.59 C)
```

Now look at the readings the display showed: 6, 17 and 27 on the S3, 9, 19 and 29 on
the S31. The sensors read every 100 ms, so after a second the latest reading should be
about the tenth. On the S3 it was the sixth: the display looked during a handshake, and
the sensors task, on core 0 with the handshake, had not run for 300 ms. The frames were
on time; what they showed was as old as core 0 let it be. Moving the display to its own
core makes it smooth, not fresh. If a reading must be fresh too, the sensors need the
same treatment: an interrupt executor on core 0 for them, or the handshake moved off
their core.

## Sharing between cores

Two cores run at the same time, against the same memory. Everything Chapter 4 said
about sharing data with an interrupt handler applies, with one addition: on one core, a
critical section that disables interrupts is enough to keep everyone else out, and with
two cores it is not, since the other core does not care about this core's interrupts.

### Critical sections across cores

esp-hal provides the `critical-section` implementation for both chips, and on a
dual-core chip it does two things. It disables interrupts on this core, so no handler
on this core can come in, and then it takes a spin lock, an atomic word that holds the
number of the core that owns it, so the other core waits at its own `acquire` until
this core releases it. The lock records its owner, so a nested critical section on the
same core does not deadlock. You get both from one call, `critical_section::with`, and
from everything built on it.

That settles which mutex the `embassy-sync` primitives need:

- `CriticalSectionRawMutex` works across executors, priorities and cores. Use it for
  anything two cores touch, as all of `ch22_split_cores`'s statics do, and for anything
  an interrupt executor shares with thread mode on the same core.
- `NoopRawMutex` is correct only when every user is on one executor, as Chapter 6 said.
  A `NoopRawMutex` channel between a thread-mode task and an interrupt-executor task is
  as wrong as one between cores, though the compiler will not stop you if the channel is
  a static.
- `esp_sync::RawMutex`, the third choice Chapter 6 named, is also correct across cores
  and priorities. It comes from `esp-sync`, the crate esp-hal builds on, and gives each
  primitive a lock of its own: it disables interrupts on this core and takes that
  primitive's lock, not the one lock that every `critical_section::with` on the chip
  shares. Two cores busy with different channels then never wait for each other. This
  chapter's programs share little and keep `CriticalSectionRawMutex`; consider the other
  when the cores contend for the global lock. It needs `esp-sync` among your own
  dependencies.

A critical section on two cores costs more than on one, because the other core may
have to wait for it. Keep them as short as Chapter 4 asked: copy a value in or out, and
do the work outside. A critical section of a millisecond is a millisecond in which the
other core cannot enter a critical section and this core takes no interrupts: a late
frame of its own kind.

### One counter, two cores

`ch22_shared` makes the difference visible. Two cores each add one to a counter
100,000 times, three ways:

```rust
static RACY: AtomicU32 = AtomicU32::new(0);
static ATOMIC: AtomicU32 = AtomicU32::new(0);
static LOCKED: Mutex<CriticalSectionRawMutex, Cell<u32>> = Mutex::new(Cell::new(0));

/// The ways of adding one that the program compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    LoadStore,
    FetchAdd,
    CriticalSection,
}

impl Way {
    const ALL: [Self; 3] = [Self::LoadStore, Self::FetchAdd, Self::CriticalSection];

    fn add(self) {
        match self {
            // Read, then write: the other core may write in between.
            Self::LoadStore => {
                let value = RACY.load(Ordering::Relaxed);
                RACY.store(value + 1, Ordering::Relaxed);
            }
            // One indivisible read-modify-write.
            Self::FetchAdd => {
                ATOMIC.fetch_add(1, Ordering::Relaxed);
            }
            // Any code, with the other core and interrupts kept out.
            Self::CriticalSection => LOCKED.lock(|count| count.set(count.get() + 1)),
        }
    }

    fn count(self) -> u32 {
        match self {
            Self::LoadStore => RACY.load(Ordering::Relaxed),
            Self::FetchAdd => ATOMIC.load(Ordering::Relaxed),
            Self::CriticalSection => LOCKED.lock(Cell::get),
        }
    }
}
```

`LoadStore` is `count += 1` spelled out: an atomic load, then an atomic store. Each half
is atomic; the pair is not. `FetchAdd` is one indivisible read-modify-write, Chapter 4's
`amoadd.w` on the S31 and the `s32c1i` loop on the S3. `CriticalSection` is any code at
all, with the other core and interrupts kept out.

Core 1 runs no executor in this program. Its function waits for a start signal, adds,
and says it finished, round after round, with two atomics as flags:

```rust
/// The round core 1 may start (1, 2, 3), and the last one it finished.
static START: AtomicU8 = AtomicU8::new(0);
static FINISHED: AtomicU8 = AtomicU8::new(0);

/// Core 1: each round, wait for the start, add, and say so.
fn core1() {
    for (round, way) in (1..).zip(Way::ALL) {
        while START.load(Ordering::Acquire) != round {
            core::hint::spin_loop();
        }
        for _ in 0..ADDS {
            way.add();
        }
        FINISHED.store(round, Ordering::Release);
    }
}
```

This is the `Release` and `Acquire` pairing from Chapter 4 at work. `FINISHED.store(round,
Ordering::Release)` publishes core 1's additions; core 0's `load(Ordering::Acquire)`
that sees the round number also sees every addition before it. `core::hint::spin_loop`
tells the core that this is a busy wait, which some cores use to save power or yield
to the other hardware thread; here it mostly says so to the reader.

Core 0 does its half of each round and prints the count:

```rust
for (round, way) in (1..).zip(Way::ALL) {
    let start = Instant::now();
    START.store(round, Ordering::Release);
    for _ in 0..ADDS {
        way.add();
    }
    while FINISHED.load(Ordering::Acquire) != round {
        core::hint::spin_loop();
    }
    println!(
        "shared: {way:?}: {} of {}, in {} ms",
        way.count(),
        2 * ADDS,
        start.elapsed().as_millis()
    );
}
```

| Way | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| `LoadStore` | 168,770 of 200,000, 5 ms | 181,253 of 200,000, 5 ms |
| `FetchAdd` | 200,000, 8 ms | 200,000, 6 ms |
| `CriticalSection` | 200,000, 20 ms | 200,000, 20 ms |

The load-and-store lost 31,230 additions on the S3 and 18,747 on the S31. Each time,
one core loaded the counter, the other core stored a new value, and the first then
stored its old value plus one over it. Both correct ways count all 200,000. The atomic is
about three times cheaper: a critical section disables interrupts, takes the
spin lock with an atomic of its own, and gives both back, for every single addition.
Use an atomic for one number, and a critical section for anything bigger than an atomic
can hold.

Nothing in Rust stopped the racy version from compiling, because every single
operation in it is safe. Atomics make each access well defined; they cannot make two
accesses one. The type system catches unsynchronized access to plain data (a `static
mut`, a `Cell` in a `static`), not a sequence of synchronized ones that should have
been one.

### Flash and the other core

Chapter 21 met the last shared thing: the flash chip. While esp-hal's flash driver
programs or erases flash, the chip cannot fetch code from it, so a core running from
flash would fetch garbage. On one core that is no problem, since the core is the one
writing. With two, the driver's `Config` decides: `MultiCoreStrategy::Error` refuses
while the other core runs and returns `OtherCoreRunning`, and the default,
`MultiCoreStrategy::AutoPark`, parks the other core for each operation and resumes it
after. Trial T9 checked both behaviors in the emulator.

Parking a core is the bluntest priority of all: a save that erases a sector stops
core 1 for the length of the erase, display loop included. Chapter 21's keeper saves
once after a quiet second, which is the right frequency for a write that freezes the
other core.

## Choosing a priority or a core

Both answers keep urgent work on time. They cost different things:

| | Interrupt executor | Second core |
| --- | --- | --- |
| What it adds | one software interrupt, an executor | a stack, a scheduler, an executor |
| The long work | runs slower by the urgent work's time | runs at full speed |
| The urgent work | preempts everything below it | runs beside everything else |
| Sharing | critical sections on one core | critical sections across cores, spin locks |
| Fits | small, frequent work above heavy work | two heavy halves |

Choose a priority when the urgent work is small and the long work is long: a display
loop that pushes prepared frames, a UART reader, a control loop that reads a sensor and
sets a PWM duty. Each wakes, does a little, and waits; above a handshake, they cost it a
few percent.

Choose a core when both halves are heavy. LVGL rendering a dashboard (Chapter 17) can
take tens of milliseconds a frame, which on an interrupt executor would be tens of
milliseconds in which thread mode does nothing at all. On its own core, it renders
while the network computes.

Use both when you need both. Nothing stops core 1 from running an interrupt executor
too, with `FROM_CPU_INTR2` started on core 1.

One thing you do not choose from Rust is where the Wi-Fi driver's threads run. The
radio's binary blob creates them through esp-radio, which asks esp-rtos to pin each to
the core the blob requests. Initialize esp-radio on a core where esp-rtos runs (it
refuses otherwise) and measure, as `ch22_split_cores` does, before deciding where your
own work goes.

## Testing it

The golden files hold the exact numbers, which change whenever the compiler or a crate
does. The tests in `firmware-tests/tests/ch22_cores.rs` check what must stay true
instead. The late-frames test, for both chips:

```rust
#[test]
fn an_interrupt_executor_keeps_frames_on_time_during_a_handshake()
-> Result<(), SimError> {
    for chip in Chip::ALL {
        let console = run(chip, "ch22_late_frames", "late_frames: done")?;
        let thread = after(&console, "late_frames: thread mode: 60 frames, ");
        assert!(
            thread.is_some_and(|rest| !rest.starts_with("0 late")),
            "{chip}: the handshakes make thread-mode frames late: {console:?}"
        );
        let interrupt = after(&console, "late_frames: interrupt executor: 60 frames, ");
        assert!(
            interrupt.is_some_and(|rest| rest.starts_with("0 late")),
            "{chip}: no frame on the interrupt executor is late: {console:?}"
        );
    }
    Ok(())
}
```

The other two check that no frame of `ch22_split_cores` is late and that its display
loop runs on `AppCpu`, and that `ch22_shared`'s atomic and critical section count
200,000 while the load-and-store counts fewer. The last check is a bet on the
emulator's interleaving: a load and a store that never lose an update would make it
fail, which is the point of having it. If esp32sim ever changes how it interleaves the
cores, the test says so.

> [!NOTE]
> **Emulator:** esp32sim runs the two cores in turn, 64 instructions each, on one host
> thread. Memory, atomics, interrupts and the cores' clocks are shared correctly, so a
> correct program behaves correctly, and emulated time is the same as if the cores ran
> at once. It does not model bus arbitration, cache contention, or the order in which
> two cores' accesses in the same cycle reach memory. A race that needs both cores to
> touch memory in the same cycle may never show, and one that needs a load and a store
> to straddle a turn shows at the rate turns fall between them. On the S31, an idle
> core 1 spins instead of waiting (Trial T9): emulated time is unaffected, but a run
> takes longer on your computer.

## The Lab Monitor

By this chapter's measurements, the capstone's tasks would map onto the two cores like
this:

| Task | Where | Why |
| --- | --- | --- |
| Display and touch (Chapters 15 to 17) | core 1, thread mode | LVGL is heavy and must be smooth |
| LVGL's flush (Chapter 16) | core 1, interrupt executor on `FROM_CPU_INTR2` | runs while LVGL blocks its thread |
| Sensors and alarms (Chapter 9) | core 0, interrupt executor at priority 2 | small, periodic, must be fresh |
| Network, TLS, configuration page (Chapters 18 and 19) | core 0, thread mode | long computations |
| Storage keeper and event log (Chapter 21) | core 0, thread mode | rare, and parks core 1 to write |

The display would read the sensors' `Watch`, as in `ch22_split_cores`, and send touch
events to core 0 over a `CriticalSectionRawMutex` channel, and the sensors' I²C bus
would be created blocking in `main` and made async inside the sensors task, with its
interrupt raised to priority 2.

Chapter 25 tried this map, and it did not survive the whole product. On the emulated
S31, LVGL on core 1 beside esp-radio never drew a frame; on the S3, a stack for the
second core did not fit in main RAM beside everything else. The capstone runs on one
core on both chips, with this chapter's first answer alone: the board's work (LVGL's
flushes, touch, the sensors) on an interrupt executor at priority 2, on
`FROM_CPU_INTR2`, and the rest in thread mode.
Chapter 25 tells the story, with the runs that showed it.

## On a board

- **Real parallelism.** On silicon the two cores do touch memory in the same cycle, and
  contend for the cache and the flash. Run `ch22_shared` on your module: the
  load-and-store will lose additions, how many depending on how the two cores' accesses
  meet. The count can change from run to run, or stay the same in every run until
  another build moves the code (Appendix I's board lost 4 with one build and exactly
  100,000 with the next), and the critical section's cost will change. Run
  `ch22_late_frames` too, and compare the handshake's time with the emulator's.
- **Watch preemption on a scope.** Toggle a GPIO at the start and end of each task's
  work, and look at the pins with a logic analyzer. The display loop's pin pulses on
  time in the middle of the handshake's long high stretch, and you can measure the
  latency from the timer to the pulse.
- **Two cores and a debugger.** The S3's built-in USB-JTAG reaches both cores. A
  breakpoint halts the core that hit it, and by default the other one too; when the
  other core must keep running, OpenOCD's configuration can leave it alone. Chapter 26
  shows the setup.
- **Stack sizes.** Core 1's 8 KiB stack is enough for this chapter. LVGL on core 1 needs
  far more, which you find by painting the stack and reading how much was touched, as
  Chapter 19 did for the main stack.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), the cores
> really overlapped. `ch22_shared`'s load-and-store lost exactly 100,000 additions of
> 200,000, half of them, in each of three runs, where esp32sim's turns of 64
> instructions lost 31,230: the two cores ran the loop in step, and each store overwrote
> the other's. The same source, built with esp-hal 1.2.3 for the board's first runs,
> lost 4. So the count changed from build to build, not from run to run; either way
> the racy version is wrong, and both correct ways counted all 200,000. The three ways took 37, 52 and 107 ms against 5, 8 and 20. A
> handshake computed for 1,206 ms against 313, so in `ch22_late_frames` the thread-mode
> loop missed 36 frames for 19 and woke up to 1.18 s late. The interrupt executor kept
> every frame on time, its worst 135 µs against 7, and so did the second core in
> `ch22_split_cores`, its worst 232 µs against 11, while the first core finished one
> handshake of 1,208 ms in the three seconds where esp32sim's finished three. The pins
> on a logic analyzer and core 1's stack have not been looked at yet.

## Common pitfalls

- **A long computation on the executor of urgent tasks.** No `await` inside a library
  call will save you. Move the urgent task up a priority or to the other core.
- **Long work on an interrupt executor.** Its tasks starve thread mode. Keep each poll
  short.
- **The same software interrupt twice.** Each is a singleton, so the compiler refuses a
  second owner; on the S3, `FROM_CPU_INTR0` and `FROM_CPU_INTR1` belong to esp-hal.
  Two interrupt executors are what remain.
- **A mismatched const parameter.** `InterruptExecutor::<N>` takes only
  `FROM_CPU_INTR<N>`. A compiler error about a missing `Instance<N>` means the two
  disagree.
- **An async driver handed to another executor.** It is not `Send`. Create it blocking,
  pass that, and call `into_async` in the task that uses it.
- **A driver's interrupt below its task.** `into_async` binds it at `Priority1`. Raise
  it with `interrupt::enable` when its task runs higher.
- **`NoopRawMutex` across contexts.** Anything two executors, two priorities or two
  cores touch needs `CriticalSectionRawMutex`.
- **Read, then write.** A load followed by a store loses updates between cores, though
  each is atomic. Use `fetch_add` and its relatives, or a critical section.
- **The flash driver set to refuse.** With `MultiCoreStrategy::Error` and two cores,
  every operation returns `OtherCoreRunning`. Keep the default, `AutoPark`.
- **Trusting the emulator's interleaving.** A race the emulator does not show can show
  on silicon. Reason about shared data; do not test for its absence.

## Summary

- A cooperative executor runs one task at a time, so a computation that does not yield
  delays every task on it. Measured with a frame clock that keeps `Ticker`'s schedule,
  a 313 ms handshake on the S3 made 19 of 60 frames late, by up to 306 ms.
- An `InterruptExecutor` polls its tasks from a software interrupt's handler, at a
  priority, so they preempt thread mode. The same display loop on one at priority 2 was
  at most 7 µs late on the S3 and 5 µs on the S31. Inside, it is still cooperative.
- The chips have four software interrupts: on the S3, esp-hal keeps one per core for
  requests from the other core, and each interrupt executor
  takes one of the rest; the S31 leaves all four.
- esp-hal's async drivers are not `Send`. Create a driver blocking, pass it, call
  `into_async` in its task, and raise its interrupt to its task's priority.
- `esp_rtos::start_second_core` runs a function on core 1 with its own stack, after
  `esp_rtos::start`; the function can run an executor. esp-rtos's `Callbacks` measure
  how busy each executor is.
- With the display on core 1, no frame was late, and core 0 was a third busy on the S3.
  A smooth display can still show stale data: freshness is a separate requirement.
- esp-hal's critical sections disable interrupts on this core and take a spin lock
  against the other, so `CriticalSectionRawMutex` primitives work across cores and
  priorities. Atomics count right across cores; a load followed by a store does not.
- Choose a priority for small urgent work above heavy work, a core for two heavy halves,
  and both when you need both.

## Exercises

1. **Skip, do not catch up.** Change the display loop so that after a stall it draws
   one frame and continues on the schedule, instead of running every missed frame.
   *Hint:* compare `Instant::now()` with the next deadline after `ticker.next()`
   returns; when you are a whole period or more behind, `ticker.reset()` starts the
   schedule again from now. Add a `FrameClock` test for the new behavior first.

2. **A second task on the interrupt executor.** Spawn a task that computes for 50 ms,
   once, on the priority-2 executor next to the display loop, and predict what the
   report shows before you run it.
   *Hint:* `SendSpawner::spawn` takes any task whose arguments are `Send`. Then move the
   computation to a priority-1 interrupt executor on `FROM_CPU_INTR3`, and explain the
   difference.

3. **Fresh readings.** Make the readings in `ch22_split_cores` fresh: the display should
   never show a reading more than 150 ms old, with the handshakes still on core 0.
   *Hint:* the sensors task needs to preempt the handshake. Give core 0 an interrupt
   executor and spawn `sensors` on it; check the result by sending the reading's time
   with it and comparing in the display loop.

4. **Where the time goes.** Add a third meter for the interrupt executor of Exercise 3,
   and print its share next to the cores'.
   *Hint:* `InterruptExecutor` has no callbacks. Measure inside the task instead: the
   time from waking to the next `await`, summed in an atomic. Decide whether the
   thread-mode meter's share on core 0 should go down by the same amount, and check.
