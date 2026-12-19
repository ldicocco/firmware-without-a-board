# LEDs, PWM, Encoders and Motors

A Lab Monitor is mostly a screen, but the parts people notice from across the room are
simpler: a ring of LEDs that turns amber when a reading drifts, a backlight that dims at
night, a knob that steps through pages, a short buzz when an alarm needs a hand. Each of
these is a timing problem. An LED that looks half as bright is switched on and off
thousands of times a second. A WS2812 pixel reads its color from pulses whose width
must be right to within 150 nanoseconds. A rotary encoder produces edges faster than a
task that polls it can be sure to see.

Doing any of that by toggling a GPIO from a task fails for the reason Chapter 4
showed: software timing is only as good as the longest thing that can delay it. The
ESP32 family answers with small peripherals that make or count edges on their own.
LEDC makes PWM waveforms and fades them without the CPU. RMT turns a list of pulse
durations into a waveform, which is exactly what a WS2812 needs. PCNT counts an
encoder's edges in hardware. MCPWM drives motors with complementary outputs. Your task
sets them up, changes a number now and then, and goes back to sleep.

The two chips differ most in this chapter. The S3 has all four peripherals, in esp-hal
and in the emulator. The S31 has them in silicon, but esp-hal 1.3.0 lacks two of the
drivers and esp32sim lacks two of the models, so its program shows two techniques worth
knowing anyway: a motor driven as a plain output, and an SPI controller made to produce
the waveform of the RMT it cannot use.

**In this chapter you will learn:**

- what PWM is, how LEDC trades frequency against resolution, and how to fade in
  hardware
- why brightness needs a curve, and how CIE 1931 lightness gives one
- how WS2812 LEDs encode colors as pulse widths, and how RMT produces them
- how to produce the same waveform as an SPI bit stream when a chip has no RMT
- how quadrature encoders work, and how PCNT counts them without losing steps
- how to drive a vibration motor, and where MCPWM fits
- how to drive the knob and the buttons from a script, and read the LEDs in a test

## What runs where

Four peripherals, two chips, and two questions for each: does esp-hal 1.3.0 have a
driver, and does esp32sim at revision `ab8af48c` model it?

| Peripheral | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| LEDC (PWM) | driver and model | no driver (esp32sim models it) |
| RMT (pulse trains) | driver and model, TX only | driver, no model |
| PCNT (pulse counter) | driver and model | driver, no model |
| MCPWM (motor PWM) | driver, partial model | no driver |

Trials T11 and T12 checked the S3's column on the `atech14` board: RMT drives the
board's ring of twelve WS2812 LEDs on GPIO 8, PCNT decodes its encoder on GPIOs 5 and
4, and LEDC fades an output whose frequency and duty the emulator reports. On the S31,
a program that uses `esp_hal::ledc` does not compile, since esp-hal 1.3.0 has no LEDC
driver for the chip. Its PCNT driver compiles, but esp32sim does
not model the S31's PCNT. The RMT driver compiles too, and on the emulated S31 its
registers are plain storage: a transmission starts and never ends, so T11's S31 run
gave up after 500 ms. So this chapter has an S3 program, the status ring,
and an S31 program, the haptic alarm, each built for its own chip only through Cargo's
`required-features`.

## PWM with LEDC

Pulse-width modulation switches a pin between on and off at a fixed frequency and
varies the fraction of time it is on: the duty cycle. An LED driven at 1 kHz with a
25 % duty looks dimmer, because your eye averages the pulses. A motor driven the same
way turns slower, because its inertia averages them.

LEDC, the LED controller, makes PWM in hardware. On the S3 it has four timers and
eight channels. A timer counts up from zero to a limit set by its duty resolution, 10
bits meaning 1,024 steps, and wraps; that wrap sets the frequency. A channel compares
the timer with its duty value and drives its pin high below the duty and low above
it. Several channels can share a timer, and then they share its frequency and
resolution.

Frequency and resolution trade against each other. The timer's clock, here the APB
clock at 80 MHz, must tick 2^bits times in every PWM period, so frequency × 2^bits
cannot exceed 80 MHz. At 10 bits that allows up to 78 kHz; at 14 bits, 4.9 kHz. For an
LED or a backlight, 1 kHz at 10 bits is plenty: far above the flicker anyone sees, with
1,024 steps of brightness. LEDC divides its clock with a fractional divider, so
frequencies that do not divide 80 MHz evenly still come out right on average.

Here is how `ch12_status_ring` sets up a channel on GPIO 14:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_status_ring.rs:ledc}}
```

`set_global_slow_clock` picks the clock all low-speed timers start from. `timer`
gives timer 0, and `configure` sets its resolution, clock and frequency; it fails if
the three do not fit together. `channel` binds channel 0 to the pin, and its
`configure` takes the timer by reference, a starting duty in percent, and the pin's
drive mode.

That reference is why the timer is in a `StaticCell`. The channel's configuration
holds `&'a dyn TimerIFace`, so the channel can live no longer than the timer. A
channel that moves into a task must live for `'static`, so the timer must too. The
`StaticCell` from Chapter 8 gives it a `'static` home, initialized once at run time.

### Fades in hardware

A dimmer that steps the duty from a task sleeps between steps, and every step costs a
wakeup. LEDC can fade by itself: `start_duty_fade(from, to, duration_ms)` loads a
start duty, a step and a step interval, and the hardware walks the duty from one end
to the other. The call returns at once, the CPU does something else, and
`is_duty_fade_running` says when it is done. The button task in this chapter starts a
400 ms fade at each press and goes back to waiting for the button.

### Brightness that looks right

There is a catch. The eye does not see power linearly. An LED at 50 % duty looks much
brighter than half as bright, and the steps from 50 % to 100 % look smaller than those
from 5 % to 10 %. A dimmer that changes the duty in even steps seems to do almost
nothing at the top and jump at the bottom.

The CIE 1931 lightness scale, L*, measures brightness as people see it, from 0 to 100,
and has a formula for the power each level needs. The logic crate,
`ch12-leds-pwm-encoders-logic`, has it in whole numbers:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/color.rs:lightness}}
```

`Lightness` is a percent that cannot exceed 100, since `new` refuses anything above.
`power_per_mille` applies the formula in thousandths: a straight line up to L* = 8,
and a cube above it. Half the lightness, 50, takes 18.4 % of the power; 30 takes 6.2 %.
A host test pins the first, and a property test checks that more lightness never
means less power for any pair of levels.

The status ring's dim setting is lightness 30, so the backlight's duty drops to 6 %
when you press the button, and the ring's colors are scaled the same way:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/color.rs:rgb}}
```

An LEDC fade is linear in duty, not in lightness, so a long fade from 100 % to 6 % still
seems to happen mostly at its end. For a 400 ms fade nobody notices. For a slow one,
run several short fades through points on the curve, or step the duty from a task with
`set_duty` and the curve's `duty_percent`.

> [!NOTE]
> **Emulator:** `--pwm PIN` reports the frequency and duty on a pin when the run stops,
> from the LEDC or MCPWM registers (S3). It is a snapshot of the configuration, not of
> sampled edges; during a fade it reports the duty in effect at that moment. The
> status ring's run ends with `[pwm] GPIO14: 1000.000 Hz, 99.90% duty`: full
> brightness, after the second press, as 1,023 of 1,024 steps.

A display's backlight is the same circuit: the panel's LED pin, through a transistor,
on an LEDC channel. Choose a frequency of a few kilohertz or more there, and the
backlight does not flicker on camera either.

## WS2812: colors as pulse widths

A WS2812 is an RGB LED with a small controller in the same package. It has one data
input and one data output, and LEDs chain: the first takes the first 24 bits it
receives as its own color, and passes everything after them to the next. A frame for
twelve LEDs is 288 bits, sent down one wire, in order.

Each bit is a pulse, and its width is the bit's value:

| Bit | High | Low | Total |
| --- | --- | --- | --- |
| 0 | 400 ns | 850 ns | 1.25 µs |
| 1 | 800 ns | 450 ns | 1.25 µs |

The datasheet allows 150 ns either way on each. After the last bit, the line stays low
until the LEDs latch the new colors: 50 µs on older parts, more than 280 µs on recent
WS2812Bs, so the book waits 300 µs. Each LED takes its 24 bits as green, then red, then
blue, most significant bit first.

The logic crate turns that into ticks of whatever clock will time the pulses:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/ws2812.rs:timing}}
```

At 80 MHz a tick is 12.5 ns, so a zero is 32 ticks high and 68 low, a one 64 and 36,
and the reset 24,000 ticks. `at_mhz` refuses a clock at which the reset would not fit
in 15 bits, the longest pulse the RMT can time, which a host test checks at 160 MHz.

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/ws2812.rs:pulses}}
```

`pulses` is a chain of iterator adaptors and nothing more: each color becomes its three
bytes in wire order, each byte its eight bits from the top, and each bit a pulse. No
buffer is allocated; the caller decides where the pulses go.

Why not toggle a GPIO? At 240 MHz, 150 ns is 36 CPU cycles. An interrupt that arrives
during a pulse lengthens it by far more than that, the bit is misread, and every LED
after it in the chain shows the wrong color. Worse, a pause longer than the reset time
in the middle of a frame latches half a frame. You would have to disable interrupts for
the whole frame, 660 µs for twelve LEDs, and that is too long for Chapter 4's
interrupt latency.

## RMT

The RMT, the remote control transceiver, was designed for infrared remotes, which also
encode bits as pulse lengths. It takes a list of pulse codes and plays them on a pin
with the timing of its own clock, whatever the CPU does meanwhile. The S3 has eight
channels: 0 to 3 transmit, 4 to 7 receive.

A pulse code is a 32-bit word with two halves, each a level and a 15-bit length in
ticks: "high for 32 ticks, then low for 68" is one code, one WS2812 bit. A half with a
length of zero ends the transmission. esp-hal's `PulseCode::new(level1, length1,
level2, length2)` builds one, and `PulseCode::end_marker()` is the all-zero word.

The codes live in the RMT's own RAM, 48 words per channel on the S3. A frame of twelve
LEDs is 289 codes, more than one channel's block holds. esp-hal can play it from one
block anyway: it loads the first 47 codes, and each time the hardware has played half
the block, an interrupt wakes the sending task, whose future writes the next 24. That
refill must come within 24 codes' time, 30 µs, from a task that waits its turn on its
executor; when it comes late, the hardware has already stopped at the end marker the
driver left after the codes so far, and `transmit_async` returns `TxError::Underrun`. A
channel can instead borrow the next channels' blocks, given as a tuple of channels: with
channels 0 to 6, channel 0 has seven blocks, 336 codes, room for the whole frame, so
there is nothing to refill. This program uses no other RMT channel, so they cost
nothing.

Setting up the ring's channel:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_status_ring.rs:rmt}}
```

`Rmt::new` takes the peripheral and an `RmtConfig`, whose default runs the RMT from its
source clock, 80 MHz on the S3, and `into_async` gives channels whose `transmit_async`
is a future. Each channel is a peripheral of its own: `async_tx_channel` takes
`RMT_CH0`, here with the six channels after it for their RAM, and makes it a transmit
channel; on the S3 only channels 0 to 3 can transmit, and a tuple must hold neighbors
in order, so a mistake shows at compile time. `CODES < RMT_BLOCKS * 48`, asserted where
the constants are, keeps the frame within those blocks. The tick rate of 80 MHz keeps the clock's own ticks;
for another rate the driver picks the nearest period it can reach, and fails only for a
rate above the group clock or below a 256th of it. The low idle level holds the
line low between frames, which the LEDs read as the reset. The channel borrows the
`Rmt`, which stays in `main` with it.

Sending a frame:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_status_ring.rs:show}}
```

The 289 codes are 1,156 bytes on the task's stack. Each pulse from the logic crate
becomes one code, and the last code holds the line low for the reset and then ends,
since its second half has a length of zero; the driver adds an end marker of its own
after the codes in any case. `transmit_async(&codes).await` puts the task to sleep until
the end-of-transmission interrupt. Trial T11 timed it: 672 µs of emulated
time for twelve LEDs, the 288 bits' 360 µs plus the 300 µs reset. The RMT model times
its pulses, unlike Chapter 11's SPI.

### The chain is not the ring

One more step happens before the pulses: `in_chain_order`. The ring's LEDs are not
chained in the order they sit. The `atech14`'s knob module chains LEDs 0 to 5 at every
other position and 6 to 11 in the gaps, counting counter-clockwise from 12 o'clock.
The logic crate keeps that board fact in one table:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/status.rs:chain}}
```

Everything else in the program thinks in clockwise positions from the top, and only
`show` reorders. If you build the ring with a different module, this table is the one
thing to change. esp32sim's documentation for the board describes the same map, and
its model reports the LEDs in physical order, which the tests below rely on.

> [!NOTE]
> **Emulator:** the S3's RMT model covers transmit channels: the symbol RAM, the clock
> divider, the end marker and the done interrupt, and, since the book's pull request
> #506, the read address (`MEM_RADDR_EX`) that esp-hal checks after every
> transmission and all of the S3's RMT RAM, which a frame spread over seven blocks
> needs. Receive is not modeled. The `atech14`
> board decodes each transmission on GPIO 8 into the ring's colors, and on GPIOs 6 and
> 43 into its two 3 × 3 grids. The end-of-run report shows them:
> `[emu] ring: 12 updates, leds [[0, 255, 0], [0, 29, 0], [0, 29, 0], [0, 29, 0]]`,
> the first four LEDs counter-clockwise from the top.

A ready-made driver exists: `esp-hal-smartled` 0.18.0 from esp-rs wraps an RMT
channel behind the `smart-leds` traits, but it requires esp-hal `~1.2`, which Cargo
does not pair with the book's 1.3.0. The book writes its own encoder instead, for two
reasons: thirty lines in a logic crate are testable on the host, and the same colors
must also go out as SPI bytes on the S31, which the next section shows.

## The same LEDs without RMT: an SPI bit stream

If each SPI bit lasts a quarter of a WS2812 bit, four SPI bits can draw one LED bit:
`1000` is a short high pulse, a zero, and `1110` a long one, a one. At an SPI clock of
3.2 MHz each SPI bit lasts 312.5 ns, so four make the 1.25 µs of a WS2812 bit. A zero is
312 ns high and a one 937 ns high, both within the 150 ns the datasheet allows around
400 and 800 ns. A frame becomes a byte buffer, sent with Chapter 11's SPI and DMA, with
MOSI as the data line and no clock pin at all. cube-exploration drives 768 LEDs from
the S31's GP-SPI2 this way, and it works on any chip with an SPI controller.

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/spi_ws2812.rs:spi}}
```

Each color byte becomes a 32-bit word, eight nibbles built with a `fold`, stored big
end first so that the first bit goes out first. `as_chunks_mut::<4>()` gives four-byte
slots to store the words in, and the 120 zero bytes after the LEDs are the 300 µs
reset. `encode` writes into a buffer the caller owns and returns how much of it to
send, or `None` if it is too small.

The host tests check one LED by hand, `0xee` for eight ones and `0x88` for eight zeros,
and a property test decodes the bytes the way an LED would, a nibble with more than
one high bit being a one, and checks that every random list of up to sixteen colors
comes back unchanged.

What does the SPI version cost? Twelve LEDs take 264 bytes: four times their 36 bytes
of color, as four SPI bits stand for one LED bit, and the 120 bytes of the reset. The
RMT's pulse codes for the same frame took 1,156 bytes, since a code is four bytes per
LED bit. The SPI stream is the smaller of
the two in memory, and its DMA transfer runs without the CPU. What it costs is an SPI
controller and its DMA channel, and timing that holds only at 3.2 MHz.

### On the S31

`ch12_haptics` sends the status ring's colors this way on the S31, at every status
change. The SPI setup is Chapter 11's, with one pin:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_haptics.rs:spi}}
```

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_haptics.rs:pixels}}
```

The frame buffer is an array on the task's stack, in internal RAM, so `write_async`
sends it in place by DMA and the task sleeps until the transfer ends.

> [!NOTE]
> **S31:** No board in esp32sim has WS2812 LEDs on an S31's SPI, so nothing turns these
> bytes into colors. The program shows that esp-hal's SPI produces them at 3.2 MHz with
> DMA, and the logic crate's tests show that they are the right bytes. The Mosaico
> board counts each frame as a dropped SPI2 transaction, since its panel is off:
> `4 transactions dropped` at the end of the run, one per frame: the first and one per
> status change. A board model of your own, the subject of Chapter 24, could decode
> such a stream, as cube-exploration's `cube-board` does.

## Rotary encoders and PCNT

A rotary encoder has two switches, A and B (the `atech14` names them CLK and DT),
that open and close a quarter of a cycle apart as the shaft turns. Turning one way,
the pair goes 11, 01, 00, 10, 11: A changes first. Turning the other way, B changes
first. Which line changes, and what the other one reads at that moment, gives the
direction; every change is one count. Most knobs click into a detent once per full
cycle, four counts.

A task that polls the two lines must see every change, or it miscounts. A fast spin
gives changes a millisecond apart, and contact bounce gives some much closer. An
interrupt per edge works, but costs an interrupt per edge, thousands a second for a
fast spin with bounce, which is exactly the load Chapter 4 warned about.

PCNT, the pulse counter, counts in hardware. The S3 has four units, each with a 16-bit
signed counter and two channels. A channel has an edge signal, whose rising and
falling edges it counts, and a control signal, whose level decides what an edge does:

- `set_input_mode(on_falling, on_rising)` with an `EdgeMode` each: `Increment`,
  `Decrement` or `Hold`.
- `set_ctrl_mode(when_low, when_high)` with a `CtrlMode` each: `Keep` the edge's
  action, `Reverse` it, or `Disable` counting.

One channel counting B's edges while A says which way, and the other counting A's
edges while B says which way, count all four changes of a cycle in the right
direction: four counts per detent, the most a quadrature signal can give. Here is the
setup:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_status_ring.rs:pcnt}}
```

Each unit is a peripheral of its own, `PCNT0_UNIT0` for the first, and `Unit::new` takes
one, as `async_tx_channel` takes an RMT channel. `peripheral_input()` gives a signal
from an input pin that the GPIO matrix can route to any peripheral, here to both
channels at once, each pin as the edge of one channel and the control of the other. The
`Input`s keep the pins configured with their pull-ups, so they must outlive the
counting; the program hands them to the knob task, which owns them for good. `clear`
sets the counter to zero, and `resume` starts it. Which direction counts up depends on
the wiring; the edge modes here make a clockwise turn of the `atech14` knob count up,
which Trial T12 checked: with the opposite modes, `knob cw 3` counted to -12.

A unit can also raise an interrupt at limits and thresholds you set
(`set_high_limit`, `set_threshold0`, `listen`), and reset at its limits. The status
ring needs none of that. The counter keeps every count while nobody looks, so reading it
a hundred times a second loses nothing:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_status_ring.rs:knob}}
```

The task turns raw counts into detents with the logic crate's `Detents`:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/encoder.rs:detents}}
```

Two details make it right. The difference between two readings is taken with
`wrapping_sub` on `i16`, so a counter that rolls over from 32,767 to -32,768 between two
readings gives the right small difference, as long as fewer than 32,768 counts pass
between them; at a hundred readings a second, nobody turns a knob that fast. And the
position is kept in counts and rounded to the nearest click, halfway rounding away from
the start, so a detent is reported two counts out in either direction, and a knob
resting on a click, whose contacts chatter by a count, reports nothing. A property test
feeds random steps, rollovers included, and checks that the detents reported always add
up to the position rounded to the nearest click.

`Page::after(turned)` maps the total onto the four pages with `rem_euclid`, so turning
left from the first page gives the last one, not a negative index.

PCNT has a glitch filter for bounce: `set_filter(Some(n))` ignores pulses shorter than
`n` cycles of the 80 MHz APB clock, at most 1,023, about 12.8 µs. On a real knob, set
it.

> [!NOTE]
> **Emulator:** the PCNT model counts every edge. Its glitch filter is not modeled, so
> firmware that relies on the filter to reject bounce looks fine in the emulator; the
> emulator's knob does not bounce either. A script's `knob cw 3` turns the `atech14`
> encoder by three detents, four edges 2 ms apart for each, and `press btn1 150` holds
> the first button for 150 ms.

### The buttons

The first button, on GPIO 17, is an ordinary input with Chapter 5's async edge wait:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_status_ring.rs:button}}
```

After a press it ignores the line for 30 ms, the contact's bounce, then waits for the
release, so one press is one change.

## Motors: on, off and in between

A small vibration motor, like the one in a phone or the ESP-Mosaico, draws 60 to 100
mA when it starts, more than a GPIO pin can source, and as an inductive load it kicks
back a voltage spike when it stops. So a motor never hangs off a pin directly. A
transistor or a small MOSFET switches it, its gate driven by the pin through a
resistor, and a diode across the motor gives the spike a path. The Mosaico has such a
driver on GPIO 8, with a pull-down on its gate, so the motor is off while the pin is
undriven, during boot.

On the S3, an LEDC channel on the driver's pin would give the motor a strength: the
duty sets the average voltage. On the S31, esp-hal 1.3.0 has no LEDC driver, although
the chip has the peripheral and esp32sim models it. So `ch12_haptics` drives the motor
as a plain output, on or off:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_haptics.rs:gpio}}
```

What the motor says comes from the logic crate. Each event has a pattern of buzzes, on
for a time and off for a time:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/haptics.rs:haptics}}
```

A tap is a 30 ms tick, an alarm three long pulses that are hard to miss in a pocket, a
cleared alarm two short ones. The patterns are `const` slices, so they live in flash and
cost no RAM. A test checks that every pattern ends with the motor off, which the
playing loop relies on. `From<Transition>` lets the sampler turn Chapter 6's alarm
transitions straight into events.

The motor task plays events in order. A `Channel` carries them, not a `Watch`, since
every event must be felt, not only the latest:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_haptics.rs:motor}}
```

```sh
tools/fw.py s31 run -p ch12-leds-pwm-encoders --bin ch12_haptics -- --board mosaico \
    --script code/firmware/ch12-leds-pwm-encoders/scripts/haptics.txt --max-seconds 10
```

```text
{{#include ../../code/firmware/ch12-leds-pwm-encoders/golden/ch12_haptics-s31.txt}}
```

(Emulated, esp32sim at revision `ab8af48c`, as every run in this chapter.) The script
presses the AI button at 1 s, and the heater raises the alarm at 3.4 s and clears it at
6.3 s. The `pixels` lines say 3 or 4 µs for 264 bytes, which on a wire take 660 µs: the
emulator's SPI, as in Chapter 11, completes transfers without wire time. The Mosaico's
board report adds what the motor did:

```text
[emu] mosaico: motor off, 6 starts, 1390 ms on; PWR_SW released
```

Six starts and 1,390 ms: one 30 ms tick, three 400 ms pulses and two 80 ms ones, as
the logic crate's patterns add up.

### MCPWM in brief

MCPWM, the motor-control PWM, is LEDC's industrial sibling. Each of its two groups on
the S3 has three timers, three operators that each drive a pair of outputs from
comparators and generators, and inputs for capture and faults. It produces
complementary outputs, A high while B is low, with a dead time between them, so the
two transistors of a half bridge are never on at once; that is what an H-bridge for a
DC motor, or a three-phase driver for a brushless one, needs. It can capture an
encoder's or a Hall sensor's timing, and shut the outputs down in hardware on a fault
signal, faster than any interrupt.

esp-hal 1.3.0 has an MCPWM driver for the S3. esp32sim models its up-counting timers,
compare latching and simple generator actions, but not sync, capture, fault, carrier
or dead time, the parts that make MCPWM worth using over LEDC. So the book stops at
this overview. For a vibration motor, a fan, or a DC motor through a driver chip that
handles its own dead time, LEDC is enough.

## Putting it together: `ch12_status_ring`

`ch12_status_ring` is the Lab Monitor's status ring on the `atech14` board. Four tasks
feed one ring:

- the knob task turns PCNT counts into pages;
- the button task switches between bright and dim, and fades the LEDC output;
- the sampler runs Chapter 6's heater through the filter and the threshold, and turns
  each reading into a `Status`;
- the main task owns the RMT channel and draws the ring.

The three senders tell the ring's owner what changed, through one channel:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_status_ring.rs:changes}}
```

A channel, not three watches, because the ring's owner needs to wait for whichever
change comes first, and a single queue of an enum gives that with one `receive`. It
holds eight changes, more than the three senders produce between two frames of 672 µs.

The owner keeps the state, applies each change, and redraws:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders/src/bin/ch12_status_ring.rs:ring}}
```

What the ring shows is the logic crate's decision:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/status.rs:ring}}
```

The page's quarter shows the status color at the chosen lightness, the rest of the
ring the same color at two fifths of it. `core::array::from_fn` builds the array from
a closure over each index, without a mutable array and an index loop.

The script turns the knob, presses the button twice, and leaves the heater to change
the status:

```text
{{#include ../../code/firmware/ch12-leds-pwm-encoders/scripts/status_ring.txt}}
```

```sh
tools/fw.py s3 run -p ch12-leds-pwm-encoders --bin ch12_status_ring -- --board atech14 \
    --script code/firmware/ch12-leds-pwm-encoders/scripts/status_ring.txt --pwm 14 \
    --max-seconds 10
```

```text
{{#include ../../code/firmware/ch12-leds-pwm-encoders/golden/ch12_status_ring-s3.txt}}
```

The knob steps through the pages, three detents back from `network` landing on
`settings`, since the pages wrap. The status turns amber at 27.20 °C, a degree below the
alarm, red when the alarm rises, and green again when the threshold clears it below
27 °C. Twelve frames went out: the first, five knob changes, three status changes, two
button presses, and one more knob change.

### Testing the ring

The harness gained one method for this chapter, `leds`, which returns what the board
decoded:

```rust
{{#include ../../code/host/sim-harness/src/sim.rs:leds}}
```

and one for the knob, `turn_knob(detents)`, which writes a `knob` line into the script
at the current time, as `press` does for buttons. The test compares the LEDs with what
the logic crate says they should be:

```rust
{{#include ../../code/host/firmware-tests/tests/ch12_lights.rs:ring}}
```

`as_board_reports` turns the logic crate's clockwise colors into the board's
counter-clockwise order, the reverse of what `in_chain_order` does for the chain. So the
test checks the whole path: the logic, the chain order, the pulse encoding, RMT, and
the LEDs at the end of the wire. The S31's test reads the Mosaico's one "LED", the
motor indicator, which lights while the motor runs, and checks the first pulse of the
alarm pattern and the pause after it:

```rust
{{#include ../../code/host/firmware-tests/tests/ch12_lights.rs:motor}}
```

## The Lab Monitor

The Lab Monitor now has a status at a glance:

```rust
{{#include ../../code/firmware/ch12-leds-pwm-encoders-logic/src/status.rs:status}}
```

`Status::of` folds the threshold's state and the latest value into three levels, and
each output shows it its own way: the S3's ring as a color, the S31's motor as a
pattern when the alarm changes. Both are pure functions in the logic crate, `ring` and
`Event::pattern`, so the capstone in Chapter 25 can drive whichever outputs a board has
from the same status. Chapter 17's dashboard has pages of its own, as tabs; on a
board with a knob, the same `Page::after` can step through them.

## On a board

The `atech14` kit has everything this chapter's S3 program uses, so flashing
`ch12_status_ring` there needs no wiring. With parts of your own:

- **WS2812 power.** Each LED draws up to 60 mA at full white. Twelve is 720 mA, more
  than a USB port's 500 mA. Power a ring from its own 5 V supply, join the grounds, and
  keep full white to short tests.
- **Logic levels.** A WS2812 at 5 V reads a high above 0.7 × 5 V = 3.5 V, and the ESP32's
  3.3 V is below that. It often works, and fails on a warm day. A level shifter such as a
  74AHCT125, or a first LED powered through a diode at about 4.3 V, makes it reliable.
- **The SPI stream's idle level.** Between frames, MOSI must stay low, or the LEDs see a
  long high pulse. Check it with a scope; if your controller idles MOSI high, start each
  frame with a zero byte and keep CS unused.
- **Encoder bounce.** Real contacts bounce, the emulator's do not. Set PCNT's filter, and
  add 10 nF capacitors from each line to ground if the count still jumps.
- **Motors.** A transistor or MOSFET to switch, a flyback diode across the motor, and a
  supply that can take its start current without resetting the chip.
- **PWM.** A scope shows frequency and duty directly; without one, an LED and your eye
  confirm that a fade runs.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with none of
> `atech14`'s parts, `ch12_status_ring` changed its status at the same readings as in
> esp32sim, from warning to alarm to normal, but without a knob or buttons it had no
> events to show and drew 4 ring frames instead of 12. The LEDs, the PWM and the encoder
> wait for the parts.

## Common pitfalls

- **Frequency and resolution that do not fit.** LEDC's `configure` fails when
  frequency × 2^bits exceeds the clock: 100 kHz at 10 bits does. Lower one of them.
- **A frame longer than the channel's RAM.** With one block, the driver refills the
  channel's RAM from the sending task every 30 µs, and a busy executor misses that:
  `TxError::Underrun`, and on a board some LEDs take stale colors. Give the channel
  enough blocks for the whole frame.
- **GRB, not RGB.** A WS2812 takes green first. Red and green swapped means the bytes
  went out in RGB order.
- **No reset gap, or too short.** Recent WS2812Bs need more than 280 µs low to latch.
  With 50 µs, every frame lands one frame late, or not at all.
- **The chain is not the ring.** Modules chain LEDs in whatever order suited their
  board layout. Map physical positions to chain indices in one table.
- **The wrong counts per detent.** A PCNT set up with one channel, or with edge
  modes that count only one edge, gives one or two counts per detent instead of four;
  a mistaken `Detents::new(2, ...)` then reports two pages per click. Count the edges
  of one click first.
- **The `Input`s dropped.** The PCNT keeps counting signals routed from pins whose
  configuration lives in the `Input` values. Move them where they live as long as the
  counting.
- **A motor straight from a pin.** It draws more current than a GPIO can give, and its
  spike can damage the pin. Always a transistor and a diode.
- **A `Watch` for events.** A watch keeps the latest value only. Two alarm events in
  quick succession would play one pattern. Events go through a `Channel`.

## Summary

- LEDC makes PWM in hardware: timers with a frequency and a duty resolution whose
  product the clock limits, channels with a duty on a pin, and fades with
  `start_duty_fade` that run without the CPU.
- Brightness needs a curve: CIE 1931 lightness maps what the eye sees to the power
  needed, and the logic crate's `Lightness` computes it in whole numbers.
- A WS2812 chain takes 24 bits per LED, green, red, blue, as pulses of 400 or 800 ns in
  1.25 µs bits, then a reset of more than 280 µs.
- The RMT plays pulse codes, two (level, length) halves per 32-bit word, from its own
  RAM, 48 words per channel; a channel given its neighbors' blocks holds a whole frame,
  where a refill from the task could come too late.
- Without an RMT, an SPI controller at 3.2 MHz draws each WS2812 bit with four SPI bits;
  the bytes go out by DMA.
- PCNT counts quadrature edges in hardware with two channels per unit; a task reads the
  16-bit counter whenever it likes, with wrapping subtraction for rollovers, and
  `Detents` rounds counts to clicks.
- A motor needs a driver transistor and a diode; on the S31 with esp-hal 1.3.0 it is a
  plain output, and patterns from the logic crate say what each event feels like.
- MCPWM drives bridges with dead time and fault inputs; LEDC covers simpler motors.
- `Sim::leds` and `Sim::turn_knob` let a test drive the knob and check the LEDs the
  board decoded.

## Exercises

1. **A breathing light.** Make the backlight output breathe while the alarm is raised:
   fade up over a second, down over a second, again and again, and stop at full
   brightness when the alarm clears. Check the end with `--pwm 14`.
   *Hint:* wait for the fade's end with `is_duty_fade_running` in a loop with a
   `Timer::after` of 20 ms, and use `select` with the change channel to stop.

2. **The grids.** The `atech14` has two 3 × 3 Light Grids on GPIOs 6 and 43. Show the
   current page number on the first grid as lit cells, using RMT channel 1.
   *Hint:* the grid is chained column-serpentine: down the left column, up the middle,
   down the right. Write the map as a table, as `KNOB_CHAIN_POSITIONS` is.

3. **An interrupt at a threshold.** Instead of polling, set PCNT thresholds at ±4 counts
   from the last detent and wake the knob task from the unit's interrupt. What do you
   gain, and what becomes harder?
   *Hint:* `set_threshold0`, `set_threshold1` and `listen`, with an interrupt handler
   that signals the task. You must move the thresholds after every detent.

4. **A strength for the motor.** On the S3, put an LEDC channel on a pin and play the
   alarm pattern with a duty of 100 % for the first pulse, 70 % for the second and 40 %
   for the third. What does `--pwm` report at the end of the pattern?
   *Hint:* set the duty with `set_duty(percent)` before each pulse, and to zero for the
   pauses.

5. **SPI timing margins.** At 3.2 MHz a WS2812 zero is 312 ns high. What happens at
   2.4 MHz with three SPI bits per LED bit, and at 4 MHz with five? Compute the high
   times and compare them with the datasheet's 400 ± 150 and 800 ± 150 ns. Change
   `encode` to a bit pattern and clock of your choice and keep its tests passing.
   *Hint:* at 4 MHz, a bit is 250 ns: `10000` and `11100` give 250 and 750 ns.
