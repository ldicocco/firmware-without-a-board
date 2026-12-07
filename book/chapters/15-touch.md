# Chapter 15 · Touch Input

> [!NOTE]
> **Sketch, 7 December 2026.** Part III, second chapter. Builds on Chapters 5 (async
> GPIO, `select`), 6 (channels), 9 (I²C drivers and a shared bus), 10 (host tests and
> scripted runs), 11 and 14 (panels to draw on). Chips: S3 yes; S31 yes (CST9220 on the
> Mosaico). Boards: `waveshare-lcd4b` (GT911 at 0x14 on I2C0, SDA 47, SCL 48),
> `waveshare-amoled18-v2` (CST820 at 0x15 on I2C0, SCL 14, SDA 15, interrupt on GPIO 21,
> active low), `mosaico` (CST9220 at 0x5A on I2C0, SDA 56, SCL 3, interrupt on GPIO 6,
> low while touched) and `custom` (`ft5x06` at 0x38 to 0x3E). Crates: esp-hal 1.2.3
> (`i2c::master`, `gpio`), `embedded-hal-async`, `embassy-sync`, `heapless`. Trials: none
> of its own; it uses T3's panels. Plan: Sections 8.1 (item 3), 9 and 11.

A capacitive touch panel is a grid of electrodes under the glass and a small controller
that measures how a finger changes their capacitance. The controller does the hard part:
it scans the grid, finds up to five or ten contacts, filters them and turns each into a
coordinate. What reaches your firmware is an I²C device with a few registers: how many
points are down, and where. Some controllers also pull an interrupt line low when they
have something new, so the firmware does not have to ask.

That makes touch look like Chapter 9 again, and the drivers are short. The interesting
parts are around them. Four boards in this book carry four controllers, and each reports
points in its own register layout, its own orientation and its own idea of when a touch
ends. The UI above them should not care, so this chapter puts one trait between them and
everything else. Above the trait, a stream of raw points has to become intentions: a
tap, a long press, a swipe to the next page. That is a state machine with timing rules,
the kind of logic that is easy to get almost right, so it lives in a `no_std` crate with
host tests for every case you can think of.

The emulator makes touch testable in a way a finger is not. A script presses, moves and
releases at exact emulated times, and the `--web` page turns your mouse into a finger
when you want to explore. The same script gives the same gestures on every run, which
is what a golden test needs.

**In this chapter you will learn:**
- how capacitive touch controllers report points, and how their registers differ
- how to wait for touch with an interrupt line and when polling is the better choice
- how to map controller coordinates to the display under rotation and offsets
- how to hide four controllers behind one `TouchController` trait
- how to recognize taps, long presses and swipes in a host-tested state machine
- how to drive touch from emulator scripts and the `--web` page

## How a touch controller talks

Plan:
- The common shape: a status register (number of points, a "new data" flag), then a
  record per point (ID, x, y, sometimes size or pressure), read in one burst.
- The four controllers in brief, each with a table of the registers the driver uses:
  GT911 (16-bit register addresses, a status byte the host must clear, a product ID
  and configuration block), CST820, CST9220 and FT5x06. Register maps from datasheets
  and vendor drivers (check each); whether `embedded-hal` crates exist for any of them
  (check), otherwise the book writes each in about a hundred lines.
- Addresses: the GT911 answers at 0x14 or 0x5D depending on its interrupt pin's level
  during reset; the emulator's lcd4b model answers at 0x14.

## Interrupt or poll

Plan:
- With an interrupt line (CST820 on GPIO 21, CST9220 on GPIO 6): the touch task awaits
  a falling edge (Chapter 5), reads the points, and awaits the next edge or a short
  timeout while the finger stays down.
- Without one (the lcd4b's GT911, whose interrupt line esp32sim's board table does not
  list): poll on a `Ticker`, every 15 to 20 ms, and skip the read when the status says
  nothing changed.
- Sharing I2C0 with other devices (on the lcd4b: the TCA9554 and the ES8311): one task
  that owns the bus versus a shared-bus mutex (Chapter 6), and what each costs.

> [!NOTE]
> **Emulator:** the GT911 and CST820 models latch pointer input until the driver reads
> it, so a short tap is not lost to a slow poll. The CST9220 holds its interrupt low while
> touched; the CST820 pulls its active-low line on GPIO 21. Input reaches the models
> from scripts (`touch x y 1`, `touch x y 0`) and from the `--web` page's pointer.

## Coordinates, rotation and offsets

Plan:
- The controller's axes are not always the display's: swap, mirror and scale, set once
  per board as a small transform in the board crate, tested on the host with the four
  corners.
- Round panels: points outside the circle, and polar coordinates for a dial.
- The `--web` page can show a rotated panel view and maps the pointer back to panel
  coordinates before it reaches the model, so the firmware sees the same points as
  from a script.

## One trait for four controllers

Plan:
- A `TouchController` trait in the logic crate: an async method that returns the
  current points as a fixed-capacity `heapless::Vec` (check whether an associated
  error type is worth it), plus the board's transform applied after it.
- Four implementations in the drivers crate, one mock for host tests that replays
  recorded point streams.
- Errors as in Chapter 9: an error type with `Display` and `core::error::Error`, and
  `From` conversions from the bus error for `?`.

## From points to gestures

A gesture recognizer sees a sequence of samples (time, down or up, position) and
decides, as early as it safely can, what the user meant. A tap is a short contact that
did not move far. A long press is a contact that stayed still past a time limit, and it
must fire while the finger is still down. A swipe moved far enough, fast enough, mostly
along one axis. Each rule has a threshold, and the hard cases sit between them: a tap
with a little drift, a slow swipe, a long press that starts to move. A state machine
with explicit states (idle, pressed, long-pressed, dragging) makes each case a
transition you can name and test.

Plan:
- The recognizer as a pure `no_std` type: samples in, events out, time passed in as an
  argument rather than read from a clock, so host tests control it.
- Tests from recorded and generated streams, including jitter and dropped samples.
- Events out through a channel to the UI task (Chapter 6).

## Driving touch from scripts and the page

A script line sets the touch state at an emulated time: `3.00 touch 440 300 1` puts a
finger down, and `touch x y 0` lifts it. A swipe is a series of `touch ... 1` lines at
new positions a few tens of milliseconds apart, then a release, which is how esp32sim's
own lcd4b example swipes between pages. With `--web PORT`, the page shows the panel and
clicks and drags on it become touches, in real time.

Plan:
- A script generator in the host workspace for common gestures, so tests do not
  hand-write coordinates.

## Putting it together

Plan:
- `ch15_touch_trace`: draws every touch path on the panel, each finger stroke in a
  color, as an annotation pad: on `waveshare-lcd4b` (GT911), `waveshare-amoled18-v2`
  (CST820), `mosaico` (CST9220), and `custom` with an `ili9341` and an `ft5x06`. A
  script draws a known figure and `--tft-png` keeps the golden image.
- `ch15_gestures`: prints recognized gestures as console lines and shows them on the
  panel; the golden output is the line sequence for a scripted session.

## The Lab Monitor

The touch layer the dashboard uses: `TouchController` per board, the recognizer, and the
gesture events that Chapter 16 hands to LVGL as an input device.

## Common pitfalls

Plan: axes swapped or mirrored, the GT911's status byte never cleared (no new points),
reading points without checking the count, treating a release as a tap after a drag,
holding the I²C bus across an `.await` that waits for the panel.

## On a board

Plan: the GT911's address selection at reset, touch firmware and configuration blocks
that vary between panel batches, noise from a switching supply, a ground plane under
the glass, and interrupt lines that need a pull-up. The author's S3 project polls its
GT911 every 15 ms from the one task that owns the I²C bus, because a shared-bus wrapper
that disables interrupts for each transaction disturbed its panel's scanout.

> [!IMPORTANT]
> **Open questions.** Check the register maps of all four controllers against their
> datasheets and against what each emulator model implements (product ID, status,
> points); whether the `custom` board delivers `touch` script input to an `ft5x06` and
> on which interrupt pin, if any; whether the lcd4b GT911 model has an interrupt line;
> whether usable driver crates exist. Decide the board list for `ch15_touch_trace`
> (four boards may be too many for one chapter's golden set). Check the `--web` page's
> rotation mapping on the round panel.
