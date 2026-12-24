# Touch Input

A capacitive touch panel is a grid of electrodes under the glass and a small controller
that measures how a finger changes their capacitance. The controller does the hard part:
it scans the grid many times a second, finds the contacts, filters out noise and turns
each contact into a coordinate. What reaches your firmware is an I²C device with a few
registers that say how many fingers are down and where. Many controllers also pull an
interrupt line low when they have something to report, so the firmware does not have to
keep asking.

That makes touch look like Chapter 9 again, and the drivers are short. The interesting
parts are around them. The Lab Monitor's boards carry four controllers, and each reports
points in its own register layout, with its own idea of when a report is new and when
a touch has ended. The user interface above them should not care, so this chapter puts
one trait between the drivers and everything else. Above the trait, a stream of raw
points has to become intentions: a tap, a long press, a swipe to the next page. That is
a state machine with timing rules, the kind of logic that is easy to get almost right,
so it lives in a `no_std` crate with host tests for every case the chapter could think
of, and property tests for the cases it could not.

The emulator makes touch testable in a way a finger is not. A script presses, moves and
releases at exact emulated times, and the `--web` page turns your mouse into a finger
when you want to explore. The same script gives the same gestures on every run, so the
console output can be a golden file.

**In this chapter you will learn:**

- how capacitive touch controllers report points, and how four of them differ
- how to wait for touch on an interrupt line, and when polling is the better choice
- how to map a controller's coordinates to the display, for turned and round panels
- how to hide four controllers behind one `TouchController` trait
- how to recognize taps, long presses and swipes in a host-tested state machine
- how to follow several fingers by their IDs, from a script
- how to drive touch from emulator scripts and the `--web` page, and test the results

## What runs where

Every run in this chapter is emulated, in esp32sim 0.5.0, on the board the table names.

| Program | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| `ch15_touch_trace` | `waveshare-amoled18-v2`: CST820 with an interrupt line | `mosaico`: CST9220 with an interrupt line |
| `ch15_gestures` | `waveshare-lcd4b`: GT911, polled | `mosaico`: CST9220 with an interrupt line |
| `ch15_two_fingers` | `waveshare-amoled175`: CST9217 with an interrupt line, two fingers from a script | no: esp32sim gives the Mosaico's CST9220 one finger |
| `ch15_multitouch` | `custom` with an FT5x06, three fingers from a script | no: the `custom` board is the S3's in the CLI |

Touch itself has no gap between the chips: the drivers need only an I²C bus and a GPIO
input, which esp-hal 1.3.0 has on the S31, and the panels are Chapter 14's. Only the two
programs with several fingers stay on the S3, because only S3 boards in esp32sim take a
second finger. The code is in `ch15-touch-logic`, which holds the drivers, the trait,
the transform, the gesture recognizer and what the programs draw, all tested on the
host, and in `ch15-touch`, which holds the boards' wiring, the sampler and the four
programs.

## How a touch controller talks

Every controller in this chapter works the same way at heart. It scans its electrodes
on its own schedule, typically 60 to 120 times a second, and keeps the result of the
last scan in a small block of registers: a count of the contacts, then one record per
contact with an ID and the coordinates, sometimes a size or a pressure. The host reads
that block over I²C, ideally in one transaction, so that the count and the records come
from the same scan. Coordinates are the controller's own: usually the panel's pixels,
because the controller was configured for the panel at the factory, but not always.

The differences are in the details, and they are what a driver is for. The logic
crate's common types come first: a point, and the points of one report.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/lib.rs:point}}
```

`Touches` is a `heapless::Vec` with room for five points, the most any of these
controllers reports. A report is a value: no allocation, no lifetimes, cheap to copy
into a channel.

The errors follow Chapter 9's pattern: the bus's own error inside the driver's, a
`Display` that a person can read, `core::error::Error`, and a `From` conversion so that
`?` works on bus calls. Two errors are touch-specific: something answered at the address
but is not the expected chip, and a report that breaks the controller's own rules.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/lib.rs:error}}
```

### The GT911

Goodix's GT911 is on the Waveshare ESP32-S3-Touch-LCD-4B, and on a great many other
panels: it is perhaps the most common capacitive controller on hobby boards. Its
registers have 16-bit addresses, sent high byte first, and it answers at one of two I²C
addresses, chosen by the level of its INT pin while its reset is released:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gt911.rs:address}}
```

The registers the driver uses come from Goodix's programming guide, as Linux's `goodix`
driver and esp32sim's model use them:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gt911.rs:registers}}
```

`new` checks the product ID, four ASCII bytes that read "911" and a zero, and reads the
resolution from the configuration block. The configuration is the controller's
description of its panel; the GT911's coordinates run from 0 to that resolution, which
is why the driver reports it instead of assuming the panel's.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gt911.rs:new}}
```

The pattern `[b'9', b'1', b'1', 0, low, high]` checks the ID and takes the firmware
version apart in one step; anything else falls into the `else` branch with the bytes
it found.

The GT911's one rule that every driver must follow is in its status register. Bit 7,
"buffer ready", says that a new report is waiting; bits 3 to 0 say how many points it
holds. After reading a report, the host writes 0 to the status register. Until it does,
the GT911 keeps the report it has and writes no new one, so a driver that forgets the
write sees the first touch forever.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gt911.rs:read}}
```

The read takes the status and the first point in one transaction of nine bytes, and the
other points only when there are some: one finger is by far the common case. When the
buffer is not ready, nothing has changed since the last report, and the driver returns
the last one. That is the difference between "no new data" and "no finger", and it
matters: a driver that returned an empty report for "not ready" would make every finger
flicker between down and up whenever the host read faster than the controller scanned.
A count over five is a corrupted report. The driver hands the buffer back anyway, so
the next scan can land, and reports the error.

### The CST820

Hynitron's CST820 is on Waveshare's ESP32-S3-Touch-AMOLED-1.8 V2. It is a one-finger
controller of the CST816 family, with 8-bit registers and a report of five bytes
starting at register 0x02: the number of fingers, then x and y, each as a high nibble
and a low byte. Its chip ID sits at 0xA7.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/cst820.rs:registers}}
```

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/cst820.rs:read}}
```

The CST820 has no status to clear and no resolution register: it reports in the panel's
pixels, and the board says what those are, so `Cst820::new` takes the resolution as an
argument. When no finger is down, the coordinate registers still hold the last position.
The driver ignores them; only the count says whether a finger is there.

### The CST9220 and the CST9217

The ESP-Mosaico's CST9220 is a newer Hynitron part, and it shows how varied "a few
registers" can be. Its registers are 16 bits wide, written as two bytes; some two-byte
writes are commands rather than addresses; and the identity block can only be read in
an "info" mode. Its sibling, the CST9217 on Waveshare's 1.75-inch round AMOLED board,
answers the same way at the same address and differs in its chip ID, so one driver,
`Cst92xx`, serves both. The layout here is the one Espressif's
`esp_lcd_touch_cst9220` driver and SensorLib's `TouchDrvCST92xx` read, as esp32sim's
shared model documents it:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/cst92xx.rs:registers}}
```

The chip ID says which member answered. A `TryFrom<u16>` turns it into one of the two
the driver knows, and gives back any other number, for the error:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/cst92xx.rs:chip}}
```

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/cst92xx.rs:new}}
```

`let [_, _, chip_low, chip_high, firmware @ ..] = id` binds the last four bytes as an
array of four, which `u32::from_le_bytes` takes directly.

A report is a sequence of five-byte records with a twist: the record count and a marker
byte, 0xAB, sit between the first record and the others. A record packs the finger's
status and ID into its first byte, the high eight bits of x and of y into the next two,
and both low nibbles into the fourth:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/cst92xx.rs:record}}
```

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/cst92xx.rs:read}}
```

`split_first_chunk::<5>` gives the first record as a `&[u8; 5]` and the rest as a slice,
which a slice pattern splits into the count, the marker and the other records;
`as_chunks::<5>` cuts those into arrays. The marker is the driver's check that it read
a real report: a bus glitch or a controller still starting up gives bytes without it.
After every read, the host acknowledges the report by writing its address and the
marker.

Each record carries its finger's ID in its first byte, and the CST9217 on the 1.75-inch
board reports two fingers that way: the first record, the count and the marker, then
the second record.

### The FT5x06

FocalTech's FT5x06 family is the fourth, and the one that reports up to five fingers.
None of esp32sim's boards for the book's two chips has one built in, but the `custom`
board can carry one (`--device 0:0x38:ft5x06`), and it is on many panels sold for hobby
boards. TD_STATUS at 0x02 holds the count, and five records of six bytes follow:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/ft5x06.rs:registers}}
```

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/ft5x06.rs:record}}
```

The record's two top bits are an event: "press down" and "contact" mean a finger on the
glass, "lift up" means the finger just left, and "no event" marks an empty slot. The
`read` takes the count and all five records in one transaction of 31 bytes, and keeps
the records whose event is a finger.

### Four controllers side by side

| Controller | Board | Address | Report | A report ends with |
| --- | --- | --- | --- | --- |
| GT911 | `waveshare-lcd4b` | 0x14 or 0x5D | status, then 8 bytes a point, up to 5 | the host writing 0 to the status |
| CST820 | `waveshare-amoled18-v2` | 0x15 | count, then x and y, one finger | nothing |
| CST9220, CST9217 | `mosaico`, `waveshare-amoled175` | 0x5A | records of 5 bytes, count and marker after the first | the host writing an acknowledgment |
| FT5x06 | `custom` | 0x38 to 0x3E | count, then 6 bytes a point, up to 5 | nothing |

> [!NOTE]
> **Emulator:** each model answers what its driver reads, with one finger except the
> CST9217's two and the FT5x06's five. The GT911, CST820 and CST92xx models report the
> finger as it is when the firmware reads, with one exception: a tap that lifts before
> its press was read is kept, and reported once as down, at its last position, then as
> up. On the Mosaico and the 1.75-inch board, the interrupt line falls again every
> millisecond until the release has been read, so a driver that reads once per falling
> edge gets both reports. (Until pull request #458, merged on 8 December 2026, the
> CST9220's model kept no such tap: one that lifted between two reads was never seen.)
> The FT5x06 model holds five slots, and the `custom` board passes it the script's
> touches, contacts 0 to 4, and the page's pointer as contact 0. Its identity reads 0x55
> (FT5x06) from FocalTech (0x11).

### Testing the drivers on a mock bus

The drivers are generic over `embedded-hal-async`'s `I2c`, so Chapter 10's mock bus
checks them on the host, byte for byte. The answers in these tests are the bytes
esp32sim's models give, which keeps the host tests and the emulated runs honest with
each other. The GT911's status rule, tested:

```rust
{{#include ../../code/firmware/ch15-touch-logic/tests/drivers.rs:gt911}}
```

The mock fails the test if the driver skips the write that clears the status, or makes
it when the buffer was not ready. The CST9220's test checks the packed nibbles with a
point whose x and y differ in every nibble, (300, 123), and the acknowledgment after
each report; the CST9217's and the FT5x06's check two fingers in one report:

```rust
{{#include ../../code/firmware/ch15-touch-logic/tests/drivers.rs:cst9217}}
```

The file has ten tests in all, run with `cargo test -p ch15-touch-logic`.

## One trait for four controllers

The programs above the drivers need one thing from a controller: the points down now.
That is the trait:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/lib.rs:trait}}
```

`read` is an `async fn` in a trait, which Rust has allowed since 1.75. The compiler
warns about it in a public trait (the `async_fn_in_trait` lint) because the futures it
returns cannot be required to be `Send`, so a caller cannot move them to another thread.
Embassy runs each task on one executor and never moves its futures, so that does not
matter here; `embedded-hal-async` allows the same lint for the same reason.

The associated type `BusError` keeps the bus's own error in the driver's error, as
Chapter 9 did, without a `Box<dyn Error>` the chip has no heap for. `resolution`
gives the range of the controller's coordinates, which the next sections need to map
them onto the display.

Notice what the trait leaves out. It says nothing about waiting for a touch, because
waiting depends on the board: whether the controller's interrupt line is wired, to
which pin, and what the line does. It says nothing about the display either. Keeping
the trait to "what is down now" lets the four drivers stay small, under 180 lines each
with their comments, and keeps the board's wiring out of them.

## Interrupt or poll

When should the firmware read the controller? There are two answers. If the
controller's interrupt line is wired to a GPIO, the firmware can sleep until the line
says there is something to read. If it is not, the firmware reads on a timer and asks
the controller each time whether anything changed. The chapter's sampler does both, the
same way for every board:

```rust
{{#include ../../code/firmware/ch15-touch/src/sampler.rs:period}}
```

```rust
{{#include ../../code/firmware/ch15-touch/src/sampler.rs:wake}}
```

```rust
{{#include ../../code/firmware/ch15-touch/src/sampler.rs:sampler}}
```

With an interrupt line, the sampler sleeps on it while no finger is down. When one
lands, the controller pulls the line low, `wait_for_low` returns (Chapter 5's async
GPIO: the task sleeps, and the GPIO interrupt wakes it), and the sampler reads. While
the finger stays down, the sampler reads every 15 ms on a timer, because the line stays
low and has nothing more to say. When a read finds no finger, the sampler goes back to
the line.

The `wait_for_high` before `wait_for_low` handles a detail of the Mosaico's controller.
Its line is low while a finger is down and for a millisecond after it lifts, so that the
host is sure to read the release. If the sampler waited for "low" right after reading
the release, it would find the line still low and read again, for a millisecond's worth
of pointless reads. Waiting for "high" first skips that. On the 1.8-inch AMOLED board,
whose line rises as soon as the finger lifts, `wait_for_high` returns at once.

The waiting and the reading are two methods for a reason. A program that wants to stop
after a while without touches puts a timeout on the wait, as the next sections do with
`with_timeout`. Canceling a wait is harmless: the GPIO driver stops listening and that
is all. Canceling a read halfway through an I²C transaction would leave the bus driver
in the middle of a transfer. With the two apart, a timeout can only ever cut a wait.

The boards wire it like this:

```rust
{{#include ../../code/firmware/ch15-touch/src/amoled18.rs:start}}
```

```rust
{{#include ../../code/firmware/ch15-touch/src/mosaico.rs:start}}
```

The pin is configured with a pull-up, because many touch controllers only ever drive
their interrupt line low and leave it floating otherwise (the emulator drives the level
either way).

> [!NOTE]
> **Emulator:** `waveshare-amoled18-v2` drives GPIO 21 low while the CST820's finger
> is down and high when it lifts. `mosaico` drives GPIO 6 low while touched, pulses it
> high and low again for each new position, and lets it rise a millisecond after a
> release. `waveshare-lcd4b`'s board model gives the GT911 no interrupt line, so it is
> polled.

### Polling the GT911

The 4-inch board's GT911 is polled every 15 ms, on a `Ticker` so that the rate does not
drift with the time each read takes. The GT911 is a good controller to poll: its
"buffer ready" bit says whether a scan produced something new, so most polls are one
nine-byte read and no parsing.

Polling costs something the interrupt does not: 66 I²C transactions a second even when
nobody touches the panel, and a CPU that wakes 66 times a second to make them. On a
wall panel that is always powered, that is nothing. On a battery device it keeps the
chip from sleeping, which matters in Chapter 23. The interrupt costs nothing while the
glass is untouched.

### What the sampling period costs

The two ways differ in latency too, and the chapter's golden files show it. The gesture
program runs the same swipes on the S3's polled GT911 and on the S31's CST9220 with its
interrupt line. The script moves the finger from (360, 240) to (120, 240) in 200 ms, a
new position every 10 ms. The second swipe, as each chip saw it:

```text
gesture: swipe left from (348, 240) to (120, 240)     # S3, GT911, polled
gesture: swipe left from (360, 240) to (132, 240)     # S31, CST9220, interrupt
```

The polled GT911 missed where the finger landed: its polls fall every 15 ms whatever
the finger does, the first one after the landing came up to 15 ms later, and by then
the finger had moved one step. The interrupt caught the landing at once. At the other
end it is the other way round. Once a finger is down, the interrupt-driven sampler
sleeps 15 ms after each read, so each of its periods is 15 ms plus the read and
whatever else ran in between, and its samples drift against the script's 10 ms steps.
The finger lifted before the sample that would have seen its last position, so the
last 10 ms of the swipe were never seen. The GT911's fixed grid happened to put a poll
in that last step; on the other swipes the grid falls elsewhere, and the golden file
below has swipes where the GT911 saw both ends.

Neither loss matters for a swipe, and that is the point: a gesture recognizer must work
with samples that start a little late and end a little early. A recognizer that needed
the exact first and last points would work in a test of its own and fail on every real
board.

### Sharing the bus

On the 4-inch board, the GT911 shares I2C0 with the TCA9554 expander that woke the RGB
panel in Chapter 14, and with the board's audio codecs. Two tasks that both
use one bus need an arbiter, and Chapter 6 showed the usual one: a mutex around the bus,
with `embassy-embedded-hal`'s `I2cDevice` taking it for each transaction. It works, but
it costs a lock per transaction, and a task that holds the lock across an `.await` that
waits for something else blocks every other device on the bus.

This chapter's programs need no arbiter, because their two users of the bus never
overlap. The expander is used once, at start-up, to send the panel its init sequence;
after that, only the touch controller talks on the bus. So the board's `start` hands
the bus over: `panel_on` gives it back when the panel is awake, and `Gt911::new` takes
it.

```rust
{{#include ../../code/firmware/ch15-touch/src/lcd4b.rs:start}}
```

From then on, the touch task owns the GT911 and with it the bus, and Rust's ownership
says so: nothing else can reach the bus without the driver's `release`. When the Lab
Monitor later reads the codec or sensors on the same bus, they will come to this task
with their requests, or the bus will move behind a mutex. Chapter 25, where the codec
and the sensors join the touch controller, chooses the mutex.

## Coordinates, rotation and offsets

A controller's coordinates are not always the display's. The controller may report in
a different resolution (some report 0 to 4095 whatever the panel), the panel may be
mounted turned relative to the controller's axes, or the program may draw its picture
turned on the panel, a portrait user interface on a landscape panel, say. Each case is
a scale, a swap of the axes, and a mirror of either axis. The logic crate holds them in
one value, set once per board:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/transform.rs:rotation}}
```

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/transform.rs:transform}}
```

The order matters. The scale comes first, in the panel's own axes, because that is the
space the controller reports in. The swap comes next, and the mirrors last, in the
display's size: after a quarter turn the display is as wide as the panel is tall.
Getting the order wrong works for square panels and fails for every other, which is why
the host test uses a 480 × 272 panel and checks the four corners for each rotation:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/transform.rs:corners}}
```

A quarter turn clockwise puts the picture's top edge down the panel's right side, so
the panel's top-right corner is the picture's top-left, (0, 0). Four corners and four
rotations pin the whole transform: any swapped flag moves at least one corner.

The chapter's boards need no turn but one: the 1.75-inch AMOLED board's sensor sits half
a turn from its panel, which the two-finger program below undoes with
`Rotation::Deg180`. The other controllers report in the panel's pixels, so each of those
boards' transforms is `Transform::new` from the controller's resolution to the panel's
size, which here is a check more than a change: if a GT911's configuration said
800 × 480 on a 480 × 480 panel, the scale would fix it. Exercise 1 turns the gesture
pages a quarter.

### Round panels

The Mosaico's panel is round: a 480 × 480 controller under a circle of glass. Points
outside the circle cannot come from a finger, and a program that treats the panel as a
dial wants points as an angle and a distance from the center rather than x and y.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/transform.rs:round}}
```

`atan2` counts from 3 o'clock, counter-clockwise, with y pointing up. A dial counts from
12 o'clock, clockwise, with y pointing down, the screen's way. Calling `atan2f(dx, -dy)`
instead of `atan2f(dy, dx)` turns one convention into the other. The Mosaico's sampler
drops points off the glass with `on_round_glass`, and Exercise 2 builds a dial from
`polar`.

> [!NOTE]
> **Emulator:** the `--web` page can show a panel turned (the panel header's selector,
> or `?rotate=` in the address). It maps the pointer back to panel coordinates before
> the touch reaches the model, so the firmware sees the same points as from a script,
> whatever the page shows.

## From points to gestures

A gesture recognizer sees a sequence of samples (time, and where the finger is if it is
down) and decides, as early as it safely can, what the user meant. A tap is a short
contact that did not move far. A long press is a contact that stayed still past a time
limit, and it must fire while the finger is still down, or the user lifts it wondering
whether anything happened. A swipe moved far enough, fast enough, mostly along one
axis. Each rule has a threshold, and the hard cases sit between them: a tap with a
little drift, a slow swipe, a long press that starts to move. A state machine with
explicit states makes each case a transition you can name and test.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gesture.rs:types}}
```

The sample carries its time. The recognizer never reads a clock, so a test decides
exactly when everything happens, and the firmware passes the time it read the report
at. The thresholds are data:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gesture.rs:thresholds}}
```

Twelve pixels of slop is 1 to 2 mm on the book's panels, enough for the tremor of a
finger held still. 600 ms is on the slow side for a long press, so that a deliberate tap
is never taken for one. A swipe must cover 80 pixels in half a second. These are
starting points: tune them on the real panel, with real users.

The states:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gesture.rs:state}}
```

And the transitions, all in one `match` on the state and whether a finger is down:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gesture.rs:update}}
```

Read it as a table. From `Idle`, a finger makes `Pressed`, remembering when and where.
In `Pressed`, a finger that leaves the slop circle makes `Moving`; one that stays past
the long-press time fires `LongPress` and makes `Held`; a lift fires `Tap`. `Held`
ignores everything until the lift, so a long press that then drifts is still only a
long press. `Moving` follows the finger and decides at the lift.

Two transitions deserve a second look. A lift from `Pressed` after the long-press time
has passed can happen when samples are lost: the finger was held long enough, but the
recognizer never saw a sample that said so. It reports a late long press rather than a
tap, because the user held the finger still for long, and that is what they meant. The
other is the time arithmetic: `saturating_sub` instead of `-`, so a sample that comes
with an earlier time than the one before (a clock adjusted, a bug elsewhere) cannot
make the recognizer panic.

The decision at the lift:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gesture.rs:swipe}}
```

"At least twice as far along one axis as along the other" keeps diagonal strokes out:
a stroke up to about 26° from an axis counts, one at 30° does not. A stroke that fails
any test is a drag: the recognizer reports nothing, which is the right answer for a
recognizer of discrete gestures. Dragging a slider is a different job, done with the
raw points, and in Chapter 16 by LVGL.

### Testing the recognizer

The tests build whole contacts from points and a sampling period:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gesture.rs:helpers}}
```

Then each rule gets a case, written as a sentence:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gesture.rs:cases}}
```

Cases check the examples someone thought of. Properties check the rules over examples
nobody thought of. Chapter 10's `proptest` generates hundreds of contacts per property:
any short touch that trembles within the slop is exactly one tap at the place it landed;
any quick straight stroke of 80 to 100 pixels with a little tremor along its way is a
swipe in its direction; and no contact, however random, is more than one gesture.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/gesture.rs:properties}}
```

`jitter` is a strategy for points inside a circle: it draws a square and filters out
the corners. `prop_assume!` throws away generated cases that do not fit the property's
premise (a "short" touch that happens to last over 600 ms), so the property states only
what it means to.

The third property is the most useful of the three, because it states something about
the design rather than a case: no path through the `match` produces two gestures
between a landing and a lift. If a later change made a long press followed by a swipe
report both, this property would find a contact that shows it.

## The touch trace

The first program shows what the controller sees: every finger's path drawn on the
panel as it moves, each stroke in a color of its own. It is an annotation pad, a way to
mark a spot on the Lab Monitor's screen, and the best tool there is for checking a
board's touch: a mirrored axis or a dead strip of electrodes shows at once.

The logic crate's tracer decides what to draw from each report. It follows each finger
by its ID, gives each new stroke the next color, and reports the strokes that ended:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/trace.rs:types}}
```

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/trace.rs:tracer}}
```

`partition` splits the active strokes in one pass: those whose finger is still in the
report, and those whose finger is gone. A finger that lands gets a segment of zero
length, a dot, so a tap shows.

Each segment becomes ink: a line as wide as the pen, with a round end so that segments
join without gaps.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/trace.rs:ink}}
```

`area` widens the ink's bounding box to even columns and rows. Vendor examples for
these AMOLED controllers round every area they send the same way, start down to an even
column and row and end up to an odd one, with an LVGL "rounder" callback. The emulator's
model accepts any window, so nothing here would fail without the rounding; the book
rounds as the vendors do, so that the code is right on the board too.

### A canvas, because the panel cannot be read

A first version of this program drew each segment straight to the panel with Chapter
14's `flush`, which draws a scene strip by strip into the DMA buffer. Every area came
out with fragments of older pixels around the ink. `flush` draws the scene over
whatever the strip buffer last held, and ink covers only part of its area; the rest
went out as leftovers of the previous strip. Painting the area's background first would
erase the parts of earlier strokes that share the area.

The fix is to keep the picture on the chip's side. The panel's memory cannot practically
be read back over this bus, so the program keeps its own copy, a canvas in PSRAM, in the
panel's byte order:

```rust
{{#include ../../code/firmware/ch15-touch/src/bin/ch15_touch_trace.rs:canvas}}
```

Each piece of ink is drawn into the canvas, and then the area it changed is sent from
the canvas. A `Region` is that area as something `flush` can draw: it fills the area
with the canvas's pixels, in place.

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/trace.rs:region}}
```

`fill_contiguous` takes the area's pixels row by row, which is the order
`Rectangle::points` produces them in. A target that writes a window in one run, as many
display drivers do, can take them as they come; `Framebuffer` does not override it, so
in `flush` each pixel still goes through its `draw_iter`, one bounds check each. A
segment's area is a few hundred to a few thousand pixels, so the copy costs little; the
gain is that every pixel of every area sent is right.

### Putting it together: `ch15_touch_trace`

One source file serves both chips. The only `cfg`s pick the board module and its macro:

```rust
{{#include ../../code/firmware/ch15-touch/src/bin/ch15_touch_trace.rs:board}}
```

The loop waits, with a timeout so that the pad stops after five seconds without a touch,
reads, and draws:

```rust
{{#include ../../code/firmware/ch15-touch/src/bin/ch15_touch_trace.rs:loop}}
```

The script (the next section shows how it is made) draws an annotation: a circle round
a spot, an arrow pointing at it in two strokes, and a tap on the spot. On the S3, with
Waveshare's 1.8-inch AMOLED board:

```text
{{#include ../../code/firmware/ch15-touch/golden/ch15_touch_trace-s3.txt}}
```

On the S31, with the Mosaico:

```text
{{#include ../../code/firmware/ch15-touch/golden/ch15_touch_trace-s31.txt}}
```

The circle has 41 points in the script, ten milliseconds apart; the program sampled it
every 15 ms and a little more and saw 28 of them on the S3 and 25 on the S31. The
arrow's shaft ends at (174, 234) on the S3, exactly where the script ends it, and at
(225, 255) on the S31, one script step short of (230, 250). Both boards wake on their
interrupt line and then sample 15 ms after each read and each piece of drawing, and
on the S31 those rounds took longer: it saw 12 points of the shaft to the S3's 14, and
its last sample came before the shaft's last step, as in the swipes above. The tap is
four points on both: the finger was down for 60 ms.

![The ESP-Mosaico's round 480 × 480 AMOLED after ch15_touch_trace on the ESP32-S31: on black, a gold circle round a small orange-red dot in the upper right of the middle, and an arrow pointing at the circle from the lower left, its shaft in sky blue and its head in green.](../images/screens/ch15-touch-trace-s31.png)

![The same annotation on the 368 × 448 AMOLED of Waveshare's 1.8-inch board, from ch15_touch_trace on the ESP32-S3.](../images/screens/ch15-touch-trace-s3.png)

## Gestures through a channel: `ch15_gestures`

The second program is the shape a touch user interface takes in this book: a touch task
that owns the controller and turns its reports into gestures, and a user-interface task
that owns the display and turns gestures into changes. Between them is a channel, as in
Chapter 6:

```rust
{{#include ../../code/firmware/ch15-touch/src/bin/ch15_gestures.rs:channel}}
```

```rust
{{#include ../../code/firmware/ch15-touch/src/bin/ch15_gestures.rs:touch_task}}
```

An Embassy task cannot be generic, so it takes `board::Touch`, a type alias that each
board module defines: `Sampler<Gt911<I2c<'static, Async>>>` on the 4-inch board,
`Sampler<Cst92xx<I2c<'static, Async>>>` on the Mosaico. The task's code is the same for
both.

What the user interface changes is three of the Lab Monitor's pages, in the logic crate
so that tests can check them:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/pages.rs:pages}}
```

A swipe to the left shows the next page, as on a phone: the finger pushes the page out
to the left. A long press locks the pages, so that a sleeve brushing a wall panel does
not turn them; another unlocks them. A tap leaves a ring where it landed; from Chapter
16 on, taps go to LVGL's buttons, switches and tabs. `apply` returns what happened as a
value with a `Display`, which the program prints:

```rust
{{#include ../../code/firmware/ch15-touch-logic/src/pages.rs:response}}
```

The main task starts the board, spawns the touch task, and redraws the pages after each
gesture:

```rust
{{#include ../../code/firmware/ch15-touch/src/bin/ch15_gestures.rs:main}}
```

Both boards' screens have a `show` that draws a whole picture: on the Mosaico it is the
CO5300's `flush` in step with TE, and on the 4-inch board it draws into the back
framebuffer and presents it, with Chapter 14's bounce-buffer scanout:

```rust
{{#include ../../code/firmware/ch15-touch/src/lcd4b.rs:screen}}
```

The picture, `PagesView`, takes the display's size as a value instead of asking its
target for one. On the Mosaico, `flush` draws the scene once per strip into a target
translated to the strip, and such a target's bounding box is the strip's, not the
panel's; a scene that centered itself on its target would end up centered on every
strip.

The script swipes left three times (the third has no page to go to), right once, holds
for 900 ms, swipes left (the lock stops it), holds again, taps, and finally drags slowly
across the bottom. On the S3, with the 4-inch board's GT911:

```text
{{#include ../../code/firmware/ch15-touch/golden/ch15_gestures-s3.txt}}
```

On the S31 the console has the same lines, except for the swipes' first and last points
(as discussed under "What the sampling period costs") and the first lines. The slow
drag at the end is in neither: it took 1.2 s, more than a swipe may, so it is no
gesture. The pages end on the second page, unlocked, with the tap's ring:

![The gesture pages on the 480 × 480 RGB panel of the Waveshare ESP32-S3-Touch-LCD-4B after ch15_gestures: on black, the title Bench supply in steel blue in the middle, voltage, current in gray under it, three dots for the pages with the middle one filled white, and a green ring up and to the right where the last tap landed.](../images/screens/ch15-gestures-s3.png)

The Mosaico shows the same picture pixel for pixel, and the round glass leaves it whole:
the text and the dots stay within 120 pixels of the center.

## Several fingers

IDs matter only when there are several fingers. A finger keeps its ID from landing to
lifting, whatever the other fingers do, and that is how the tracer keeps each stroke
apart. Two of the four controllers report more than one: the CST9217 two, the FT5x06
up to five. Both have a program here, and both take their fingers from a script, one
contact number for each.

### From a script: `ch15_two_fingers`

Waveshare's ESP32-S3-Touch-AMOLED-1.75 has a 466 × 466 round CO5300 panel and a CST9217
on I2C0, with its interrupt line on GPIO 11 and its reset on GPIO 40. esp32sim models
the board as `waveshare-amoled175`, and its CST9217 takes two contacts from a script.
The board's `start` releases the controller from reset, starts the shared CST92xx
driver, and points its reports at the panel. The sensor sits half a turn from the
panel, so the transform is `Transform::rotated` with `Rotation::Deg180`; a sensor at
(0, 0) is the panel's bottom-right corner:

```rust
{{#include ../../code/firmware/ch15-touch/src/amoled175.rs:start}}
```

The program follows the glass for three seconds. It wakes on the interrupt line, prints
the fingers whenever one lands or lifts, and prints each stroke when its finger lifts.
Between touches the sampler sleeps on the line, so the deadline ends the wait itself
rather than a check between reports:

```rust
{{#include ../../code/firmware/ch15-touch/src/bin/ch15_two_fingers.rs:loop}}
```

The comparison is on the IDs, not on the reports: two fingers moving apart change their
places in every report, and printing each would bury the moments that matter. The
script lands two fingers on either side of the panel's center, spreads them apart with
the second one faster, lifts the second, and lifts the first a tenth of a second later:

```console
$ tools/fw.py s3 run -p ch15-touch --bin ch15_two_fingers -- \
    --board waveshare-amoled175 --flash-mb 16 --psram-mb 8 \
    --script code/firmware/ch15-touch/scripts/two-fingers.txt \
    --exit-on "ch15_two_fingers: done" --max-seconds 10
```

```text
{{#include ../../code/firmware/ch15-touch/golden/ch15_two_fingers-s3.txt}}
```

The second finger's stroke ends first and keeps its number: the tracer numbers strokes
in the order the fingers landed and follows them by ID, not by their place in the
report. The board needs `--flash-mb 16 --psram-mb 8`, the module's real memory. The
harness's `Board::WaveshareAmoled175` passes them itself; on the command line, give
them as above.

> [!NOTE]
> **Emulator:** the second finger is a number after a `touch` line's 1 or 0:
> `touch <x> <y> 1 1` puts contact 1 down or moves it, and `touch <x> <y> 0 1` lifts it.
> Without the number the line drives contact 0, so the one-finger scripts are unchanged.
> With `--web` on this board, the page takes two pointers on a touch screen, and with a
> mouse, Alt-drag adds contact 1 opposite the pointer through the panel's center, for a
> pinch. One other board takes more than one finger from a script: `custom`, for an
> FT5x06 on its bus, as the next program shows. Every other board takes contact 0 only,
> the Mosaico's CST9220 included, which is why the program does not run on the S31.

### Three fingers: `ch15_multitouch`

No S3 or S31 board in esp32sim has an FT5x06 built in, but the `custom` board carries
one where `--device` puts it, and passes the script's contacts on to it. The fourth
program polls an FT5x06 at 0x38 for three seconds with the same loop. Its script lands
three fingers in a row across the top of a 320 × 480 panel and slides them down
together, each its own distance, and the generator of the next section writes it:

```rust
{{#include ../../code/host/firmware-tests/tests/ch15_touch.rs:three_fingers_script}}
```

```console
$ tools/fw.py s3 run -p ch15-touch --bin ch15_multitouch -- --board custom \
    --device 0:0x38:ft5x06 --script code/firmware/ch15-touch/scripts/three-fingers.txt \
    --exit-on "ch15_multitouch: done" --max-seconds 10
```

```text
{{#include ../../code/firmware/ch15-touch/golden/ch15_multitouch-s3.txt}}
```

The right finger has the shortest way and lifts first, and its stroke is the third:
strokes keep the numbers of the order their fingers landed in, here all at once. The
left finger lifts next, seen last at y = 309 rather than at its end, 320: a poll
every 15 ms can miss a stroke's last point, as "What the sampling period costs"
showed. The test runs the same script on the same board, through the harness's
`Board::custom`, and checks the lines in order with `golden::first_missing`, which
returns the first wanted line it could not find after the ones before it:

```rust
{{#include ../../code/host/firmware-tests/tests/ch15_touch.rs:multitouch_test}}
```

> [!NOTE]
> **Emulator:** the `custom` board's FT5x06 takes contacts 0 to 4 since revision
> `dbd421ae`. Before it, the board passed no touches to the device, and the program
> saw nothing from the command line; the book's test made its own FT5x06 model, kept
> the handle to its fingers, and connected it to the bus in place of the board's
> (Chapter 10's `SharedDevice`). The book sent the change upstream as
> [#482](https://github.com/mikroverk/esp32sim/pull/482), merged on 9 December 2026.
> `SharedDevice` is still the path for a part that esp32sim models but no board
> drives: the script reaches the board, the test reaches the device.

## Driving touch from scripts and the page

esp32sim's scripts (Appendix E) have one touch action: `<seconds> touch <x> <y> 1`
puts a finger at (x, y), or moves it there if it is already down, and `touch <x> <y> 0`
lifts it. An optional number after the 1 or 0 picks the contact, for a controller that
reports more than one; without it the line drives contact 0. A swipe is a run of
`touch ... 1` lines at new positions a few milliseconds apart, then a release. Writing
those by hand is tedious and error-prone, so the harness has a small generator:

```rust
{{#include ../../code/host/sim-harness/src/touch.rs:script}}
```

The module also has `line`, `circle` and `polyline`, which produce the paths. The trace
program's annotation is then a few lines of Rust:

```rust
{{#include ../../code/host/firmware-tests/tests/ch15_touch.rs:trace_script}}
```

And the gestures:

```rust
{{#include ../../code/host/firmware-tests/tests/ch15_touch.rs:gestures_script}}
```

`stroke` drives contact 0. `stroke_with` takes a `Contact` first, and the generator
writes its number only when it is not 0, so one-finger scripts keep the plain form. Two
strokes given the same start time run side by side, their lines interleaved by time:

```rust
{{#include ../../code/host/firmware-tests/tests/ch15_touch.rs:two_fingers_script}}
```

The command line needs files, and `tools/run_examples.py` runs the programs from their
harness lines, so the scripts are also saved in `code/firmware/ch15-touch/scripts/`:
`trace-s3.txt`, `trace-s31.txt`, `gestures.txt`, `two-fingers.txt` and
`three-fingers.txt`. A test compares the files with what the generator writes, and
`SIM_BLESS=1` rewrites them, the same mechanism as the golden files. A change to a
gesture in the test that is not saved to the files fails the test, so the two cannot
drift apart. The beginning of `gestures.txt`:

```text
# Chapter 15's gestures script, written by
# code/host/firmware-tests/tests/ch15_touch.rs (SIM_BLESS=1).
3.000 touch 360 240 1
3.010 touch 348 240 1
3.020 touch 336 240 1
```

To run a program with its script, from the repository's root:

```console
$ tools/fw.py s31 run -p ch15-touch --bin ch15_gestures -- --board mosaico \
    --script code/firmware/ch15-touch/scripts/gestures.txt \
    --exit-on "ch15_gestures: done" --max-seconds 25
```

And to be the finger yourself, replace the script with the page:

```console
$ tools/fw.py s31 run -p ch15-touch --bin ch15_touch_trace -- --board mosaico \
    --web 8080 --web-dir ../esp32sim/web
```

`--web-dir` names the page's files in your esp32sim checkout, as in Chapter 7. Open
`http://127.0.0.1:8080/` and draw on the panel with the mouse. The page runs the
emulator in real time, so a stroke takes as long as you take to draw it. The pad stops
five seconds after your last stroke; raise `IDLE_END` to keep drawing.

### The emulated tests

The tests boot each program with its script, as the command line does, and check the
console against the program's golden file and the screen against what the program was
told to draw. The trace's test looks at one pixel of each stroke, in its stroke's color,
and one inside the circle that must be untouched:

```rust
{{#include ../../code/host/firmware-tests/tests/ch15_touch.rs:trace_test}}
```

Each test also checks that the program was ready well before the script's first touch.
A script runs on emulated time from power-on, not from the program's readiness, so a
board that starts more slowly in a later version of esp32sim would lose the first
gesture. The assertion turns that into a clear failure instead of a puzzling golden
mismatch.

The gestures' test checks the page dots and the ring, with the positions from
`PagesView` itself:

```rust
{{#include ../../code/host/firmware-tests/tests/ch15_touch.rs:gestures_test}}
```

The two fingers' test checks the lines that matter in order, then the golden file:

```rust
{{#include ../../code/host/firmware-tests/tests/ch15_touch.rs:two_fingers_test}}
```

`cargo test -p firmware-tests --test ch15_touch` runs the five tests, both chips each
where the program runs on both, in well under a minute.

## The Lab Monitor

The Lab Monitor's touch layer is now in place: a driver per controller behind
`TouchController`, a sampler per board that knows its interrupt line, a transform per
board, and a gesture recognizer whose events travel through a channel to the task that
owns the display. Chapter 16 hands the same sampler's points to LVGL as a pointer input
device; LVGL does its own gesture recognition for its widgets, and the recognizer here
stays for what LVGL does not know about, such as locking the pages. The touch task
owns the bus only while it is the bus's one user: when the board's sensors join the
touch controller on I2C0 in Chapter 25, the bus moves behind a mutex, with an
`I2cDevice` for each driver.

## On a board

- **The GT911's address.** The GT911 picks 0x5D or 0x14 from INT's level while its
  reset is released, so a board that controls both pins chooses the address at
  start-up: drive INT, release reset, wait, then let INT go. On the author's 5-inch S3
  board the GT911's reset is on a CH422G expander, and the bring-up holds INT low to get
  0x5D. If the GT911 answers at neither address, the sequence is wrong.
- **The GT911's configuration.** Its configuration block (from 0x8047, with a checksum)
  is set at the factory for the panel, and it varies between batches of the same board.
  Read it; do not write it unless the coordinates are wrong and you know the values
  that are right, since a bad configuration can leave the panel unresponsive until it
  is rewritten.
- **Polling and the panel.** The author's S3 project polls its GT911 every 15 ms from
  the one task that owns the I²C bus, because a shared-bus wrapper that disabled
  interrupts for each transaction disturbed its RGB panel's scanout. A bus owned by one
  task needs no such wrapper.
- **Noise.** Capacitive sensing is sensitive to a noisy supply and to a missing ground
  plane under the glass. Ghost touches that come and go with a charger plugged in are a
  supply problem, not a driver problem. The controller's filters handle some; the slop
  in the recognizer handles the rest.
- **Interrupt lines.** Touch controllers drive INT low and many leave it floating
  otherwise: enable the pull-up, or check the board has one. A floating line wakes the
  sampler at random.
- **Even windows.** Send the CO5300 windows on even boundaries, as vendor examples do;
  the trace's `Ink::area` rounds them. Other panels have their own rules.
- **Thresholds.** The slop and the swipe distance are in pixels, so they depend on the
  panel's density. Try them with several people's fingers, and on the round panel near
  its edge, where fingers land at an angle.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no panel
> or touch controller, each of the four programs stopped at its bring-up with a panic
> that names the device that did not answer, such as "no FT5x06: I²C bus: The device did
> not acknowledge its address". That is the failure the first item above describes, met
> without any controller at all; the rest waits for the boards.

## Common pitfalls

- **The GT911's status never cleared.** One report, forever. The mock-bus test catches
  it.
- **"Not ready" taken for "no finger".** Fingers flicker between down and up whenever
  the host reads faster than the controller scans.
- **Coordinates read without the count.** The CST820 keeps the last position in its
  registers after the finger lifts.
- **Axes swapped or mirrored.** Test the four corners on the host, not by tapping the
  middle of the panel, which is where every wrong transform is right.
- **The transform's steps in the wrong order.** Square panels hide it; a 480 × 272 test
  does not.
- **A release after a drag taken for a tap.** The recognizer's `Moving` state exists so
  that it is not.
- **Holding the bus across an `.await` that waits for the panel.** Another task that
  needs the bus waits for the panel too. Keep a bus's lock, or its owner's attention, to
  the transaction.
- **Canceling a read.** A timeout belongs on the wait, not on the I²C transfer.
- **A scene that asks its target for its size.** Under `flush`, the target is a strip.
- **Drawing over stale strips.** `flush` writes every pixel of its area; draw everything
  in the area, or send it from a canvas.
- **A script that starts before the program is ready.** Times count from power-on.

## Summary

- A capacitive controller scans its glass by itself and keeps the last scan in a few
  registers: a count and a record per finger. Read them in one transaction.
- The four controllers differ in addresses, register widths, record layouts and what
  ends a report: the GT911's status must be cleared, the CST92xx's report acknowledged,
  the CST820 and FT5x06 need nothing. One CST92xx driver serves the CST9220 and the
  CST9217, told apart by the chip ID.
- One `TouchController` trait with an async `read` and the controller's resolution hides
  the four drivers; waiting and mapping stay outside it, with the board.
- An interrupt line lets the firmware sleep until a finger lands and then sample on a
  timer while it stays; without one, poll on a ticker. Polling costs transactions and
  wake-ups when idle, and both lose up to a sampling period at a stroke's ends.
- A bus whose users never overlap needs no arbiter: hand it from one owner to the next.
- A transform scales, swaps and mirrors, in that order; four corners and four rotations
  test it. Round panels drop points off the glass and give dials polar coordinates.
- A gesture recognizer is a state machine over timed samples: taps and swipes at the
  lift, long presses while the finger is down, drags as nothing. Cases and properties
  test it on the host.
- A finger's ID lasts from landing to lifting; strokes follow IDs, not places in the
  report. A script's contact number gives the emulated CST9217 its second finger and
  the `custom` board's FT5x06 up to five.
- Touch scripts give exact, repeatable input; a generator writes them, the same text
  drives the command line and the tests, and the `--web` page lets you be the finger.

## Exercises

1. **A quarter turn.** Run `ch15_gestures` with its pages turned a quarter clockwise:
   draw `PagesView` into the screen through a target that maps the turned picture onto
   the panel, and give the sampler `Transform::rotated` with `Rotation::Deg90`. Does a
   swipe to the picture's left still turn to the next page?
   *Hint:* embedded-graphics has no rotating target; write one that wraps the screen's
   target and maps each pixel with the inverse of the touch transform, and check the
   four corners on the host as the transform's test does.

2. **A dial on the round panel.** Turn a finger moving round the Mosaico's edge into a
   value from 0 to 100, as a set-point knob for the Lab Monitor's alarm, and print it
   as it changes.
   *Hint:* `Round::polar` gives the angle; follow the difference between successive
   angles, not the angle itself, so that crossing 12 o'clock does not jump from 359
   to 0.

3. **Double taps.** Add `Gesture::DoubleTap` for two taps within 300 ms and 20 pixels of
   each other. What happens to the first tap: is it reported at once, or held back until
   the double tap is ruled out?
   *Hint:* both designs exist, and each has a cost: a delay on every tap, or a tap
   that a double tap must undo. Write the case tests first, including a tap followed
   by a swipe, and extend the property that a contact is at most one gesture to two
   contacts.

4. **Interrupt and poll, in numbers.** Count the I²C transactions each sampler makes in
   ten seconds without a touch and in ten seconds of a finger held down, on the 4-inch
   board and on the Mosaico.
   *Hint:* a wrapper around the bus that counts transactions, like Chapter 11's
   `CountingDevice`, works for any `I2c`; with the trait, the driver does not notice.

5. **Pinch.** Recognize a two-finger pinch on the AMOLED-1.75's CST9217: report the
   ratio of the fingers' distance at the end to their distance at the start, and drive
   it from a script made with `stroke_with`, as `ch15_two_fingers`'s is. Then run the
   same recognizer on the `custom` board's FT5x06, with a script of its own.
   *Hint:* the recognizer takes one finger; write a second one that takes the first two
   points of each report by ID, and ignore pinches where either finger moved less than
   the slop.
