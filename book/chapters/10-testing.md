# Chapter 10 · Testing Firmware on the Host and in the Emulator

Firmware is hard to test for a simple reason. The code you most want to test talks to
hardware, and the hardware is not on your desk. Or it is, but there is one copy of it,
and a test that needs someone to warm a sensor with a fingertip or pull a cable does
not run unattended. So most firmware is tested by hand, on a board, when someone
remembers to. A bug that the last hand test missed waits for a customer.

This book has been preparing for something better since its first chapter, in two
ways. It has kept logic in `no_std` crates with no hardware in them, and those crates
build and test on your computer like any Rust library. And it has run every program in
an emulator that is itself a Rust library. This chapter puts the two together into
three layers of tests. Logic crates run under `cargo test` on the host in milliseconds.
Drivers run against a mock bus that checks every byte. And whole firmware images boot
inside a `#[test]` function, the same bytes you would flash. There the test changes
what a sensor measures, unplugs it, gives it a loose contact, and checks what the
firmware does about it.

Each layer catches a different kind of mistake, and this chapter is as clear about
what each one misses as about what it catches. The tool for the third layer is the
book's harness crate, `sim-harness`, and every later chapter uses it. That is why this
chapter comes early in Part II.

**In this chapter you will learn:**

- how to split firmware so that most of it is tested on the host with `cargo test`,
  and how property tests find the inputs you did not think of
- how to test a driver against `embedded-hal-mock`, async methods included
- how to boot a firmware image from a `#[test]` with esp32sim as a library, wait for
  its output, and drive it with inputs
- how a test holds a device model and changes it while the firmware runs, and how it
  writes a faulty device of its own
- why emulated runs are deterministic, and how to keep golden files cheap
- how to run every check with one command, and what each layer can and cannot catch

## Three layers

Here are the three layers side by side, before the details:

| Layer | Runs as | Catches | Misses |
| --- | --- | --- | --- |
| Logic on the host | `cargo test` on your computer | arithmetic, state machines, parsing, edge cases | anything about the chip or the bus |
| Drivers against a mock | `cargo test` on your computer | wrong bytes, wrong order, missing error paths | how the real device answers |
| Firmware in the emulator | `cargo test` with esp32sim as a library | boot, configuration, drivers on a modeled chip, tasks, timing in emulated time | real timing, analog behavior, radio physics, unmodeled registers |

The layers cost different amounts. A logic test runs in microseconds and needs nothing
but Rust. A mock test is as fast, but someone has to write down every transaction it
expects. An emulated test builds a firmware image with the chip's toolchain, boots it
from the mask ROM and runs it for seconds of emulated time, so it takes about a second
of wall time and needs the toolchains of Appendix A. So put as much as you can in the
first layer, check each driver's bytes in the second, and use the third for what only
the whole program shows.

The running example is the Lab Monitor's over-temperature alarm, tested three ways. In
Chapter 6 its readings came from a simulated sensor; this chapter feeds it from the
TMP102 driver of Chapter 9. A new program, `ch10_alarm`, reads the thermometer four
times a second, smooths the readings, raises an alarm above 28 °C and clears it below
27 °C, and reports a sensor that stops answering. It is a program written to be
tested: every decision is in a logic crate, and the program only reads, times and
prints.

## Logic on the host

The firmware workspace has two kinds of crates. Firmware crates such as `ch10-testing`
have the chip features `s3` and `s31`, and `tools/fw.py` builds them for a chip.
Logic crates such as `ch10-testing-logic` have no chip features and depend on nothing
chip-specific. They build for whatever target Cargo is asked for, and the workspace has
no default target (its `.cargo/config.toml` sets flags per chip but no `build.target`),
so plain `cargo test` builds them for your computer:

```sh
cd code/firmware
cargo +stable test -p ch10-testing-logic
```

A logic crate is `no_std`, since the firmware uses it, but its tests may use the
standard library. Every logic crate in the book starts with the same line for this:

```rust
#![cfg_attr(not(test), no_std)]
```

When Cargo builds the crate for the firmware, `test` is not set and the crate is
`no_std`. When it builds the crate's unit tests, `test` is set, the attribute does
nothing, and the tests get `std`: `Vec`, `format!`, `println!` and the test harness
itself, which needs threads and a process to exit. Nothing the firmware runs changes.

The firmware crates, by contrast, cannot run tests at all. Their programs set
`test = false` in their `[[bin]]` sections, as Chapter 1 showed, because Cargo's test
harness needs `std` and the chip's target has none. That is not a loss, because there
is nothing in a firmware crate worth a unit test: it wires a logic crate to tasks and
peripherals, and the third layer tests that wiring.

### The alarm's decisions

Chapter 6 gave the pipeline its filter and its threshold. To run on a real
thermometer, the alarm needs two things more: a conversion from the TMP102's unit, a
sixteenth of a degree, to the pipeline's hundredths, and a rule for a sensor that stops
answering. Both go into `ch10-testing-logic`, with the filter and the threshold behind
one type:

```rust
/// How many reads in a row may fail before the sensor counts as lost. One failed
/// read can be a glitch on the bus; three in a row are a sensor that is gone.
pub const MISSES_BEFORE_LOST: u8 = 3;

/// The pipeline's temperature, in hundredths of a degree, from the TMP102's
/// sixteenths. A sixteenth is 6.25 hundredths, so the division rounds toward zero.
pub fn pipeline_temperature(temperature: ch09_tmp102::Temperature) -> Temperature {
    Temperature::from_centi(i32::from(temperature.sixteenths()) * 100 / 16)
}

/// What one successful read changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measured {
    /// The smoothed reading.
    pub reading: Reading,
    /// The alarm this reading raised or cleared, if it did.
    pub alarm: Option<Alarm>,
    /// Whether this read ended an outage: the sensor was lost and answers again.
    pub recovered: bool,
}

/// Every decision the alarm makes, from one read to the next.
#[derive(Clone, Debug)]
pub struct Monitor {
    filter: MovingAverage<4>,
    threshold: Threshold,
    /// Failed reads since the last good one.
    misses: u8,
}

impl Monitor {
    pub const fn new(threshold: Threshold) -> Self {
        Self {
            filter: MovingAverage::new(),
            threshold,
            misses: 0,
        }
    }

    /// A temperature read at `at_ms`.
    pub fn measured(
        &mut self,
        at_ms: u32,
        temperature: ch09_tmp102::Temperature,
    ) -> Measured {
        let recovered = self.is_lost();
        if recovered {
            // Readings from before the outage say nothing about now.
            self.filter = MovingAverage::new();
        }
        self.misses = 0;
        let value = self.filter.push(pipeline_temperature(temperature));
        let reading = Reading { at_ms, value };
        let alarm = self.threshold.update(value).map(|transition| Alarm {
            transition,
            reading,
        });
        Measured {
            reading,
            alarm,
            recovered,
        }
    }

    /// A read that failed. Returns `true` on the miss that makes the sensor lost,
    /// and on that one only, so an outage is reported once.
    pub fn missed(&mut self) -> bool {
        self.misses = self.misses.saturating_add(1);
        self.misses == MISSES_BEFORE_LOST
    }
```

`Monitor` knows nothing about buses or time sources. It is told what happened, a
temperature measured at some millisecond or a read that failed, and it answers what
that changed. That shape is what makes it testable. A test can tell it anything, in
any order, as fast as it likes.

Three decisions in it deserve a note. A single failed read is forgiven, since one
NACK can be a glitch on the bus, but three in a row mean the sensor is gone. An outage
is reported once, not on every failed read: `missed` returns `true` only on the read
that reaches the limit, and the counter saturates rather than wrapping back to zero
after 255 misses. And when the sensor answers again, the filter starts afresh, because
readings from before the outage say nothing about the temperature now. The tests pin
each decision down:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use ch06_sensor_pipeline_logic::Transition;

    const fn celsius(degrees: i8) -> ch09_tmp102::Temperature {
        ch09_tmp102::Temperature::from_celsius(degrees)
    }

    fn monitor() -> Monitor {
        let raise_above = Temperature::from_centi(2800);
        let clear_below = Temperature::from_centi(2700);
        Monitor::new(Threshold::new(raise_above, clear_below).expect("ordered"))
    }

    #[test]
    fn converts_sixteenths_toward_zero() {
        let centi = |sixteenths| {
            let tmp102 = ch09_tmp102::Temperature::from_sixteenths(sixteenths);
            pipeline_temperature(tmp102).centi()
        };
        assert_eq!(centi(400), 2500);
        assert_eq!(centi(1), 6);
        assert_eq!(centi(-1), -6);
        assert_eq!(centi(i16::MIN), -204_800);
    }

    #[test]
    fn a_step_to_30_degrees_raises_on_the_third_read() {
        let mut monitor = monitor();
        for at_ms in [250, 500, 750, 1000] {
            assert_eq!(monitor.measured(at_ms, celsius(25)).alarm, None);
        }
        // The window fills with 30 °C: 26.25, 27.50, 28.75 °C.
        let alarms =
            [1250, 1500, 1750].map(|at_ms| monitor.measured(at_ms, celsius(30)).alarm);
        let [None, None, Some(alarm)] = alarms else {
            panic!("expected an alarm on the third read: {alarms:?}");
        };
        assert_eq!(alarm.transition, Transition::Raised);
        assert_eq!(alarm.reading.value, Temperature::from_centi(2875));
    }

    #[test]
    fn three_failed_reads_lose_the_sensor_once() {
        let mut monitor = monitor();
        monitor.measured(250, celsius(25));
        let lost: Vec<bool> = (0..5).map(|_| monitor.missed()).collect();
        assert_eq!(lost, [false, false, true, false, false]);
        assert!(monitor.is_lost());
    }

    #[test]
    fn a_single_failed_read_is_forgiven() {
        let mut monitor = monitor();
        monitor.measured(250, celsius(25));
        assert!(!monitor.missed());
        assert!(!monitor.missed());
        let measured = monitor.measured(1000, celsius(25));
        assert!(!measured.recovered);
        assert!(
            !monitor.missed(),
            "the count starts again after a good read"
        );
    }

    #[test]
    fn after_an_outage_the_filter_starts_afresh() {
        let mut monitor = monitor();
        for n in 0..4 {
            monitor.measured(n * 250, celsius(20));
        }
        for _ in 0..3 {
            monitor.missed();
        }
        // Without the restart the mean would still remember 20 °C: 21.25 °C.
        let measured = monitor.measured(2000, celsius(25));
        assert!(measured.recovered);
        assert_eq!(measured.reading.value, Temperature::from_centi(2500));
    }

    #[test]
    fn the_alarm_survives_an_outage() {
        let mut monitor = monitor();
        for n in 0..4 {
            monitor.measured(n * 250, celsius(30));
        }
        assert!(monitor.threshold().is_raised());
        for _ in 0..3 {
            monitor.missed();
        }
        let measured = monitor.measured(2000, celsius(30));
        assert!(measured.recovered && measured.alarm.is_none());
        assert!(monitor.threshold().is_raised());
    }
}
```

The second test computes what the alarm should do on a step from 25 °C to 30 °C. The
filter averages the last four readings, so three readings at 30 °C give 26.25, 27.50
and 28.75 °C, and only the third is above 28 °C. Keep that number in mind: the
emulated test later in the chapter heats the real thermometer model and expects the
alarm at the third read, at 28.75 °C. The host test is a prediction that the emulator
then confirms.

```text
running 6 tests
test tests::a_single_failed_read_is_forgiven ... ok
test tests::after_an_outage_the_filter_starts_afresh ... ok
test tests::converts_sixteenths_toward_zero ... ok
test tests::a_step_to_30_degrees_raises_on_the_third_read ... ok
test tests::three_failed_reads_lose_the_sensor_once ... ok
test tests::the_alarm_survives_an_outage ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

### Property tests

The tests above check examples, cases chosen by someone who already knows where the
edges are. A *property test* states something that must hold for every input and lets
a library search for an input that breaks it. When it finds one, it *shrinks* it,
trying smaller and simpler inputs that still fail, until it can shrink no further, and
prints that. The book uses `proptest`, pinned with the other test-only crates in the
firmware workspace:

```toml
# For host tests only (Chapter 10): mocks of the embedded-hal traits, async
# ones included, and property tests. Dev-dependencies are never built for a chip.
embedded-hal-mock = { version = "0.11.1", default-features = false, features = [
    "eh1",
    "embedded-hal-async",
] }
proptest = "1.12.0"
# An executor that runs a future on a test's own thread (Chapter 20). With it, a
# host test adds embassy-time's `std` and `generic-queue-16` features (the operating
# system's clock, and a timer queue without an Embassy executor) and
# critical-section's `std` (a lock from std).
futures-executor = "0.3.31"
```

Dev-dependencies are built only for tests, examples and benchmarks, never when
`tools/fw.py` builds a program for a chip, so none of these crates ever needs to compile
for Xtensa or RISC-V. (The third, `futures-executor`, is for Chapter 20.)
`ch06-sensor-pipeline-logic` lists `proptest` under `[dev-dependencies]`, and its
properties live in `tests/properties.rs`:

```rust
proptest! {
    /// Every output lies between the smallest and the largest of the values in the
    /// window it averages: a mean never leaves the range of what it averages.
    #[test]
    fn the_mean_stays_within_its_window(
        values in prop::collection::vec(temperature(), 1..200),
    ) {
        const N: usize = 4;
        let mut filter = MovingAverage::<N>::new();
        for (i, &value) in values.iter().enumerate() {
            let mean = filter.push(value);
            let window = &values[i.saturating_sub(N - 1)..=i];
            let low = window.iter().min().expect("never empty");
            let high = window.iter().max().expect("never empty");
            prop_assert!(low <= &mean && &mean <= high, "{mean} outside {low}..{high}");
        }
    }

    /// Any value, however extreme, held for a full window comes out unchanged.
    #[test]
    fn a_steady_value_comes_out_unchanged(
        before in prop::collection::vec(any::<i32>(), 0..10),
        steady in any::<i32>(),
    ) {
        let mut filter = MovingAverage::<4>::new();
        for centi in before {
            filter.push(Temperature::from_centi(centi));
        }
        let outputs: Vec<_> =
            (0..4).map(|_| filter.push(Temperature::from_centi(steady))).collect();
        prop_assert_eq!(outputs[3], Temperature::from_centi(steady));
    }
}
```

A `proptest!` block contains functions that look like tests, with arguments drawn from
*strategies*. `temperature()` is a strategy of temperatures from -50 °C to 150 °C,
`prop::collection::vec(temperature(), 1..200)` a strategy of vectors of 1 to 199 of
them, and `any::<i32>()` any `i32` at all. Each property runs 256 times by default,
on fresh random inputs, and `prop_assert!` fails a case the way `assert!` fails a
test, but lets proptest go on to shrink it.

The first property says that a mean never leaves the range of what it averages. The
second says that a value held for a whole window comes out unchanged, *any* value. That
second one is less innocent than it looks. Chapter 6's filter sums its window in `i64`
and divides afterward. Suppose someone "simplifies" it to sum in `i32`, the type the
temperatures already have. Every example test still passes, because examples use
temperatures, and four temperatures never overflow an `i32`. The property does not
pass:

```text
---- a_steady_value_comes_out_unchanged stdout ----
thread 'a_steady_value_comes_out_unchanged' panicked at .../core/src/iter/traits/accum.rs:206:1:
attempt to add with overflow
minimal failing input: before = [], steady = -536870913
	successes: 0
	local rejects: 0
	global rejects: 0
```

(Trimmed: the panic message repeats once for every case proptest tried while shrinking.)
The input proptest settled on is no accident. -536870913 is -(2²⁹ + 1): four times -2²⁹
is exactly `i32::MIN`, and four of this value go past it. Proptest found the exact edge
where the sum overflows, and it put an empty `before` next to it, so the input says
plainly that the history does not matter. Would a reading of minus five million degrees
ever reach the filter? Not from a TMP102. But the filter is generic over where its
values come from, and the next sensor may report in millivolts or in raw counts.

When a property finds a bug, copy the shrunk input into an ordinary unit test before
you fix the code. Then the case stays covered even if a later change of strategy no
longer generates it.

The threshold has a property too:

```rust
/// Two ordered limits: the clearing limit at or below the raising one.
fn limits() -> impl Strategy<Value = (Temperature, Temperature)> {
    (temperature(), 0..500)
        .prop_map(|(raise, gap)| (raise, Temperature::from_centi(raise.centi() - gap)))
}

proptest! {
    /// Whatever the values, transitions alternate, starting with a raise, and each
    /// one happens only on the side of its own limit.
    #[test]
    fn transitions_alternate_and_respect_their_limits(
        (raise_above, clear_below) in limits(),
        values in prop::collection::vec(temperature(), 0..300),
    ) {
        let mut threshold =
            Threshold::new(raise_above, clear_below).expect("generated in order");
        let mut expected = Transition::Raised;
        for value in values {
            let Some(transition) = threshold.update(value) else {
                continue;
            };
            prop_assert_eq!(transition, expected);
            match transition {
                Transition::Raised => {
                    prop_assert!(value > raise_above);
                    expected = Transition::Cleared;
                }
                Transition::Cleared => {
                    prop_assert!(value < clear_below);
                    expected = Transition::Raised;
                }
            }
            prop_assert_eq!(threshold.is_raised(), transition == Transition::Raised);
        }
    }

    /// Limits in the wrong order are refused, whichever they are.
    #[test]
    fn reversed_limits_are_refused(
        (raise_above, clear_below) in limits(),
    ) {
        prop_assume!(raise_above != clear_below);
        prop_assert!(Threshold::new(clear_below, raise_above).is_err());
    }
}
```

`limits()` builds a strategy from another one: a raising limit and a gap of less than
5 °C, mapped to two ordered limits. Generating valid inputs this way is better than
generating any two limits and throwing away the invalid ones with `prop_assume!`,
which proptest counts as rejects and gives up on if there are too many. The property
itself is the threshold's contract in four lines: the first transition is a raise,
transitions alternate, a raise happens only above the raising limit and a clear only
below the clearing one.

Property tests pay where a function has a contract you can state without restating
its code: a mean stays in range, a parser reads back what a printer wrote, a state
machine never makes an illegal transition. They do not replace example tests. A
property that recomputes the expected value the way the code does tests nothing, and
examples document what the code is for.

## Drivers against a mock

A driver's job is bytes: which ones it sends, in which order, and what it makes of
the answers. The TMP102 driver of Chapter 9 is generic over `embedded-hal-async`'s
`I2c` trait, so a test can hand it any type that implements the trait, including one
that checks every call. `embedded-hal-mock` provides such types for I²C, SPI, pins,
serial ports and delays. Its `embedded-hal-async` feature adds the async traits, and
the driver's crate takes it as a dev-dependency, with an executor to run async tests:

```toml
# Host tests: a mock bus and delay, and `block_on` to run async tests without an
# executor of their own (Chapter 10).
[dev-dependencies]
embedded-hal-mock = { workspace = true }
embassy-futures = { workspace = true }
```

A mock is given its *expectations*, the transactions the code under test must make,
each with the bytes it must send and the bytes the "device" answers:

```rust
/// The TMP102 with ADD0 to ground.
const TMP102: u8 = 0x48;

#[test]
fn reads_the_temperature_with_one_write_read() {
    // Pointer 0 (the temperature register), then two bytes: 0x1900 is 25 °C.
    let expected = [Transaction::write_read(
        TMP102,
        vec![0x00],
        vec![0x19, 0x00],
    )];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);

    let temperature = block_on(tmp102.temperature());

    assert_eq!(temperature, Ok(Temperature::from_celsius(25)));
    tmp102.release().done();
}
```

`Transaction::write_read(0x48, vec![0x00], vec![0x19, 0x00])` says: expect a write
and then a read, joined by a repeated start, to address 0x48; the write must be the
single byte 0x00, the pointer to the temperature register; answer the read with 0x19
and 0x00. If the driver does anything else, a plain write or a different address or
another pointer, the mock panics with both sides of the mismatch. After the driver is
done, `release()` gives the mock back and `done()` checks that every expectation was
used. A driver that forgets a transaction fails there.

The mock's methods complete immediately; there is no bus to wait for. So the async
test needs no executor with timers and tasks. `embassy_futures::block_on` polls the
future in a loop until it is ready, which here is on the first poll.

The tests are integration tests, in `ch09-tmp102/tests/mock.rs`. Cargo compiles each
file in a crate's `tests/` folder as a separate crate that depends on the library, so
these tests see only the public API, as the firmware does. The unit tests of Chapter
9, inside `src/lib.rs`, test private functions such as the conversions; the mock tests
test what a user of the driver can do.

### What a mock checks

Writing limits is two writes, low limit first:

```rust
#[test]
fn writes_limits_low_then_high() {
    // 26 °C is 416 sixteenths, 0x1A00 in the 12-bit format; 30 °C is 0x1E00.
    let expected = [
        Transaction::write(TMP102, vec![0x02, 0x1a, 0x00]),
        Transaction::write(TMP102, vec![0x03, 0x1e, 0x00]),
    ];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);
    let (low, high) = (Temperature::from_celsius(26), Temperature::from_celsius(30));

    assert_eq!(block_on(tmp102.set_limits(low, high)), Ok(()));
    tmp102.release().done();
}

#[test]
fn a_limit_out_of_range_never_reaches_the_bus() {
    // No transactions expected: any write at all fails the test.
    let mut tmp102 = Tmp102::new(Mock::new(&[]), Address::Ground);
    let hot = Temperature::from_sixteenths(200 * 16);

    let result = block_on(tmp102.set_limits(Temperature::from_celsius(20), hot));

    assert_eq!(result, Err(Error::OutOfRange(hot)));
    tmp102.release().done();
}
```

The second test expects nothing at all. `Mock::new(&[])` has no expectations, so any
transaction fails the test: the driver must refuse a limit the 12-bit format cannot
hold *before* it touches the bus. That is a property of the driver that no test on
real hardware can easily show, since a write you do not see is hard to tell from a
write that did no harm.

The one-shot conversion is the driver's most involved sequence, with a delay in the
middle:

```rust
#[test]
fn a_one_shot_shuts_down_converts_and_waits() {
    let shutdown = POWER_UP | 1 << 8;
    let one_shot = shutdown | 1 << 15;
    let expected = [
        // Read the configuration, then write it back twice: shutdown, then OS.
        Transaction::write_read(TMP102, vec![0x01], POWER_UP.to_be_bytes().to_vec()),
        Transaction::write(TMP102, vec![0x01, 0x61, 0xa0]),
        Transaction::write(TMP102, vec![0x01, 0xe1, 0xa0]),
        // After the wait: OS reads 1, the conversion is done; then the result.
        Transaction::write_read(TMP102, vec![0x01], one_shot.to_be_bytes().to_vec()),
        Transaction::write_read(TMP102, vec![0x00], vec![0x19, 0x00]),
    ];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);
    // The driver must wait the datasheet's worst case, 35 ms, asynchronously.
    let mut delay = CheckedDelay::new(&[Delay::async_delay_ms(35)]);

    let temperature = block_on(tmp102.one_shot(&mut delay));

    assert_eq!(temperature, Ok(Temperature::from_celsius(25)));
    tmp102.release().done();
    delay.done();
}
```

`CheckedDelay` is a mock of `DelayNs`. `Delay::async_delay_ms(35)` expects one async
wait of 35 ms, the datasheet's worst case. A driver that waited with the blocking
`delay_ms` would fail here, as would one that waited 26 ms, the typical time. The
configuration words the mock answers with are built from `POWER_UP` with the bits the
datasheet names, so a reader can check them against the register table: bit 8 is SD,
shutdown, and bit 15 is OS, one-shot. The two writes spell the same words out in bytes:
0x61A0 is the power-up 0x60A0 with SD set, and 0xE1A0 adds OS.

Errors are expectations too. `with_error` makes a transaction fail with an
`embedded-hal` error kind, after the mock has checked that the driver attempted it:

```rust
#[test]
fn a_missing_device_is_a_bus_error() {
    let nack = ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address);
    let expected =
        [Transaction::write_read(TMP102, vec![0x00], vec![0, 0]).with_error(nack)];
    let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);

    let error = block_on(tmp102.temperature()).expect_err("nobody answered");

    assert_eq!(error, Error::Bus(nack));
    assert_eq!(
        error.to_string(),
        "I²C bus: The device did not acknowledge its address"
    );
    tmp102.release().done();
}
```

This checks the whole error path: `?` turns the bus error into `Error::Bus` through
the driver's `From` implementation, and `Display` prints it in the words of
`embedded-hal`'s `ErrorKind`, the same text the emulated run of Chapter 9 printed for
a TMP102 that was not there.

When a mock test fails, the message names the transaction. Here the limits test's
expectations were swapped, high limit first, while the driver wrote the low limit
first, as it should:

```text
thread 'writes_limits_low_then_high' panicked at .../embedded-hal-mock-0.11.1/src/eh1/i2c.rs:206:9:
assertion `left == right` failed: i2c::write data does not match expectation
  left: [3, 30, 0]
 right: [2, 26, 0]
```

Here `left` is what the test expected and `right` what the driver sent, in decimal:
the pointer 2 and 0x1A00, where 3 and 0x1E00 were due. A driver that wrote the high
limit first would fail on the same line, with the two sides exchanged.

### What a mock cannot check

A mock checks the driver against what *you* believe the device does. If you misread
the datasheet, you write the misreading into the expectations, and the test passes.
Chapter 9's driver decodes the 13-bit extended format by looking at bit 0 of the
temperature register. A mock answering 0x4B01 confirms that the driver handles that
word, but not that a real TMP102 in extended mode sends it.

That is what the emulator adds. esp32sim's TMP102 model was written from the same
datasheet by someone else, as a device that keeps its own registers and answers what
it holds. When your driver and the model agree, two independent readings of the
datasheet agree. When they disagree, one of you is wrong, and the datasheet settles
which. A board settles the rest: the parts of the real device that neither of you
read, or that the datasheet does not say.

Ten tests in all cover reads, both formats, the four addresses, both one-shot
outcomes, a configuration write and the missing device:

```text
running 10 tests
test a_limit_out_of_range_never_reaches_the_bus ... ok
test a_configuration_is_written_as_it_reads ... ok
test a_missing_device_is_a_bus_error ... ok
test negative_temperatures_keep_their_sign ... ok
test writes_limits_low_then_high ... ok
test a_one_shot_that_never_finishes_times_out ... ok
test reads_the_temperature_with_one_write_read ... ok
test reading_the_extended_format_changes_how_limits_decode ... ok
test every_address_is_on_the_wire ... ok
test a_one_shot_shuts_down_converts_and_waits ... ok

test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

## Whole firmware in the emulator

esp32sim's command line is a thin layer over its library crates. `esp-soc` holds the
machine, the board models and the device models; `esp32s3` and `esp32s31` hold the
chips. A test can do what the command line does: create a machine for the chip, put a
board around it, load the mask ROM, write the flash image that `espflash save-image`
produced, and reset the core to the ROM's reset vector. From there the test runs the
chip for as much emulated time as it likes, and between runs it reads what the
firmware printed, presses buttons, looks at the display, and changes the devices. The
image is the one you would flash, and nothing in the firmware knows it is being
tested.

The host workspace, `code/host/`, is a separate Cargo workspace, because it builds for
your computer while the firmware builds for the chips. It takes esp32sim's crates by
git, at the revision the book pins:

```toml
# esp32sim's crates at the revision the book pins (plan, decision 10): main at 09d66784,
# 13 December 2026. Both chip crates are renamed, since esp-hal's register crates have the
# same names (`esp32s3`, `esp32s31`).
[workspace.dependencies]
esp-soc = { git = "https://github.com/mikroverk/esp32sim.git", rev = "09d6678441d15be65fe33c1a1f292c8996dc0d6a" }
esp32sim-s3 = { package = "esp32s3", git = "https://github.com/mikroverk/esp32sim.git", rev = "09d6678441d15be65fe33c1a1f292c8996dc0d6a" }
esp32sim-s31 = { package = "esp32s31", git = "https://github.com/mikroverk/esp32sim.git", rev = "09d6678441d15be65fe33c1a1f292c8996dc0d6a" }
esp-periph = { git = "https://github.com/mikroverk/esp32sim.git", rev = "09d6678441d15be65fe33c1a1f292c8996dc0d6a" }
# The command line's crate, for its socket board (Chapter 24): a board in another process.
esp32sim = { git = "https://github.com/mikroverk/esp32sim.git", rev = "09d6678441d15be65fe33c1a1f292c8996dc0d6a" }
```

Both chip crates are renamed, since esp-hal's register crates are called `esp32s3`
and `esp32s31` too, and a reader who has both in one editor should not wonder which
is which. `esp-periph`, the crate of esp32sim's peripheral models, joined them in
Chapter 13, whose tests set the ADC's analog inputs through it, and `esp32sim`, the
command line's own crate, in Chapter 24, for its board in another process. The
workspace also builds every dependency with `opt-level = 3` even in the dev profile.
An unoptimized emulator runs firmware many times slower, and tests build in the dev
profile.

### The harness

`sim-harness` wraps the library calls into an API the size of a test's needs. Its
pieces:

| Item | What it does |
| --- | --- |
| `Firmware::build(chip, package, bin)` | builds the program and its merged image through `tools/fw.py`, so the toolchain rules live in one place |
| `Sim::boot(&firmware, board)`, `Sim::builder(&firmware)` | powers the chip on: mask ROM, image, board, script, devices |
| `run_for(duration)`, `run_until_console(text, timeout)` | runs the chip in emulated time; the second returns when the console prints `text` |
| `console()`, `program_lines()` | everything printed; the program's own lines, without the ROM's and the bootloader's |
| `press(pin, hold)`, `script(text)` | buttons, the encoder, touch and serial input, in esp32sim's script format |
| `frame()`, `report()` | the display's pixels; esp32sim's report on the run |
| `connect_i2c`, `disconnect_i2c`, `SharedDevice` | device models the test holds and changes |
| `golden::check(file, lines)` | compares lines with a golden file, or rewrites it with `SIM_BLESS=1` |

`Board` is an enum of esp32sim's boards (`Board::None`, `Board::Mosaico`,
`Board::WaveshareLcd4b` and the others of Appendix E) and `Board::custom` with devices
in `--device` syntax. It knows which chip each board belongs to and how much flash and
PSRAM the board needs, so a test does not repeat the flags of Chapter 8.

Time in a `Sim` is the chip's. It moves only while a test runs the chip, and
`sim.now()` is the emulated time since power-on, computed from the cycle count. A test
that waits for a line that never comes fails after its timeout in *emulated* time,
however long that takes in wall time. `run_until_console` looks only at what came
after its previous match, so a test can wait for one line after another, and each call
returns the emulated time of its match, which is how tests measure delays.

The harness's first tests boot Chapter 1's program and Trial T1's on both chips, and
compare their output with the golden files that `tools/run_examples.py` keeps:

```rust
/// Boots `bin` on `chip`, waits for `done`, and checks the run against the program's
/// golden file. Returns the simulator for further checks.
fn run_to_done(
    chip: Chip,
    crate_dir: &str,
    package: &str,
    bin: &str,
    done: &str,
) -> Result<Sim, SimError> {
    let firmware = Firmware::build(chip, package, bin)?;
    let mut sim = Sim::boot(&firmware, Board::None)?;
    sim.run_until_console(done, Duration::from_secs(5))?;
    golden::check(
        &golden::firmware_file(crate_dir, bin, chip),
        &sim.program_lines(),
    )?;
    Ok(sim)
}
```

`Firmware::build` runs `tools/fw.py s3 image -p ch01-hello --bin ch01_hello` (or
`s31`), which builds with the chip's toolchain and writes the merged image. Cargo
builds again only what changed, so the second test that needs a program pays nothing
for it. Builds run one at a time, under a lock, because Cargo runs a crate's tests in
parallel threads and two builds of one program would write the same image. The S3's
build needs the Xtensa GCC on `PATH`, as it does for `tools/fw.py`.

### A program written to be tested

`ch10_alarm` is the firmware half of the alarm, in `code/firmware/ch10-testing`. Its
board-support part is three lines, the pins each chip's board wires I2C0 to:

```rust
// Where each chip's board wires I2C0: GPIO8 and GPIO9 on the S3, as in
// Chapter 9; GPIO56 and GPIO3, the Mosaico's, on the S31.
#[cfg(feature = "s3")]
let (sda, scl) = (peripherals.GPIO8, peripherals.GPIO9);
#[cfg(feature = "s31")]
let (sda, scl) = (peripherals.GPIO56, peripherals.GPIO3);
```

The rest is the same on both chips. A ticker reads the thermometer every 250 ms and
hands the result to the monitor; the program prints what the monitor reports and,
every two seconds, the latest reading:

```rust
let mut tmp102 = Tmp102::new(i2c, Address::Ground);
let mut monitor = Monitor::new(threshold);
let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
let mut at_ms: u32 = 0;
loop {
    ticker.next().await;
    // Wraps after 49 days, as every `u32` millisecond count does.
    at_ms = at_ms.wrapping_add(PERIOD_MS);
    match tmp102.temperature().await {
        Ok(temperature) => {
            let measured = monitor.measured(at_ms, temperature);
            if measured.recovered {
                println!("sensor back: {}", measured.reading);
            }
            if let Some(alarm) = measured.alarm {
                println!("{alarm}");
            }
            if at_ms.is_multiple_of(REPORT_EVERY_MS) {
                println!("reading: {}", measured.reading);
            }
        }
        Err(error) => {
            if monitor.missed() {
                println!("sensor lost at {at_ms} ms: {error}");
            }
        }
    }
}
```

The program never ends, as firmware does not. Its harness line tells
`tools/run_examples.py` to stop it at the third report, and to give it a TMP102 on the
`custom` board:

```sh
tools/fw.py s3 run -p ch10-testing --bin ch10_alarm -- --board custom \
    --device 0:0x48:tmp102 --max-seconds 10
```

```text
ch10_alarm: on the esp32s3, alarm above 28.00 °C, cleared below 27.00 °C
reading: 25.00 °C (sampled at 2000 ms)
reading: 25.00 °C (sampled at 4000 ms)
reading: 25.00 °C (sampled at 6000 ms)
```

(Emulated, esp32sim at revision `09d66784`, as every run in this chapter.) That is the
whole story the command line can tell. The model measures 25 °C until something
changes it, nothing on the command line can, and so the alarm never fires. The code
that matters most, the alarm and the lost sensor, never runs. On the S31 it is worse:
the `custom` board is the S3's alone on the command line, so the only run there is
without a thermometer, and it ends with `sensor lost at 750 ms`.

### Device models the test holds

esp32sim's TMP102 model, `esp_soc::devices::PointerThermometer`, has a method
`set_temperature`. The trouble is reaching it. A board hands its devices to the chip's
I²C controllers as `Box<dyn I2cDevice>`, owned by the controller from then on, and a
test cannot get its hands on a box inside the emulator's bus.

So the harness gives the controller something it can share. A `SharedDevice<D>` is a
handle to a device model in an `Rc<RefCell<D>>`:

```rust
/// An I²C device model that the emulated bus and the test share. The firmware reads
/// it over the bus; between runs, the test changes what it measures:
///
/// ```no_run
/// use sim_harness::SharedDevice;
/// use sim_harness::devices::PointerThermometer;
///
/// let tmp102 = SharedDevice::new(PointerThermometer::tmp102());
/// // ... boot with `.i2c_device(0, 0x48, &tmp102)`, run ...
/// tmp102.borrow_mut().set_temperature(30.0);
/// ```
///
/// Do not hold a borrow while the chip runs: the bus borrows the model for every byte,
/// and a `RefCell` borrowed twice panics.
pub struct SharedDevice<D>(Rc<RefCell<D>>);

impl<D> SharedDevice<D> {
    pub fn new(device: D) -> Self {
        Self(Rc::new(RefCell::new(device)))
    }

    /// The model, to look at.
    pub fn borrow(&self) -> Ref<'_, D> {
        self.0.borrow()
    }

    /// The model, to change.
    pub fn borrow_mut(&self) -> RefMut<'_, D> {
        self.0.borrow_mut()
    }
}
```

The harness connects the same cell to the bus, behind a small type that implements
esp32sim's `I2cDevice` trait by borrowing the cell for each call: an address phase, a
byte written, a byte read, a stop. The emulator borrows the model for every byte it
clocks; the test borrows it between runs. They never overlap, because the chip runs
only inside a `Sim` method, which the test calls with `&mut sim`. That is the single
rule of `SharedDevice`: do not keep a `borrow_mut()` guard alive across a run, or the
emulator's borrow panics. `Rc` rather than `Arc` is fine here, since a `Sim` and its
devices live on the test's thread.

Devices connect at boot, through `SimBuilder::i2c_device`, or while the chip runs:

```rust
/// Connects a shared device model to I2C controller `bus` at `address` now, as if
/// a part were plugged in while the chip runs (Chapter 10).
pub fn connect_i2c<D: I2cDevice + 'static>(
    &mut self,
    bus: u8,
    address: u8,
    device: &SharedDevice<D>,
) -> Result<(), SimError> {
    self.connect(bus, address, device.on_bus())
}

/// Removes the device at `address` from controller `bus` now, as if it were
/// unplugged: from then on, nothing answers there.
pub fn disconnect_i2c(&mut self, bus: u8, address: u8) -> Result<(), SimError> {
    self.devices
        .retain(|connected| (connected.bus, connected.address) != (bus, address));
    if self.machine.disconnect_i2c(bus, address) {
        Ok(())
    } else {
        Err(SimError::Setup(format!(
            "no device at {address:#04x} on I2C{bus} of the {}",
            self.chip
        )))
    }
}
```

A device connected at an address replaces whatever the board had there, so a test can
take `Board::custom(["0:0x48:tmp102"])` and swap in its own model, or start from
`Board::None` and wire the parts itself. The second is what the tests here do, and it
works on the S31 as well as on the S3. The harness also connects its devices again
after a chip reset, since the S31's reset rebuilds its I²C controllers and the board's
devices with them.

### Heating the thermometer

Now the test can do what the command line could not:

```rust
#[test]
fn heating_raises_the_alarm_and_cooling_clears_it() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch10-testing", "ch10_alarm")?;
        let tmp102 = tmp102();
        let mut sim = Sim::builder(&firmware)
            .i2c_device(TMP102_BUS, TMP102_ADDRESS, &tmp102)
            .boot()?;
        sim.run_until_console("reading: 25.00 °C (sampled at 2000 ms)", FIRST_REPORT)?;

        tmp102.borrow_mut().set_temperature(30.0);
        let heated = sim.now();
        let raised = sim.run_until_console("alarm raised", SOON)?;
        // Three reads at 30 °C fill the filter's window past 28 °C: 750 ms.
        let delay = raised - heated;
        assert!(
            (Duration::from_millis(700)..Duration::from_millis(800)).contains(&delay),
            "{chip}: raised {delay:?} after heating"
        );

        tmp102.borrow_mut().set_temperature(25.0);
        sim.run_until_console("alarm cleared", SOON)?;
        sim.run_until_console("reading:", SOON)?;

        golden::check(
            &golden_file("ch10_alarm_heated", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
```

It boots `ch10_alarm` on each chip, with a TMP102 the test holds at I2C0's address
0x48, and waits for the first report. Then it sets the model to 30 °C and notes the
emulated time. The model is in continuous mode, so it publishes the new temperature at
once, as a real TMP102 does at its next conversion. The test then waits for the alarm.
The host test of the monitor predicted three reads, which is 750 ms, and the test
checks that window. It sets the model back to 25 °C, waits for the alarm to clear and
for one more report, and compares the program's lines with a golden file of its own:

```text
ch10_alarm: on the esp32s3, alarm above 28.00 °C, cleared below 27.00 °C
reading: 25.00 °C (sampled at 2000 ms)
alarm raised at 28.75 °C (sampled at 2750 ms)
alarm cleared at 26.25 °C (sampled at 3500 ms)
reading: 25.00 °C (sampled at 4000 ms)
```

The S31's file differs only in its first line. Compare it with the host test: the
alarm rose at the third read after the step, at 28.75 °C, as predicted. On the way
down, the window held 30, 30, 30 and 25, then 30, 30, 25 and 25, then 30, 25, 25 and
25. That is 28.75, 27.50 and 26.25 °C, and only the last is below 27 °C, so the alarm
cleared at 3500 ms. The numbers are exact because every step of the computation is in
whole numbers, on the chip and on your computer alike (Chapter 6).

What did this test check that the host test did not? That the program reads the right
bus at the right address on each chip. That esp-hal's I²C driver, the driver of
Chapter 9 and the model agree on every byte. That the ticker fires every 250 ms of
emulated time. That the monitor's results reach the console. And that all of it
happens on two chips with different instruction sets, from one source.

### Unplugging it

A lost sensor is the case you most need to test and are least likely to test by hand,
because on a board it means pulling a wire while the program runs:

```rust
#[test]
fn an_unplugged_sensor_is_lost_once_and_found_again() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch10-testing", "ch10_alarm")?;
        let tmp102 = tmp102();
        let mut sim = Sim::builder(&firmware)
            .i2c_device(TMP102_BUS, TMP102_ADDRESS, &tmp102)
            .boot()?;
        sim.run_until_console("(sampled at 2000 ms)", FIRST_REPORT)?;

        sim.disconnect_i2c(TMP102_BUS, TMP102_ADDRESS)?;
        let unplugged = sim.now();
        let lost = sim.run_until_console("sensor lost at", SOON)?;
        let delay = lost - unplugged;
        assert!(
            (Duration::from_millis(700)..Duration::from_millis(800)).contains(&delay),
            "{chip}: lost {delay:?} after unplugging"
        );
        // Another second without the sensor: still lost, and said only once.
        sim.run_for(Duration::from_secs(1))?;

        sim.connect_i2c(TMP102_BUS, TMP102_ADDRESS, &tmp102)?;
        sim.run_until_console("sensor back: 25.00 °C", SOON)?;
        assert_eq!(sim.console().matches("sensor lost").count(), 1, "{chip}");

        golden::check(
            &golden_file("ch10_alarm_unplugged", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
```

`disconnect_i2c` takes the model off the bus; from then on nothing acknowledges 0x48,
and esp-hal reports a NACK on every read. Three failed reads later, 750 ms, the program
reports the sensor lost, once. After another second the test connects the same model
again, and the next read brings it back:

```text
ch10_alarm: on the esp32s3, alarm above 28.00 °C, cleared below 27.00 °C
reading: 25.00 °C (sampled at 2000 ms)
sensor lost at 2750 ms: I²C bus: The device did not acknowledge its address
sensor back: 25.00 °C (sampled at 4000 ms)
reading: 25.00 °C (sampled at 4000 ms)
```

The error text in the middle is not the test's or the monitor's. It is esp-hal's
error, turned into the driver's `Error::Bus` by `?` and printed through
`embedded-hal`'s `ErrorKind`, the chain the mock test checked with a made-up error.
Here it comes from esp-hal's real driver for the chip's real I²C controller, which
detected a missing ACK on a modeled bus and reported it promptly. The mock could not
tell you that the driver reports a NACK at all, rather than waiting for an answer
forever.

### A device that misbehaves on purpose

A test can also write a device model of its own. Any type that implements esp32sim's
`I2cDevice` trait can sit on the bus, and the harness re-exports the trait for this.
Here is a TMP102 with a loose contact:

```rust
/// A TMP102 with a loose contact: it misses its address on every third write
/// the firmware starts, and the read that write begins fails.
struct LooseContact {
    tmp102: PointerThermometer,
    writes: u32,
}

impl I2cDevice for LooseContact {
    fn start(&mut self, read: bool) -> bool {
        if !read {
            self.writes += 1;
            if self.writes.is_multiple_of(3) {
                // No ACK: the controller sees a NACK, as if nobody were there.
                return false;
            }
        }
        self.tmp102.start(read)
    }

    fn write(&mut self, byte: u8) -> bool {
        self.tmp102.write(byte)
    }

    fn read(&mut self) -> u8 {
        self.tmp102.read()
    }

    fn stop(&mut self) {
        self.tmp102.stop();
    }
}

#[test]
fn a_loose_contact_never_loses_the_sensor() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch10-testing", "ch10_alarm")?;
        let loose = SharedDevice::new(LooseContact {
            tmp102: PointerThermometer::tmp102(),
            writes: 0,
        });
        let mut sim = Sim::builder(&firmware)
            .i2c_device(TMP102_BUS, TMP102_ADDRESS, &loose)
            .boot()?;
        sim.run_for(Duration::from_secs(10))?;

        // Every third read failed, never three in a row: nothing to report.
        let writes = loose.borrow().writes;
        assert!(writes >= 36, "{chip}: only {writes} reads in 10 s");
        let console = sim.console();
        assert!(!console.contains("sensor lost"), "{chip}: {console}");
        assert!(console.contains("reading: 25.00 °C (sampled at 8000 ms)"));
    }
    Ok(())
}
```

`LooseContact` wraps the real model and refuses to acknowledge its address on every
third write. Every temperature read starts with a write, the pointer, so every third
read fails. That is never three in a row, so the monitor must forgive every failure.
After ten emulated seconds, the test checks that the firmware made at least 36 reads
(the wrapper counts them), never reported the sensor lost, and still printed its
readings. *Fault injection* of this kind, a device that fails in a chosen way at a
chosen moment, is how robust firmware is tested. The emulator makes it a page of Rust.

### The tests of Chapters 6 and 9

The same crate, `code/host/firmware-tests`, holds the emulated tests of the earlier
chapters. Chapter 6's pipeline promised a golden test:

```rust
#[test]
fn the_pipeline_raises_and_clears_one_alarm() -> Result<(), SimError> {
    let mut runs = Vec::new();
    for chip in Chip::ALL {
        let firmware =
            Firmware::build(chip, "ch06-sensor-pipeline", "ch06_sensor_pipeline")?;
        let mut sim = Sim::boot(&firmware, Board::None)?;

        sim.run_until_console(
            "reporter: alarm raised at 28.11 °C (sampled at 3400 ms)",
            Duration::from_secs(5),
        )?;
        sim.run_until_console(
            "reporter: alarm cleared at 26.91 °C (sampled at 6200 ms)",
            Duration::from_secs(4),
        )?;
        sim.run_until_console("ch06_sensor_pipeline: done", Duration::from_secs(4))?;

        let lines = sim.program_lines();
        golden::check(
            &golden::firmware_file(
                "ch06-sensor-pipeline",
                "ch06_sensor_pipeline",
                chip,
            ),
            &lines,
        )?;
        runs.push(lines);
    }
    // Every line but the first, which names the chip, is the same on both.
    assert_eq!(runs[0][1..], runs[1][1..]);
    Ok(())
}
```

It waits for the alarm lines one after another, checks the golden file that
`tools/run_examples.py` checks, and then checks something the command line cannot see
in one run: the two chips print the same lines, except the first.

Chapter 9's `ch09_tmp102` always read 25 °C, because the model's temperature had no
flag. With a model the test holds, it reads a cold part:

```rust
#[test]
fn reads_a_cold_thermometer() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch09-i2c-drivers", "ch09_tmp102")?;
    let tmp102 = tmp102();
    // Below zero, and a whole number of sixteenths, so the reading is exact.
    tmp102.borrow_mut().set_temperature(-12.3125);
    let mut sim = Sim::builder(&firmware)
        .i2c_device(TMP102_BUS, TMP102_ADDRESS, &tmp102)
        .boot()?;
    sim.run_until_console("ch09_tmp102: done", Duration::from_secs(5))?;

    let lines = sim.program_lines();
    let has = |wanted: &str| lines.iter().any(|line| line == wanted);
    let readings = lines
        .iter()
        .filter(|line| *line == "temperature: -12.3125 °C")
        .count();
    assert_eq!(readings, 4, "{lines:#?}");
    // Below both windows of limits, so the alert stays off; the one-shot agrees.
    assert!(
        has("limits 20.0000 °C and 24.0000 °C: alert false"),
        "{lines:#?}"
    );
    assert!(
        has("limits 26.0000 °C and 30.0000 °C: alert false"),
        "{lines:#?}"
    );
    assert!(has("one-shot: -12.3125 °C"), "{lines:#?}");
    Ok(())
}
```

-12.3125 °C is a whole number of sixteenths, -197, so the driver's exact printing
shows it as it is. The test runs the driver's negative decoding against an independent
model, through the real controller, and finds both alert windows quiet, since the part
is below both.

### When an emulated test fails

A failing test should say what went wrong without a debugger. The harness's errors
carry the chip, the emulated time, and the program's last lines. If the heating test
set the model to 27.5 °C, below the raising limit, the alarm would never come:

```text
---- heating_raises_the_alarm_and_cooling_clears_it stdout ----
[emu] --exit-on "reading: 25.00 °C (sampled at 2000 ms)" matched on usb at t=2.007s
Error: the s3 did not print "alarm raised" by 4.007 s
console, last lines:
ch10_alarm: on the esp32s3, alarm above 28.00 °C, cleared below 27.00 °C
reading: 25.00 °C (sampled at 2000 ms)
reading: 27.50 °C (sampled at 4000 ms)
```

The test ran for its timeout of two emulated seconds after the first report and
stopped. The last lines show the firmware reading 27.50 °C and doing exactly what it
should with it. The `[emu]` line is esp32sim's own: `run_until_console` uses the
emulator's `--exit-on` mechanism to stop at a line without polling, and the library
reports each match on standard error. Cargo shows a test's output only when it fails,
so the line is noise you see next to a failure, never in a passing run.

Tests return `Result<(), SimError>` and use `?` on every harness call. When a test
function returns an error, Rust's test harness prints it with `Debug`, so `SimError`'s
`Debug` prints the same text as its `Display`, the message above. A `Stopped` error,
for a chip that faulted, names the exception the same way, and `sim.report()` holds
esp32sim's report on the run so far, with the registers the chip's model refused. When
an emulated test fails and a board run works, that list is the first place to look.

## Determinism and golden files

Every emulated test in this chapter gives the same result on every run, on every
computer, down to the cycle. That is not luck. Time in the emulator is the chip's
cycle count, inputs arrive at emulated times (a script's actions, a test's changes
between runs), and nothing in a run reads the host's clock or its random numbers. The
harness checks this about itself: `a_run_repeats_exactly` boots `ch01_hello` twice and
compares the emulated time of the last line and the whole console, byte for byte.

Determinism is what makes golden files work. A *golden file* is the output a run must
produce, kept in the repository. A run passes when its output matches. The book's
golden files list the program's console lines, and a run matches when every line of
the file appears in the run's output in the same order. Other lines may come between
them, so you can trim a golden file by hand to what matters. `SIM_BLESS=1 cargo test`
rewrites the files from the runs instead of comparing, and `tools/run_examples.py
--bless` does the same for the programs' own goldens. A rewritten golden file shows up
in `git diff`, where a reviewer reads it like code.

Some things break determinism, and a test must avoid them or pin them:

- esp32sim's `--realtime` and `--web` pace the chip by the wall clock. The harness
  never sets them.
- A network connected through NAT to the real internet answers when it answers.
  Part IV's tests use the emulator's virtual access points and servers inside the test
  instead.
- SNTP without a fixed epoch gives the time of day you run the test.
- The host's random numbers, if a test feeds them to a model. Seed them, as the
  simulated sensor of Chapter 6 seeds its generator.

Golden files can become a burden: a test that fails on every harmless change gets
re-blessed without being read, and then it checks nothing. Four habits keep them
cheap.

- **Print what the test is about.** `ch10_alarm` prints a reading every two seconds,
  not four times a second, and the alarm's transitions. A golden of every read would
  be longer and say less.
- **Keep times where timing is the point.** The alarm's sample times are in the
  golden because when the alarm rises is the behavior under test. A boot message with
  a timestamp is not, and changes with every startup change.
- **One golden per chip.** The chips differ. Their names differ in every first line,
  and T1's ticks fell 6 ms later on the S3 than on the S31, because the two chips
  start their clocks at different moments (Chapter 5).
- **Move the emulator on purpose.** A new esp32sim revision can move a golden: a model
  fixed, a boot that takes a few more cycles. Moving the pinned revision is a commit of
  its own, with its golden changes in the same commit and an explanation of each.

## Running every check

The book has no continuous integration service, by decision (plan, decision 13). Its
checks run on the author's machine before every commit, from one command:

```sh
. ~/export-esp-1.98.sh    # the Xtensa GCC for the S3 (or ~/export-esp.sh, Appendix A)
python3 tools/run_examples.py --tests
```

`run_examples.py` builds every program for every chip its harness line names, runs it in
esp32sim's command line, and compares it with its golden file. `--tests` then runs
`cargo test` on every chip-independent crate of the firmware workspace, the logic crates
and the TMP102 driver, and finally on the whole host workspace, the harness and every
chapter's emulated tests. Format and Clippy (`cargo fmt --check`,
`cargo clippy -- -D warnings`) run beside it, per workspace and per chip. With this
chapter's tests the host workspace has ten emulated tests, most of them on both chips,
and on the author's laptop they take about 50 seconds once the firmware is built. Each
later chapter adds its own.

The two tools overlap on purpose. `run_examples.py` checks every program as a reader
runs it, through the command line, with the flags in the program's harness line. The
host tests check what a program does when something changes during a run, which the
command line cannot express, and they check the harness itself against the command
line: both read the same golden files and agree.

For a project of your own on a CI service, the same checks make four jobs:

1. **Format and lint:** `cargo fmt --check` and `cargo clippy -- -D warnings` for each
   chip's target and for the host.
2. **Host tests:** `cargo test` on the logic crates. These need only stable Rust and
   run on any runner in seconds; make them the first gate.
3. **Firmware builds:** both chips, with espup's `esp-1.98` and its GCC for the S3 and
   stable Rust for the S31, then espflash's images. Cache the toolchains and both
   target directories, which are most of the job's time.
4. **Emulated tests:** the host workspace's `cargo test`, with the mask ROMs from
   esp-rom-elfs in a folder named by `ESP32SIM_ROM_DIR`. They use esp32sim as a
   library, so the job needs no esp32sim binary; `run_examples.py` does.

Run the first three on every push. The emulated tests are fast enough for every push
too. Long scripted runs, such as the 30-second motion script of Chapter 9 or the
display goldens of Part III, can move to a nightly job if they grow slow.

The book's own repository is a smaller case. Its GitHub Actions workflow
(`.github/workflows/ci.yml`) runs `tools/check.py` on every push and pull request:
format and lint for the host, the logic crates' tests, and the host workspace's
tests without the emulated ones, none of which needs an ESP toolchain. The firmware
and the emulated tests run locally with `run_examples.py --tests`, where both
toolchains and their build caches already are. `tools/check.py --chips` adds the
lint for each chip's target.

## What each layer can and cannot catch

Here are real mistakes from the book's chapters so far, and the first layer that would
catch each one:

| Mistake | First caught by |
| --- | --- |
| The filter summing in `i32` overflows on extreme values | a property test on the host |
| The threshold raising twice without a clear between | a property test on the host |
| A 12-bit temperature shifted as a `u16`, so -25 °C reads as 4071 °C (Chapter 9) | a unit test of the conversion |
| Limits written high first, or to the wrong pointer | a mock test |
| A one-shot that waits 26 ms, or waits blocking | a mock test |
| A driver that writes an out-of-range limit before checking it | a mock test with no expectations |
| The wrong I²C pins for a chip, or the wrong controller | an emulated test (no ACK) |
| A task that blocks, starving the others (Chapter 5) | an emulated test (a line that never comes) |
| A sensor at a different address on one board | an emulated test with that board |
| A register esp-hal writes that the emulator does not model | the emulator's report, then a board |
| An I²C bus that fails at 400 kHz with long wires and weak pull-ups (Chapter 9) | a board only |
| A thermometer that reads half a degree high | a board and a reference only |

The pattern is the one the layers' table promised. The host catches what is wrong in
the logic, the mock what is wrong in the bytes, and the emulator what is wrong in the
assembly of the pieces on a chip. Physics, analog behavior and the parts of a device
that nobody wrote down are left to a board.

One more limit belongs here, and Chapter 4 already showed it. The emulator's timing is
its own. A modeled bus has no capacitance, and an instruction takes the model's
cycles, not the silicon's. Chapter 4 told of a gap of that kind: until the revision
the book pins, esp32sim counted the S3's timer groups at twice the rate esp-hal
selects, and every timer-group period came out halved. A test that asserts on time, as
the heating test does, checks the firmware's arithmetic about time against the
emulator's clock, not a margin on real hardware.

## Putting it together: the alarm, tested three ways

The Lab Monitor's alarm is now covered at every layer, and each layer checks the same
behavior from its own side:

- On the host, `ch10-testing-logic`'s tests predict that a step to 30 °C raises the
  alarm on the third read, at 28.75 °C, and that three failed reads lose the sensor
  once. Chapter 6's properties hold the filter and the threshold to their contracts
  for any input.
- Against the mock, the TMP102 driver's tests check every byte the monitor's readings
  depend on, including the error that becomes a lost sensor.
- In the emulator, `ch10_alarm` on both chips raises the alarm at the third read, at
  28.75 °C, 2750 ms into the run; loses the sensor 750 ms after it is unplugged, once;
  finds it again; and forgives a loose contact for ten seconds.

The harness becomes the Lab Monitor's test bench from here on. Chapter 11 compares
display frames with `frame()`, Chapter 24 puts the Lab Monitor's own board model into
it, and Chapter 25 runs the capstone's golden tests on both chips.

> [!NOTE]
> **S31:** Every test of `ch10_alarm` runs on both chips, the device models on I2C0
> included. On the S31 the harness wires the thermometer through esp32sim's library,
> which the command line cannot do: its `custom` board is the S3's only.

> [!NOTE]
> **Emulator:** esp32sim's I²C models answer every transaction at once and convert
> instantly. A TMP102 converts every 250 ms at its default rate, so on a board a new
> temperature appears up to a quarter of a second later than in the emulator. A
> test that asserts on the alarm's timing checks the firmware's arithmetic, with the
> sensor's own delay left out.

## On a board

The emulated tests do not replace a board before a release. They make the board run
short. Flash `ch10_alarm` on an S3 with a TMP102 on GPIO 8 and GPIO 9, as in Chapter 9,
and compare its console with the golden file: the readings will not be 25.00 °C, and
they will wander by a few hundredths. Warm the sensor with a finger, and the alarm
rises a few readings after the temperature crosses 28 °C. Pull SDA, and the sensor is
lost 750 ms later.

Keep a short checklist per release for what only silicon shows: the bus at full speed
with your real wiring, the sensor's accuracy against a reference, behavior across a
power cycle, and anything the emulator's report listed as unmodeled. Chapter 26 turns
that checklist into a procedure.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no
> TMP102 wired, `ch10_alarm` printed "sensor lost at 750 ms". The sensor was missing
> from the start, and 750 ms is the time the emulated test measures from unplugging it
> to the same line (2,000 to 2,750 ms in its golden file). The readings and the alarm
> wait for a sensor.

## Common pitfalls

- **Logic in the firmware crate.** A decision inside the program's loop cannot be
  tested on the host. Move it into the logic crate, behind a type that is told what
  happened and answers what changed.
- **A chip feature on a logic crate.** One `esp-hal` dependency, even optional, ties
  the crate to a chip, and `cargo test` on the host fails to build. Logic crates
  depend only on crates that build anywhere, such as `heapless`, the `embedded-hal`
  traits, `embedded-graphics` and `libm`, and on each other.
- **Forgetting `done()` on a mock.** Only `done()` checks that every expected
  transaction came. embedded-hal-mock 0.11 makes a forgotten call hard to miss: a mock
  dropped without it writes a red warning to standard error and panics, so the test
  fails even when the driver did everything right. End every mock test with
  `release()` and `done()`.
- **Expectations copied from the driver.** A mock test whose bytes came from running
  the driver and printing what it sent checks nothing. Take them from the datasheet.
- **Holding a `SharedDevice` borrow across a run.** `let t = tmp102.borrow_mut();`
  followed by `sim.run_for(...)` panics inside the emulator. Change the model in one
  statement, as the tests do.
- **Waiting for a line that comes earlier.** `run_until_console` looks only after its
  previous match, so waiting for "alarm raised" after the line was printed waits until
  the timeout. Wait in the order things happen.
- **Re-blessing without reading.** `SIM_BLESS=1` makes every golden test pass. Read the
  diff it produces before you commit it.
- **Timing assertions that are too tight.** Emulated time is exact, but your
  arithmetic about it may not be: the heating test allows 700 to 800 ms for a delay of
  three 250 ms periods, since the test's own moment of heating falls between two reads.

## Summary

- Firmware tests come in three layers: logic on the host, drivers against a mock, and
  whole images in the emulator. Each catches what the one before cannot see, and the
  first is the cheapest.
- Logic crates are `#![cfg_attr(not(test), no_std)]`, have no chip features, and test
  with `cargo +stable test -p <crate>`. Firmware crates set `test = false` and are
  tested in the emulator.
- Property tests with `proptest` state what must hold for every input; strategies
  generate inputs, and failures shrink to a minimal case, which belongs in a unit test.
- `embedded-hal-mock`'s `Mock` and `CheckedDelay` check a driver's transactions byte
  for byte, async ones with the `embedded-hal-async` feature and
  `embassy_futures::block_on`. `with_error` injects bus errors and `done()` checks
  that nothing was skipped. A mock checks your reading of the datasheet, not the device.
- `sim-harness` boots the image you would flash in esp32sim's library:
  `Firmware::build`, `Sim::boot` or `Sim::builder`, `run_until_console`, `run_for`,
  `program_lines`, `frame`, `report` and `golden::check`.
- `SharedDevice` gives a test a handle to a device model on the bus: it can change
  what the model measures, `connect_i2c` and `disconnect_i2c` plug and unplug it, and
  a model of the test's own can fail on purpose.
- Emulated runs are deterministic, so golden files work. Keep them short, one per chip,
  with times only where timing is the point, and review every rewrite.
- `tools/run_examples.py --tests` runs every program, every host test and every
  emulated test with one command.

## Exercises

1. **A property for the conversion.** Write a property test for
   `pipeline_temperature`: for every TMP102 temperature, the result is less than one
   hundredth of a degree from the exact value, and it never has a larger magnitude
   than the exact value. Does it hold for `i16::MIN`?
   *Hint:* compare in `f64`: the exact value is `f64::from(sixteenths) * 6.25`. Use
   `any::<i16>()` and `ch09_tmp102::Temperature::from_sixteenths`.

2. **The alarm in extended mode.** Write a mock test in which the driver reads the
   temperature register as 0x4B01, then a host test of the monitor fed with the
   temperature that word decodes to. Which alarm event comes, and at which reading?
   *Hint:* 0x4B01 is 150 °C in the 13-bit format. One reading at 150 °C after three at
   25 °C makes a mean of 56.25 °C.

3. **A sensor that warms up slowly.** Write an emulated test that raises the model's
   temperature by 0.25 °C every 250 ms from 25 °C, between `run_for` calls, and checks
   at which sample time the alarm rises. Predict the time from the filter first.
   *Hint:* the filter lags a ramp by one and a half periods. The model must pass
   28 °C plus that lag before the mean does.

4. **A stuck sensor.** Write a device model of your own that acknowledges and answers,
   but always the same two bytes, whatever the pointer: a TMP102 whose register file
   is stuck. What does `ch09_tmp102` print, and which of its checks would catch a part
   like this on a board?
   *Hint:* implement `I2cDevice` with `write` returning `true` and `read` returning
   the bytes in turn. The configuration will decode from the same word as the
   temperature.

5. **Lost and raised.** Unplug the sensor while the alarm is raised, and plug it back
   in at 25 °C. Predict the lines `ch10_alarm` prints, then write the test and bless
   its golden file. Is the program's behavior right for a lab, where an alarm should
   not clear itself without a good reading?
   *Hint:* the monitor keeps the threshold's state through an outage and restarts the
   filter. The first reading after the outage is 25.00 °C, below the clearing limit.
