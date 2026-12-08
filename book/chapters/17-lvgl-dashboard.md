# Chapter 17 · A Touch Dashboard with LVGL

> [!NOTE]
> **Sketch, 7 December 2026.** Part III, last chapter. Builds on Chapters 6 (channels,
> `Watch`), 9 (the sensors), 12 and 13 (status ring and alarm tone), 14 (panels), 15
> (touch and gestures) and 16 (LVGL, oxivgl, the UI task). Chips: both; Trial T4 found
> that Chapter 16's glue runs on the S3 and the S31 alike. Boards:
> `waveshare-lcd4b` (480 × 480, GT911), `waveshare-amoled18-v2` (368 × 448, CST820,
> QMI8658 with `--imu-motion`), `mosaico` (480 × 480 round, CST9220, BMI270, two BMM150).
> Crates: `oxivgl` =0.9.2, `heapless` 0.9.3, `embassy-sync` 0.8.0. The names Chapter 16
> uses were checked in 0.9.2; those marked "(check)" were not seen yet. Builds on
> `ch16-lvgl`'s glue and grows `ch16-lab-ui`. Plan: Sections 7, 8.1 (item 4), 8.3, 9, 10
> and 11.

Chapter 16 put a label and a button on the screen. This chapter builds the screen the
Lab Monitor is for: a wall panel that someone glances at from the bench and touches
with a gloved finger now and then. It has to show five numbers at once, show how they
moved over the last hour, say clearly when something is wrong, and let a person change
a threshold without a laptop. LVGL has a widget for each of those jobs. The work of the
chapter is choosing among them, styling them so they read at a distance, and keeping
the screen in step with data that arrives from other tasks.

That last part is where Rust shapes the design. The UI task owns LVGL and every widget
in it, as Chapter 16 required. The rest of the firmware does not know that widgets
exist: it publishes readings, alarms and settings through channels and `Watch`
values, and it receives commands back. The view is a function of that state, updated
only where something changed. It is the model and view split you may know from desktop
or web UIs, scaled down to a `no_std` firmware with fixed-size buffers.

The chapter ends on the round panels. A 480 × 480 circle is a poor place for tabs and
tables and a good place for a single instrument: a heading and a spirit level, the idea
of esp32sim's Mosaico compass demo, built in Rust. Because that demo draws LVGL on the
same emulated panel, its frames are a reference you can compare yours with.

**In this chapter you will learn:**
- how to lay out a screen with LVGL's flex and grid layouts
- how to build a theme from shared styles, and use fonts converted for LVGL
- how to show history with charts, levels with arcs and scales, and alarms in a list
- how to draw a thermal image on a canvas and take keys from a hardware keyboard
- how to keep UI state in Rust: views updated from channels, events sent back
- how to design one instrument face for a round panel, and compare it with a C reference
- where animations help a dashboard and where they cost more than they give

## Layout: flex, grid and tabs

Plan:
- Flex rows and columns (`FlexFlow`, `FlexAlign`, sizes with `lv_pct` and
  `LV_SIZE_CONTENT`) and the grid layout (check its oxivgl wrapper) for the overview's
  tiles.
- A `Tabview` with the bar at the bottom (`set_tab_bar_position`, `add_tab`,
  `get_tab_active`), and swipes between tabs from Chapter 15's touch.
- Designing for 480 × 480 and for distance: few elements, large type, one accent color.

## Styles, themes and fonts

Plan:
- `Style::new` with a builder closure, applied with `add_style` and a `Selector`; one
  shared theme built once, because per-object inline styles each take memory from the
  LVGL pool (the author's S3 project's rule).
- States (pressed, checked, disabled) as style selectors.
- Fonts: the built-in Montserrat sizes enabled in `lv_conf.h` (`fonts::MONTSERRAT_20`),
  and a font of your own converted with LVGL's font converter for digits and units only
  (check how oxivgl 0.9.2 takes a custom font).
- Images: icons converted for LVGL at build time (check the tool in oxivgl 0.9.2).

## History, gauges and alarms

Plan:
- Charts (check): a line series per sensor over a `heapless` ring buffer of the last
  hour (Chapter 8's rule: fixed bounds are the point); updating by shifting in one point.
- Arcs and scales (check) as gauges: the bench supply's current with a red zone.
- A list (check) for alarms, newest first, each with time, sensor and value; acknowledge
  with a tap; the ring (Chapter 12) and tone (Chapter 13) follow the list's state.
- A `Table` for the overview's numbers when a chart is too much.

## Settings and input

Plan:
- A settings page with `Slider`s and `Switch`es for thresholds and the backlight;
  changes sent back as commands through a channel, applied by the owning task, and
  saved in flash in Chapter 21.
- A hardware keyboard: the CardKB2 (an I²C keyboard, at 0x5F on `custom`) as an LVGL
  keypad input device (check oxivgl's keypad support), for naming a sensor or typing a
  value; the on-screen keyboard (check) as the touch alternative.

> [!NOTE]
> **Emulator:** the `cardkb2` model starts empty, and the CLI cannot type into it yet:
> its library model takes key presses (`CardKb2::press`), so keys reach it from a host
> test through Chapter 10's harness or a board model of the book's own (Chapter 24).
> The CardKB2, the AMG8833 and the other sensors are `custom` devices; the
> `waveshare-lcd4b` board does not carry them.

## A thermal image on a canvas

Plan:
- The AMG8833's 8 × 8 temperatures (Chapter 9) scaled to a heat map on a canvas (check):
  bilinear interpolation and a color map in the logic crate, tested on the host; the
  canvas buffer's size and where it lives (internal RAM).
- Redraw only when a new frame arrives, about ten times a second at most.

## UI state in Rust

The view never asks a sensor for anything. Each task that owns data publishes it: the
sensor pipeline in a `Watch` of the latest readings, the alarm task as a list of active
alarms, the network task as a status value. The UI task's `update` reads what changed
since its last cycle and touches only the widgets that show it. Widgets send events
the other way: a slider's release becomes a `SetThreshold` command on a channel, which
the settings task applies, saves and then publishes back, so the slider and the stored
value can never disagree for long.

Plan:
- The view model as a plain struct in the `lab-ui` logic crate, with a host test that
  feeds states and checks which widgets would change.
- Animations sparingly: a value tile that fades when it changes, an alarm that pulses;
  each animation is LVGL work on every frame, measured in emulated time.

## The round instrument

Plan:
- One face: a ring of ticks (a round scale), a heading needle and its degrees, and a
  bubble that rolls to the lowest point of a circle, as the C demo draws them.
- On `mosaico` (S31): heading from a BMM150, level from the BMI270, both turned by
  `--imu-motion 1`. On `waveshare-amoled18-v2` (S3): level from the QMI8658; the board
  has no magnetometer, so the face shows tilt only (or a heading from a `custom`
  magnetometer, check).
- Comparing frames with the C demo (T4's question 3, moved here): the same LVGL release
  (9.5.0), panel and fonts; the Rust face reproduces the compass page, and both runs
  save `--tft-png` at the same emulated time with the same script. What can match pixel
  for pixel and what cannot (sensor-driven positions, timing of the last redraw).

## Putting it together

Plan:
- `ch17_dashboard` (S3, `waveshare-lcd4b`): tabs for Overview, History, Alarms, Thermal
  and Settings; values from Chapter 6's simulated pipeline (the board has no Lab Monitor
  sensors); a scripted session that swipes through the tabs, acknowledges an alarm and
  moves a slider, with a golden PNG per tab.
- `ch17_round_instrument` (S3 `waveshare-amoled18-v2`; S31 `mosaico`): the
  instrument face, a script with `--imu-motion 1`, golden PNGs at fixed times, and the
  comparison with `mosaico-demo` on the S31.

## The Lab Monitor

The dashboard of the capstone: the `lab-ui` crate's views and view model, which Chapter
25 runs on `waveshare-lcd4b` and, as the round face, on `mosaico`.

## Common pitfalls

Plan: inline styles that exhaust the pool, a chart redrawn from scratch every second,
text that does not fit a tile at a larger value, a slider that writes settings on every
movement, widgets touched from outside the UI task, a canvas buffer in PSRAM.

## On a board

Plan: readability at a distance and in daylight, touch with gloves (larger targets),
AMOLED burn-in from a static face (move it slightly, dim it at night), and the frame
rate on silicon against the emulated one.

> [!IMPORTANT]
> **Open questions.** Every widget used here in oxivgl 0.9.2: chart, arc, scale, list,
> canvas, keyboard, grid layout, keypad input, custom fonts and images (Chapter 16 used
> labels, a button, a bar, an LED, a slider and a switch). The dashboard's pool use
> against `LV_MEM_SIZE` 64 KiB, and the S3's main stack (107 KiB with Chapter 16's
> statics). TE pacing for LVGL's strips on the CO5300: Chapter 16 sends with
> `Pace::Free`; full frames in PSRAM with TE, as the C demo does, would cost 450 KiB of
> PSRAM and render time. Note that `canvas` is one of oxivgl 0.9.2's GPL-headed files
> (Chapter 16). Sensor data on `waveshare-lcd4b`: simulated
> values here, real ones in Chapter 25 through T14's board model; or run the thermal
> and keyboard parts on `custom` (an `ili9488` 320 × 480 with `ft5x06`, `amg8833` and
> `cardkb2`), which needs a panel driver for its three-byte RGB666 over SPI. Decide the
> round instrument on `waveshare-amoled18-v2` without a magnetometer. Define what "the
> frames match" means against the C demo before promising it.
