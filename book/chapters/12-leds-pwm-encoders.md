# Chapter 12 · LEDs, PWM, Encoders and Motors

> [!NOTE]
> **Sketch, 7 December 2026.** Part II, fifth chapter. Builds on Chapters 3 (pins and
> ownership), 4 (interrupts), 5 and 6 (tasks and channels) and 11 (SPI with DMA, used
> here for an LED bit stream). Chips: S3 yes on `atech14` (LEDC, RMT per T11, PCNT per
> T12); S31 partial: the Mosaico's motor and an SPI bit stream for WS2812 LEDs, no
> PCNT (esp32sim has no S31 RMT model). Boards: `atech14` (12-LED WS2812 ring on GPIO 8,
> two 3 × 3 grids on GPIO 6 and 43, encoder CLK 5, DT 4, SW 9, buttons on GPIO 17 and
> 16) and `mosaico` (vibration motor on GPIO 8). Crates: esp-hal 1.2.3 (`ledc`, `rmt`,
> `pcnt`, `mcpwm`), a smart-LED crate per T11. Trials: T2 (LEDC on the S31), T11, T12.
> Plan: Sections 5.2, 5.3, 9 and 11.

A Lab Monitor is mostly a screen, but the parts people notice from across the room are
simpler: a ring of LEDs that turns amber when a reading drifts, a backlight that dims at
night, a knob that steps through pages, a short buzz when an alarm needs a hand. Each of
these is a timing problem. An LED that looks half as bright is switched on and off
thousands of times a second. A WS2812 pixel reads its color from pulses whose width
must be right to within a few hundred nanoseconds. A rotary encoder produces edges
faster than a task that polls it can be sure to see.

Doing any of that by toggling a GPIO from a task fails for the reason Chapter 4 showed:
software timing is only as good as the longest thing that can delay it. The ESP32 family
answers with small peripherals that generate or count edges on their own. LEDC makes PWM
waveforms and fades them without the CPU. RMT turns a list of pulse durations into a
waveform, which is exactly what a WS2812 needs. PCNT counts quadrature edges from an
encoder in hardware. MCPWM drives motors with complementary outputs. Your task sets
them up, changes a number now and then, and goes back to sleep.

The two chips differ most in this chapter. The S3 has all four peripherals, in esp-hal
and in the emulator. The S31 has none of them yet where it matters, so its program
shows a technique worth knowing anyway: making a peripheral you have (SPI) produce the
waveform of one you lack (RMT).

**In this chapter you will learn:**
- what PWM is, and how frequency and duty resolution trade against each other in LEDC
- how to dim an LED and fade it in hardware, and how a backlight differs from an LED
- how WS2812 LEDs encode colors as pulse widths, and how RMT produces them
- how to produce the same waveform as an SPI bit stream when a chip has no RMT
- how quadrature encoders work and how PCNT counts them without losing steps
- where MCPWM fits, and when LEDC is enough for a motor
- how to observe PWM, LEDs and encoder input in the emulator

## PWM with LEDC

Pulse-width modulation switches a pin between on and off at a fixed frequency and
varies the fraction of time it is on: the duty cycle. An LED driven at 1 kHz with a
25 % duty looks a quarter as bright, because your eye averages the pulses. LEDC counts
a timer up to a limit set by its resolution: at 10 bits, 1024 steps. The faster the
timer must wrap, the fewer steps fit in one period at a given clock, so frequency and
resolution are a trade you choose per timer, and every channel on that timer shares it.

Plan:
- esp-hal's `Ledc`: `set_global_slow_clock`, a low-speed timer configured with a
  frequency and duty resolution, a channel bound to a pin; `set_duty` in percent and
  `start_duty_fade` for hardware fades (check the config types' fields).
- Brightness that looks linear: duty steps that follow a curve (a lookup table in the
  logic crate, host-tested), and why the eye needs it.
- Backlights: the same channel on a panel's backlight pin; Chapter 14's boards.

> [!NOTE]
> **Emulator:** `--pwm PIN` reports the frequency in hertz and the duty in percent on
> that pin when the run stops, from the LEDC or MCPWM registers (S3). It is a snapshot
> of the configuration, not sampled edges; during a fade it reports the duty in effect
> at the end. The model runs LEDC's hardware fades and their end interrupt.

## WS2812: colors as pulse widths

Plan:
- The protocol: 24 bits per LED in GRB order, each bit a high pulse of two lengths
  followed by a low one, then a reset gap that latches the chain. Why the timing is too
  tight for a task and comfortable for RMT.
- RMT: channels, a clock divider, `PulseCode` items (level and duration pairs), a
  transmit that returns when done (`transmit`, check the async form), and the end
  marker. A smart-LED crate built on esp-hal 1.2's RMT, if T11 finds one; otherwise the
  book's own encoder in a few dozen lines.
- The `atech14` ring and grids: 12 LEDs on GPIO 8, two 3 × 3 grids on GPIO 6 and 43;
  the board reports the ring in physical order, so the logic crate's LED indices match
  what you see.

> [!NOTE]
> **Emulator:** the S3's RMT model covers TX channels: symbol RAM, the clock divider,
> the end marker and the done interrupt. RMT receive is not modeled. The `atech14`
> board decodes each RMT transmission into LED colors, shown on the `--web` page and
> available to host tests through the board model.

## The same LEDs without RMT: an SPI bit stream

If each SPI bit lasts a quarter of a WS2812 bit, four SPI bits can draw one LED bit:
`1000` is a short high pulse (a zero) and `1100` or `1110` a long one (a one). At an
SPI clock of 3.2 MHz each SPI bit lasts 312.5 ns, so four make the 1.25 µs of a WS2812
bit. A frame becomes a byte buffer four times the size of the colors, sent with
Chapter 11's SPI DMA, with MOSI as the data line and no clock pin at all. This is how
cube-exploration drives 768 LEDs from the S31's GP-SPI2, and it works on any chip with
an SPI controller.

Plan:
- The encoder as a pure function in the logic crate: colors in, SPI bytes out,
  host-tested against hand-computed patterns.
- Costs: four times the memory and a DMA buffer per frame, against a peripheral you no
  longer need.

> [!NOTE]
> **S31:** esp32sim has no RMT model on the S31, and the Mosaico has no LED chain. The
> SPI encoder runs on the S31 and its bytes can be checked with `--buslog`, but turning
> them into colors needs a board with a WS2812 chain on SPI: a board model of the book's
> own (Chapter 24), as cube-exploration's `cube-board` is.

## Rotary encoders and PCNT

Plan:
- Quadrature: two outputs 90° apart, the direction from which one leads, four edges per
  detent on most encoders; why polling misses steps.
- esp-hal's `Pcnt`: a unit with two channels, `set_edge_signal` and `set_ctrl_signal`,
  edge and control modes for ×2 or ×4 decoding, limits and thresholds with an
  interrupt, `value()` read from a task.
- The push switch (SW 9) as an async GPIO with debouncing from Chapter 5.
- Scripts: `knob cw 3` and `knob ccw 1` turn the `atech14` encoder by detents, and
  `press knob 150` presses its switch.

> [!NOTE]
> **Emulator:** the PCNT model counts every edge: the glitch filter is not modeled, so
> a firmware that relies on it to reject bounce will look fine in the emulator. The
> encoder's quadrature sequences come from the script or the `--web` page.

## Motors: on, off and in between

Plan:
- A vibration motor (the Mosaico's, on GPIO 8, on when high): a transistor switch, a
  pulse pattern as haptic feedback, and PWM for strength on hardware that has it.
- MCPWM in brief: timers, operators, complementary outputs and dead time for H-bridges;
  what esp32sim models (up-counting timers, compare and simple generator actions; no
  dead time, sync, capture or fault) and why the book stops at an overview.

> [!NOTE]
> **S31:** esp-hal 1.2.3 has no LEDC, PCNT or MCPWM driver for the S31 (its chip
> metadata lists none), although esp32sim models the S31's LEDC. So `ch12_haptics`
> drives the motor pin as a plain GPIO output, which the board model also accepts: the
> motor is on or off, and the board report counts starts and time on. PWM strength
> waits for an esp-hal release with S31 LEDC.

## Putting it together

Plan:
- `ch12_status_ring` (S3, `atech14`): the encoder selects a page (sensors, alarms,
  network), the ring shows the page as a lit segment and the Lab Monitor's status as a
  color (green, amber, red), and a button dims everything through a hardware fade. The
  logic crate maps state to LED colors and is tested on the host; a script turns the
  knob and the golden output records the pages.
- `ch12_haptics` (S31, `mosaico`): the AI button (GPIO 7) triggers alarm patterns on
  the motor; the SPI WS2812 encoder runs too, checked with `--buslog`.

## The Lab Monitor

The status ring and the haptic alarm: one `StatusIndicator` interface in the logic
crate, with a ring implementation for the S3 and a motor implementation for the S31.

## Common pitfalls

Plan: LEDC frequency and resolution that do not fit the clock (a configuration error),
GRB versus RGB order, a missing reset gap, a WS2812 data line at 3.3 V on a 5 V chain,
counting encoder edges twice per detent, a motor driven straight from a GPIO pin.

## On a board

Plan: a level shifter or a first LED powered lower for WS2812 chains, current limits
for a ring at full white, encoder bounce that the emulator does not show, a flyback
diode and a transistor for any motor, and checking PWM on a scope or by eye.

> [!IMPORTANT]
> **Open questions.** T11: esp-hal 1.2.3's RMT on `atech14` and a smart-LED crate that
> builds against it (none is in the local registry); the async RMT transmit's exact
> name. T12: PCNT with `knob`. T2: confirm that esp-hal 1.2.3 has no S31 LEDC (the plan's
> Section 5.3 says "LEDC motor yes"; the generated chip metadata lists no LEDC driver),
> and check esp-hal's `main` for S31 LEDC, PCNT and RMT. Decide whether the S31's SPI
> WS2812 output gets a small board model here or waits for Chapter 24. Check what the
> `atech14` board report prints for the LEDs at the end of a run.
