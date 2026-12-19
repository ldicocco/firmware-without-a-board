# A Touch Dashboard with LVGL

Chapter 16 put a counter, a slider and a switch on the screen. This chapter builds the
screen the Lab Monitor is for: a wall panel that someone glances at from the bench and
touches now and then, with a finger that may be in a glove. It has to show four values
at once, show how they moved over the last hour, say plainly when something is wrong,
show the bench from above through a thermal sensor, and let a person change a limit
without a laptop. LVGL has a widget for each of those jobs. The work of the chapter is
choosing among them, styling them so they read at a distance, and keeping the screen in
step with data that comes from other tasks.

That last part is where Rust shapes the design. The UI task owns LVGL and every widget
in it, as Chapter 16 required. The rest of the firmware does not know that widgets
exist: a lab task publishes readings, alarms and settings, and receives commands back.
Between the two sits a view model, a plain struct that says what the panel shows and
what changed since the last time, with no LVGL in it. It is the model and view split
you may know from desktop or web UIs, scaled down to a `no_std` firmware with buffers of
fixed size, and it can be tested on your computer in milliseconds.

The chapter ends on the round panels. A 480 × 480 circle is a poor place for tabs and a
good place for a single instrument: a compass and a spirit level. esp32sim ships a C
program for the ESP-Mosaico that draws exactly such a face with LVGL, and Chapter 16
used it as a reference. Here the Rust instrument draws the same face on the same
emulated panel, and a test compares the two frames pixel by pixel.

**In this chapter you will learn:**

- how to split a dashboard into a model with no LVGL, tested on the host, and views that
  only draw
- how to lay out a 480 × 480 panel with tabs, a grid and alignment, for reading at a
  distance
- how to build a theme from shared styles, and convert a font of your own for LVGL
- how to show history on a chart with two scales, a value on an arc, and alarms in a
  list
- how to draw an image from pixels you compute, and take a number from LVGL's keypad
- how to keep the panel in step with other tasks: a view model that says what changed,
  and commands sent back
- how to design a face for a round panel, and compare it with a C reference, pixel by
  pixel

## What runs where

Every run on a chip in this chapter is emulated, in esp32sim at revision `ab8af48c`, on
the board the table names.

| Program | ESP32-S3 | ESP32-S31 | Computer |
| --- | --- | --- | --- |
| `ch17_dashboard` | `waveshare-lcd4b`: RGB panel, GT911 | no | `ch17-desktop`, in an SDL2 window |
| `ch17_round_instrument` | `waveshare-amoled18-v2`: CO5300, QMI8658 | `mosaico`: CO5300, BMI270, BMM150 | no |

The dashboard runs on the S3's square panel only. It would run on the Mosaico too,
since Chapter 16's glue is the same on both chips, but a round panel cuts off the
corners where a tab bar and tiles live. The round panels get the instrument instead,
which is what they are good at. Four crates hold the code:

- `ch17-lab-model` is the dashboard's state with no LVGL and no chip in it: the
  simulated lab, its alarms, the commands the panel sends, the view model, the thermal
  image's arithmetic and the instrument's. It builds for the chips and runs its tests on
  your computer.
- `ch17-lab-ui` is the two views, the dashboard and the instrument, in oxivgl. Like
  Chapter 16's `ch16-lab-ui` it has no chip in it, and builds for both chips and the
  desktop.
- `ch17-lvgl` is the two programs, the glue for the round panels, and a driver for the
  AMOLED 1.8's motion sensor, the QMI8658.
- `code/desktop/ch17-desktop` runs the dashboard in a window.

## The model, without LVGL

Before any widget, decide what the dashboard is about. The Lab Monitor measures four
quantities, and every value in this chapter is an `i32` in hundredths of its unit,
Chapter 6's convention for temperatures applied to all of them:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/quantity.rs:quantity}}
```

`Readings` holds one value of each, taken at one minute of the lab's clock, and indexes
by `Quantity` through `Index` and `IndexMut`, so `readings[Quantity::Current]` reads
like what it means.

Waveshare's 4-inch board has none of these sensors; Chapter 24 adds them through a
board model of the book's own, and Chapter 25 puts this dashboard on it. Until then, a
simulated lab gives the dashboard a morning worth watching. Each quantity follows a
profile, linear between its points, with a little noise from Chapter 6's `XorShift32`:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/lab.rs:profiles}}
```

The lab's clock counts minutes from 08:00, and the programs run it sixty times faster
than real time, a minute each second. The first hour fills the chart before the program
starts; from 09:00 the dashboard watches live. At 09:02 someone switches on a hot plate:
the current jumps for two minutes, and the air warms by eight degrees.

### Alarms

An alarm has a limit and a margin. It is raised when a value goes above the limit and
cleared only when the value falls below the limit minus the margin, so a value that
hovers at the limit does not raise a new alarm every minute:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/alarms.rs:alarm}}
```

The log keeps the last six alarms, newest first. Two rules decide what the panel's
switch means. Raising an alarm needs the alarms armed; clearing one does not, so a
panel that someone disarmed does not keep a stale red tile forever:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/alarms.rs:alarms}}
```

Acknowledging is separate from clearing. A cleared alarm that nobody has seen still
counts on the alarm tab's badge; an acknowledged alarm whose value is still high still
colors its tile red. Those are two different questions, "is something wrong now?" and
"has someone looked?", and a panel that merges them either nags or hides.

### Commands and state

The lab task owns the alarms, and the panel only asks. What it can ask for, and what
the lab task publishes back, are two small types:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/bench.rs:messages}}
```

`Bench` is the lab task's work without the task: the lab, the alarms and the clock.
`tick` samples the next minute and checks the alarms; `apply` applies a command and
says whether it changed anything; `state` makes the copy the panel shows. The
temperature's limit is the user's, with a margin of one degree; the supply current's
is fixed at 400 mA, cleared below 350 mA. `backfill` fills the chart's history with the
hour before the program starts, which is what a panel that kept its history across a
restart would read back at boot.

None of this needs a chip, so it is tested where tests are fast. One of the 32 tests
pins the whole morning with the seed the programs use:

```sh
cd code/firmware
cargo test -p ch17-lab-model
```

## The tasks and the links

Three tasks share the work. The lab task runs the `Bench`, a thermal task plays the
thermal sensor, and the UI task runs the dashboard:

![The tasks of ch17_dashboard and what passes between them, on the thread executor; Chapter 16's flush and touch tasks, not shown, run on the interrupt executor as before. The lab task sends every minute's readings to the UI task through a channel, for the chart, and the latest alarms and settings through a signal. The thermal task sends the latest thermal frame through a signal. The UI task sends the user's commands back to the lab task through a channel.](../images/ch17-dashboard.svg)

Chapter 16's rule picks each link's type. A value that is state goes in a `Signal`,
where a newer one replaces an older one: the alarms and settings, and the thermal
frame, of which only the newest is worth drawing. A value that is an event goes in a
`Channel`, where each one counts: every minute's readings, each a point on the chart,
and every command, in the order the user made them.

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/links.rs:links}}
```

The lab task waits on two things at once, the next minute and the next command, with
`select`. A command does not wait for the minute: a tap on an alarm is acknowledged
within a frame. After every change the task publishes the new state:

```rust
{{#include ../../code/firmware/ch17-lvgl/src/bin/ch17_dashboard.rs:lab}}
```

The thermal task computes a frame five times a second. The scene is a bench at 22 °C,
a little warmer toward the front, and a soldering iron's hot tip that moves around a
square every eight seconds. esp32sim has a model of the AMG8833, an 8 × 8 thermal
sensor, but only on its `custom` board; Waveshare's board does not carry one, so the
frames are computed here, in the AMG8833's shape.

## Layout: tabs, a grid and alignment

A 4-inch panel at arm's length or across a room holds less than its 480 × 480 pixels
suggest. The dashboard puts one thing on each page, five pages in all, and the tab bar
at the bottom, where a thumb reaches it from below the panel:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/mod.rs:tabs}}
```

`Tabview` keeps a page per tab, slides between them when a button is tapped, and
follows a horizontal swipe on a page, through Chapter 15's touch, with no code of the
dashboard's. The bar is 56 pixels tall, about 8 mm on the 4-inch panel: enough for a
fingertip, tight for a glove.

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/mod.rs:create}}
```

The views keep their widgets in `Tabs`, created once. Each widget wrapper in oxivgl
deletes its LVGL object when it is dropped, so a field holds every widget the view will
change later, and `Child` holds the ones it never touches again: a `Child` hands its
object to LVGL's tree for good. The tab view itself is kept in `_view` for the same
reason; nothing reads it, but dropping it would delete every page.

### A grid for the overview

The overview has a large temperature tile across the top and three smaller tiles below
it. LVGL's grid layout places children in cells of a grid whose rows and columns are
fixed sizes, the content's size, or fractions of the free space:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/overview.rs:grid}}
```

LVGL keeps pointers to the arrays of column and row sizes, it does not copy them, so
they must outlive the page. A `static` does. A local array would be gone when `new`
returns, and the grid would read whatever the stack holds next.

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/overview.rs:create}}
```

Inside a tile, alignment does the rest: the name at the top left, the value in the
middle, the clock at the top right of the temperature's tile. The supply current's tile
adds an arc as a gauge, 0 to 600 mA, with the value under it in a smaller font than the
other tiles', since "458 mA" in 28 pixels does not fit inside a 64-pixel arc.

A flex layout, LVGL's other layout, would suit a row of equal tiles that wraps; the
grid suits tiles of different sizes in fixed places. The alarm list below is a flex
column, built into LVGL's `List`.

## Styles, a theme and a font of your own

A dashboard that is read from across a room needs few colors, each with one meaning.
This one has a blue accent, the orange of the current, a red for alarms only, and
greys:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/theme.rs:colors}}
```

oxivgl 0.9.2 has two ways to style a widget. The inline setters, such as
`label.text_color(...)`, give the widget a local style of its own, a few bytes of
LVGL's pool for each property on each widget; the crate marks them deprecated. A
`Style` is built once and added to every widget that uses it, which costs a pointer per
widget. The dashboard builds its styles once, in a `Theme`, and every view takes them
from there:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/theme.rs:theme}}
```

`Style` is reference-counted in oxivgl, and each widget keeps a clone of the styles
added to it, so a style lives as long as the widgets that use it, even after the
`Theme` is gone. A style also takes a selector: `Part::Indicator` styles the arc's
value, not its track; a state such as `ObjState::CHECKED` styles a switch only when it
is on. LVGL's default dark theme stays underneath, so a widget the theme does not
mention still looks like part of the set.

### A font for the big number

LVGL's built-in fonts are Montserrat at the sizes `lv_conf.h` turns on: 14, 20, 28 and
48 pixels, and 32 for the round face. The temperature on the overview should be larger
than 48, and only needs digits, a point, a minus sign, a space, the degree sign and a
C. A built-in size with all of ASCII would be mostly characters the panel never draws.

LVGL's fonts are C: a bitmap of every glyph, a table of their boxes and advances, and
a map from characters to glyphs. LVGL's own converter, `lv_font_conv`, is a Node.js
program. So that building the book needs no Node, `tools/lv_font.py` writes the same
format for the simple case, with Pillow to rasterize the glyphs and fontTools to read
their advances (`pip install pillow fonttools`):

```sh
curl -LO https://raw.githubusercontent.com/lvgl/lvgl/v9.5.0/scripts/built_in_font/Montserrat-Medium.ttf
python3 tools/lv_font.py --ttf Montserrat-Medium.ttf --size 72 \
  --chars " -.0123456789°C" --name lab_digits_72 \
  -o code/firmware/ch17-lab-ui/fonts/lab_digits_72.c
```

The font file is the Montserrat that LVGL ships for its own built-in fonts, which the
first line downloads from LVGL 9.5.0's repository, under the SIL Open Font License,
whose text sits beside the C file. The script rewrites the committed C file with the
same glyphs; only its header comment, which names the font's source, comes out
shorter. Fifteen characters at 72
pixels and four bits a pixel come to 11,590 bytes of glyphs in flash. Converted at 14
pixels, the script's boxes and advances match those of LVGL's own `montserrat_14`,
which `lv_font_conv` made; the pixels differ by a level of gray here and there,
because the two rasterizers hint differently.

The C file needs LVGL's headers and the book's `lv_conf.h`, which is what LVGL itself
is built with. `oxivgl-sys` says where it unpacked LVGL through its `links` key, and
the firmware's tools and the desktop's Cargo configuration say where `lv_conf.h` is, so
`ch17-lab-ui`'s build script can compile the font with the same compiler and flags as
LVGL, for whichever target it is built for:

```rust
{{#include ../../code/firmware/ch17-lab-ui/build.rs:build}}
```

On the Rust side, the font is an `extern` static that oxivgl's `Font` wraps:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/fonts.rs:font}}
```

A character the font does not have does not stop LVGL: it draws a placeholder box, a
rectangle where the glyph should be (`LV_USE_FONT_PLACEHOLDER`). Chapter 16 warned of it
for a µ or an umlaut in the built-in fonts, and this font would show one for a `%`.
The overview uses the big font for the temperature only.

## The overview and its view model

The overview changes every minute, but most of it does not. A naive update would set
the text of all four values and the color of all four tiles every minute, and LVGL
would redraw them all. The dashboard instead asks a question first: what would a person
see change?

The answer starts with rounding. The temperature has two decimals in the model and one
on the panel; 23.47 °C and 23.52 °C both read "23.5 °C". `Shown` is a value rounded to
what the dashboard shows, and two `Shown` values are equal when they look the same:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/quantity.rs:shown}}
```

The view model is the overview reduced to what a person can see: the clock, each value
as shown, which tiles are red, and the badge's count. Comparing two of them gives a set
of changes, one bit for each part of the screen:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/view.rs:overview}}
```

`Changes` is a set of bits with the operators a set should have. `BitOr` and
`BitOrAssign` let the comparison write `changes |= Changes::CLOCK`, and `contains`
reads the set:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/view.rs:changes}}
```

The UI task keeps the overview it last showed. When the lab publishes new readings or
a new state, it builds the new overview, compares, and touches only what changed:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/mod.rs:show_overview}}
```

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/overview.rs:apply}}
```

A minute in which the temperature moves by less than a tenth changes the clock and
nothing else. The model's tests say so on the host:
`a_change_too_small_to_see_changes_nothing_but_the_clock`,
`a_new_value_changes_its_tile_only`, and one that raises and clears an alarm and checks
that the tile's color and the badge change apart. Those tests check the dashboard's
behavior with no LVGL, no chip and no emulator.

The overview also reports LVGL's pool after each update, through `PoolSignal`, for the
lab task to print at the end. Only the UI task may call into LVGL, even to read a
counter, so the number travels as a message like everything else.

The update itself takes whatever arrived since the last run of LVGL's timers and never
waits:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/mod.rs:update}}
```

## History on a chart

The history tab shows the last hour of the temperature and the supply current on one
chart. LVGL's `Chart` keeps a fixed number of points per series; in `Shift` mode a new
point enters on the right and the oldest leaves on the left, which is what an hour that
moves on by a minute needs. The chart redraws only its own area when a point arrives.

The two quantities have different units, so each has its own axis. The chart has a
primary and a secondary Y axis, each with its own range, and each series is assigned
to one. The points are integers in the axis's units, so the temperature goes in as
tenths of a degree and the current as whole milliamps:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/history.rs:ranges}}
```

LVGL 9 dropped the chart's own axis labels in favor of `Scale`, a widget of its own that
draws ticks and labels along a line or an arc. A vertical scale on each side of the
chart, as tall as the chart and aligned to its edges with `align_to`, gives the axes
their numbers. The left scale labels the same span as the chart's tenths, but in whole
degrees, 15 to 35:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/history.rs:create}}
```

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/history.rs:push}}
```

The history is a `heapless::Deque` of sixty readings in the model, the fixed bound of
Chapter 8: `History<HOUR>` cannot grow, and pushing into a full one drops the oldest.
The chart's points live in LVGL's pool, sixty per series.

### A bug below LVGL

The first run of the history tab drew every scale label as its first digit only: 3, 3,
2, 2, 1 down the left side, where 35, 30, 25, 20 and 15 belonged. A wider scale did
not help, and nor did shorter numbers. The cause was not in the dashboard, nor in LVGL.

LVGL formats each label into a buffer on the stack and, because the buffer dies when the
function returns, asks the draw task to copy it: `lv_strndup(text, LV_TEXT_LEN_MAX)`,
which calls the C library's `strnlen`. The firmware has no C library. esp-rom-sys, the
crate under esp-hal that supplies the C functions a firmware links against, some from
the chip's ROM and some written in Rust, defines `strnlen` in Rust, with the limit typed
`isize`. LVGL's `LV_TEXT_LEN_MAX` is `UINT32_MAX`, which a 32-bit `isize` reads as -1,
and the loop stopped after its first character, when the length 1 was no longer below
-1. Every text LVGL copies before drawing it was cut to one character: scale labels, and
a dropdown's selected item, among others. Labels draw their text in place, which is why
Chapter 16 never noticed.

The fix is one line of `lv_conf.h`. LVGL can use its own string functions instead of
the C library's:

```c
{{#include ../../code/firmware/lv-conf/lv_conf.h:strings}}
```

Two lessons are worth keeping. A C library on a Rust firmware is assembled from Rust
pieces, and its signatures are only as right as the declarations someone wrote. And
the emulator ran the real machine code: the bug would have looked the same on a board,
where it would have been far harder to pin down. The change moved Chapter 16's
render times a little, and its goldens with them.

## A thermal image

The thermal tab shows the bench from above: 8 × 8 temperatures, interpolated to 64 × 64
pixels and colored. LVGL has a `Canvas` widget, a buffer you draw into, but oxivgl
0.9.2's `canvas.rs` and `draw_buf.rs` are two of the files that carry GPL-3.0-only
headers against the crate's `MIT OR Apache-2.0` (Chapter 16), and the book's code
avoids them. An `Image` whose source is a buffer of the book's own does the same job.

The arithmetic is in the model, where the host tests it. A sensor frame is
temperatures in hundredths of a degree; `at` interpolates between the four sensor
pixels around a point, in 256ths of a pixel, with integers only:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/heat.rs:frame}}
```

`render` interpolates first and colors second. Interpolating colors would blend, say,
dark blue and yellow into gray, a color no temperature on the scale has; interpolating
temperatures and coloring each pixel keeps every pixel on the color map. The map is
the "iron" palette of thermal cameras, dark blue through purple and red to pale
yellow, stretched from the frame's coolest pixel to its warmest:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/heat.rs:render}}
```

The UI side owns 8 KiB of pixels in a static, and describes them to LVGL as an RGB565
image:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/thermal.rs:buffer}}
```

The pixels stay in internal RAM. LVGL reads them every time it draws the tab, and on
the S3 the RGB panel's scanout already keeps PSRAM busy (Chapter 14). LVGL draws the
image four times larger, 256 × 256, with the widget sized to the result and the image
stretched to fill it:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/thermal.rs:create}}
```

A new frame is rendered into the same pixels, and the image is invalidated so that
LVGL draws it again. This is safe because only the UI task writes the pixels, and only
between two runs of LVGL's timers, never while LVGL draws:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/thermal.rs:show}}
```

Look closely at the screen below and you will see faint straight lines across the hot
spot, along the sensor's pixel boundaries. Bilinear interpolation is continuous but not
smooth: its slope jumps at each sensor pixel, and an eye trained on edges sees the
jump, most of all where the color map changes fast. A wider hot spot makes the lines
fainter; a bicubic interpolation removes them, at more arithmetic per pixel (an
exercise).

## Alarms in a list

The alarms tab is LVGL's `List`, a column of buttons, each with an icon and a text.
Alarms change a few times an hour, so the list is built again from the state when it
changes, instead of edited row by row. An unacknowledged alarm has a warning icon and a
red text; an acknowledged one has a check mark:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/alarms.rs:show}}
```

A tap on a row should acknowledge its alarm, which raises a question Chapter 16 did not
have: where does the tap arrive? LVGL sends an event to the object that was tapped, the
row's button. Only if the button has the `EVENT_BUBBLE` flag does the event go on to its
parent, and on to the parent's parent only if that has the flag too. oxivgl's `View`
registers the view's handler on the screen. The tabs lie between the screen and a row,
several of LVGL's own objects deep, and setting the flag on each is fragile. So each row
bubbles one level, to the list, and the dashboard listens on the list as well as on the
screen:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/mod.rs:listen}}
```

The handler matches the event's target against the rows it made, and returns the alarm
to acknowledge, if it is not acknowledged already:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/alarms.rs:clicked}}
```

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/mod.rs:on_event}}
```

The dashboard does not mark the alarm acknowledged itself. It sends the command, the
lab task applies it and publishes its state, and the list shows the state. The round
trip takes a frame or two, and in return the panel can never show an alarm as seen
that the lab task does not know about. `send` keeps up to four commands that the
channel had no room for and retries them on the next update; a fifth is dropped, and
the user taps again.

The alarms tab's button carries a red badge with the count of unacknowledged alarms. It
is a label on the tab bar's fourth button, taken from the bar with `get_child(3)`, with
`IGNORE_LAYOUT` so that the button's own layout leaves it where it is put, at the top
right.

## Settings: a keypad and a switch

The settings tab changes the temperature alarm's limit and arms or disarms the alarms.
A slider, as in Chapter 16, is quick but imprecise at a tenth of a degree with a
finger. Here the limit is typed: a one-line text area that accepts digits and a point,
and LVGL's `Keyboard` in its number mode, bound to the text area, which types into it
and sends `READY` when its check-mark key is pressed:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/settings.rs:create}}
```

The keypad and the switch bubble their events to the page, where the dashboard listens.
On `READY`, the text is parsed in the model, which knows nothing of LVGL and is tested
on the host with every malformed input worth trying:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/limit.rs:parse}}
```

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/settings.rs:on_event}}
```

A refused limit stays on the panel with the reason, "50: between 15 and 45 °C", and
sends nothing. An accepted one is sent, and the text area is emptied. What the tab
shows next is not what was typed but what the lab task published after applying it:
the placeholder in the empty text area, the status line and the switch all come from
`LabState`:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/dashboard/settings.rs:show}}
```

> [!NOTE]
> **Emulator:** a hardware keyboard would also do: the CardKB2, an I²C keyboard, as an
> LVGL keypad input device. esp32sim models it at 0x5F, but its command line attaches
> it only to the `custom` board and cannot type into it: keys reach the model only from
> a host test that holds it and calls its `press`. oxivgl 0.9.2 has the input device
> for it, `KeypadIndev`, which an exercise below uses. The touch keypad works on every
> board, so the dashboard uses it.

## Running the dashboard

The program creates the links, starts Chapter 16's glue with its board macro, fills the
history, spawns the lab and thermal tasks, and hands the dashboard to `Ui::run`:

```rust
{{#include ../../code/firmware/ch17-lvgl/src/bin/ch17_dashboard.rs:settings}}
```

```rust
{{#include ../../code/firmware/ch17-lvgl/src/bin/ch17_dashboard.rs:main}}
```

A touch script drives a session: it visits each tab, acknowledges the first alarm,
types 26 on the keypad, disarms the alarms, swipes back one page and returns to the
overview. The emulated test below writes the script from Rust, and the command line
reads the file it wrote:

```sh
tools/fw.py s3 run -p ch17-lvgl --bin ch17_dashboard -- --board waveshare-lcd4b \
  --flash-mb 16 --psram-mb 8 --script code/firmware/ch17-lvgl/scripts/dashboard.txt \
  --tft-png dashboard.png --exit-on "ch17_dashboard: done" --max-seconds 40
```

The program's own lines:

```text
{{#include ../../code/firmware/ch17-lvgl/golden/ch17_dashboard-s3.txt}}
```

The current's alarm is raised at 09:03, about three seconds in. The user acknowledges it
at five seconds, before it clears, so the acknowledgment comes first in the log. The
temperature's alarm is raised at 09:07 and stays: at 29 °C the air is still above the
new limit of 26 °C when the user disarms, and disarming does not clear an alarm, it only
stops new ones.

The pool's peak, 33,948 bytes, is the dashboard with all five tabs built and visited,
against 9,048 for Chapter 16's counter and button on the same board. It is about half
of the 64 KiB that `lv_conf.h` gives LVGL, with room for the exercises. The thermal
image's pixels are not in it: they are the book's own static.

The test saves each tab just before the user leaves it, the settings tab just before
the switch is tapped:

![The overview tab at 09:00, before any alarm: a large tile at the top with Temperature 22.5 °C in big digits and the clock 09:00, and three smaller tiles below: Humidity 43 %, Pressure 1012 hPa, and Supply current 119 mA under an orange arc that is a fifth full. The tab bar along the bottom has Overview highlighted.](../images/screens/ch17-tab-overview-s3.png)

![The history tab: a chart of the last hour with a blue temperature line rising slowly near 22 °C and an orange current line flat near 120 mA, with a blue scale from 15 to 35 on the left and an orange scale from 0 to 600 on the right, and the legend Temperature, °C and Supply current, mA below.](../images/screens/ch17-tab-history-s3.png)

![The thermal tab: the title The bench, from above, a square heat map in dark blue and purple with a yellow and orange hot spot in its lower right, and the line coolest 23.84 °C, warmest 47.12 °C under it. The alarms tab's button carries a red badge with 1.](../images/screens/ch17-tab-thermal-s3.png)

![The alarms tab: a list with two rows, 09:07 Temperature 29.2 °C in red with a warning icon, and 09:03 Supply current 458 mA, cleared, in white with a check mark.](../images/screens/ch17-tab-alarms-s3.png)

![The settings tab: Alarm above, an empty text field with the placeholder 26.0, °C, and a blue switch labeled Armed; the line Alarm above 26.00 °C; and a number keypad with 1 to 9, 0, a point, plus and minus, cursor keys, backspace, a key with a keyboard on it, and a check mark.](../images/screens/ch17-tab-settings-s3.png)

And back on the overview at the end of the run, with the temperature in alarm:

![The overview tab at 09:14: the temperature tile is red, showing 29.0 °C; Humidity 38 %, Pressure 1012 hPa, Supply current 127 mA; the alarms tab's badge shows 1.](../images/screens/ch17-dashboard-s3.png)

### The emulated test

The emulated tests are in `firmware-tests/tests/ch17_lvgl.rs`. The dashboard's layout
is repeated there, because `ch17-lab-ui` needs LVGL's C, which the host workspace does
not build. The tabs' buttons are computed from their index; the rest are coordinates
read from the screens:

```rust
{{#include ../../code/host/firmware-tests/tests/ch17_lvgl.rs:layout}}
```

```rust
{{#include ../../code/host/firmware-tests/tests/ch17_lvgl.rs:dashboard_script}}
```

The test runs the chip to just before each tap that leaves a tab and keeps the frame,
then runs to the end. It checks that the swipe turned back to the alarms tab, that the
commands reached the lab task in order, two pixels of the final overview, and the
golden file:

```rust
{{#include ../../code/host/firmware-tests/tests/ch17_lvgl.rs:dashboard_test}}
```

With `SIM_BLESS=1` the test also writes the five tab screens above, so the book's images
come from the same run as its assertions.

## Iterating on the desktop

The desktop program is Chapter 16's, with the dashboard in the window and two threads
where the firmware has two tasks:

```rust
{{#include ../../code/desktop/ch17-desktop/src/main.rs:lab}}
```

The lab thread looks for commands every 20 ms instead of awaiting them, since a thread
has no `select`; a click on an alarm is acknowledged within a frame or two either way.
From `code/desktop`, with SDL2 installed as in Chapter 16:

```sh
cargo run -p ch17-desktop
```

The terminal prints the same alarms as the chip, because the lab is the same code with
the same seed. The font is compiled for your computer by the same build script, from
the same C file.

## The round instrument

A round panel wants one thing in the middle. The instrument is a compass and a spirit
level: a ring of 73 ticks, a needle that points north with the heading of the panel's
top edge above it, and a bubble that rolls to the lowest point of a small ring, as a
level's bubble rises to the highest. Its layout is that of esp32sim's Mosaico demo,
the C program Chapter 16 booted, so that the two can be compared:

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/instrument.rs:look}}
```

```rust
{{#include ../../code/firmware/ch17-lab-ui/src/instrument.rs:create}}
```

The ring is a `Scale` in its round mode over the full circle, rotated so that its zero
is at the top, with every sixth tick a major one and no labels. The needles are `Line`s
that are children of the scale, and the scale turns them: `set_line_needle_value` takes
a line, a length and a value on the scale, and moves the line's points from the center
outwards. The hub, a small disc, covers where the two needles meet. Everything is
created once; `update` moves the bubble, turns the needles and writes the heading.

### The face's arithmetic

The sensors give an acceleration in g and a magnetic field in µT. The face turns them
into pixels and degrees, in the model, where the host tests it:

```rust
{{#include ../../code/firmware/ch17-lab-model/src/face.rs:attitude}}
```

```rust
{{#include ../../code/firmware/ch17-lab-model/src/face.rs:face}}
```

At rest, an accelerometer reads the reaction to gravity, 1 g pointing up, away from the
ground. On a panel standing upright that is -1 g along y, since y runs down the screen.
The bubble goes the other way, to the bottom of its ring, as far as the ring lets it:
50 pixels, the ring's radius less the bubble's. The needle points along the horizontal
field, and the heading is the compass direction the screen's top edge faces.

The rounding follows the C demo's, deliberately. The demo rounds with `lrintf`, which
rounds halves to even, and stores a quotient in an integer, which truncates. Rust's
`f32::round` rounds halves away from zero, so `whole` uses `libm::rintf`, and
`truncate` is the one `as` conversion in the crate that is meant to drop the fraction.
A bubble one pixel off would be invisible to a person and a failure for the frame
comparison below.

### The sensors

On the ESP-Mosaico the sensors are Chapter 9's: the BMI270 and the first BMM150, on
the I²C bus they share with the touch controller. The Waveshare AMOLED 1.8 has a
QMI8658, a six-axis IMU of QST's, and no magnetometer, so on the S3 the instrument is a
level only and shows the roll in degrees where the heading would be.

The QMI8658's driver needs only what a level needs: check the chip's identity, turn the
accelerometer on at ±8 g, and read three axes:

```rust
{{#include ../../code/firmware/ch17-lvgl/src/qmi8658.rs:registers}}
```

```rust
{{#include ../../code/firmware/ch17-lvgl/src/qmi8658.rs:new}}
```

It returns Chapter 9's `Acceleration`, so the two boards' sensors meet in one type.
`Sensors` hides which board it is, with a field per sensor and a `cfg` per chip, the one
place in the program that knows. The QMI8658 sits a quarter turn round on its board,
its x up the screen and its y to the right, and `read` turns its axes into the screen's:

```rust
{{#include ../../code/firmware/ch17-lvgl/src/motion.rs:sensors}}
```

### The program

The instrument takes no touch, so its glue is Chapter 16's without the touch task: the
panel's flush on an interrupt executor, and LVGL on the main task. A motion task reads
the sensors ten times a second, as the C demo does, and hands each reading to the face
through a `Signal`, since only the newest attitude matters:

```rust
{{#include ../../code/firmware/ch17-lvgl/src/bin/ch17_round_instrument.rs:motion}}
```

```rust
{{#include ../../code/firmware/ch17-lvgl/src/bin/ch17_round_instrument.rs:main}}
```

esp32sim's `--imu-motion 1` plays a 30-second script on the board's motion sensors: it
holds the board upright and still for three seconds, then swings and tilts it, and
later shakes and flips it. On the S31:

```sh
tools/fw.py s31 run -p ch17-lvgl --bin ch17_round_instrument -- --board mosaico \
  --imu-motion 1 --tft-png instrument.png \
  --exit-on "ch17_round_instrument: done" --max-seconds 30
```

```text
{{#include ../../code/firmware/ch17-lvgl/golden/ch17_round_instrument-s31.txt}}
```

On the S3, with the AMOLED 1.8 (`--board waveshare-amoled18-v2 --flash-mb 16
--psram-mb 8 --imu-motion 1`):

```text
{{#include ../../code/firmware/ch17-lvgl/golden/ch17_round_instrument-s3.txt}}
```

The bubbles agree second by second on the two boards, which is the test of the
QMI8658's axis turn: the motion script moves the board, and each board's model reports
it in its own sensor's frame. Had the turn been wrong, the S3's bubble would have
rolled sideways at rest.

![The round instrument on the ESP-Mosaico after eight seconds: a black face with a ring of cyan major ticks and gray minor ticks, the heading 193° S in white at the top, a cyan level ring in the middle with its bubble low on the left, a needle whose red north end points down and to the right toward a red N, a gray south end, a light hub, the title Lab Monitor in cyan, and ESP32-S31 • up 7 s in gray at the bottom.](../images/screens/ch17-round-instrument-s31.png)

![The same face on the Waveshare AMOLED 1.8's 368 × 448 panel from the ESP32-S3: the ring of ticks, the roll -60° at the top, the bubble low on the left of its ring, no needle, Lab Monitor, and ESP32-S3 • up 8 s.](../images/screens/ch17-round-instrument-s3.png)

The AMOLED 1.8's panel is a rectangle, so the ring is as large as its width allows, 344
pixels, and the heading and title sit at the same fraction of the ring's radius as on
the Mosaico, not at the C demo's 146 pixels, which on the smaller ring would cross the
ticks.

> [!NOTE]
> **On a board:** the Mosaico's screen says "up 7 s" although the console has
> printed its eighth second; the S3's has caught up and says "up 8 s". The screen
> shows the last frame LVGL finished, and the motion task runs ahead of it by up to a
> refresh and a flush. Render time on silicon decides how far behind the face runs;
> measure it there before you promise a smooth needle.

## Comparing frames with the C demo

The C demo and the Rust instrument draw the same face with the same LVGL release,
9.5.0, the same built-in Montserrat fonts, on the same emulated CO5300, from the same
emulated sensors. If the Rust side gets its arithmetic, its styles and its glue right,
the frames should match. That is a sharper test than any assertion about a few pixels,
and it needs two things from the harness.

First, the motion script. `SimBuilder::imu_motion` selects it, as `--imu-motion` does on
the command line, and refuses a board without motion sensors. Second, the demo itself.
esp32sim's repository ships its three images, bootloader, partition table and
application, for its browser page, without an ELF. `Firmware::esp32sim_demo` finds the
checkout Cargo made of esp32sim, through `cargo metadata`, and merges the three into one
flash image at the offsets the chip's ROM and ESP-IDF expect. The `Firmware` it
returns has no ELF:

```rust
{{#include ../../code/host/sim-harness/src/firmware.rs:demo}}
```

The test boots both on `mosaico` with the motion script, runs each for 2.5 seconds,
while the board is still at rest, and counts the pixels that differ in bands of rows,
from the top of the panel to the bottom:

```rust
{{#include ../../code/host/firmware-tests/tests/ch17_lvgl.rs:regions}}
```

```rust
{{#include ../../code/host/firmware-tests/tests/ch17_lvgl.rs:compare_test}}
```

The result is a golden file:

```text
{{#include ../../code/firmware/ch17-lvgl/golden/ch17_face_vs_c_demo-s31.txt}}
```

The ring, the heading, the level, the needle and the uptime line are identical, pixel
for pixel. The only differences are the two lines that differ on purpose: the title,
"Lab Monitor" where the demo says "ESP-Mosaico", and the demo's hint, "touch me • AI:
colour • BOOT: page", for features the instrument does not have:

![The C demo's face on the ESP-Mosaico at 2.5 seconds: the ring of ticks, 270° W at the top, the needle pointing right to a red N, the bubble at the bottom of the level, the title ESP-Mosaico, the hint touch me • AI: colour • BOOT: page, and ESP32-S31 • up 2 s.](../images/screens/ch17-face-c-s31.png)

![The Rust instrument's face at the same time: identical, except for the title Lab Monitor and no hint line.](../images/screens/ch17-face-rust-s31.png)

What the match shows is specific. LVGL renders the same widgets the same way whether C
or Rust created them, which nobody doubted; but the Rust side reproduced every size,
offset, color and style of the demo, its rounding included, and its glue delivered every
strip to the panel with the right bytes in the right place. A one-pixel error in the
bubble's arithmetic, a swapped byte or a lost strip would each show as a nonzero count.

What it does not show is timing. The comparison is at rest, after both programs have
finished drawing. The C demo renders whole frames in PSRAM and sends them in step with
the panel's TE signal; the Rust glue sends 40-row strips as LVGL renders them, with
`Pace::Free` (Chapter 16). While the board moves, the two panels show different frames
at the same instant, and a comparison at 6 seconds would measure the two pipelines'
latency, not their drawing.

## The Lab Monitor

The Lab Monitor now has its dashboard. `ch17-lab-model` is the state behind it, with
the alarms, the commands and the view model, tested on the host; `ch17-lab-ui` is the
two views, which build for both chips and the desktop. Chapter 21 saves the settings
in flash, so that a reboot keeps the limit; Chapter 25 replaces the simulated lab with
real sensors on `waveshare-lcd4b`, and runs the round face on `mosaico`.

## On a board

- **Touch targets.** The tab bar's 56 pixels and the keypad's keys suit a bare finger.
  A gloved one needs more; test on the real panel with the gloves the lab uses before
  settling sizes.
- **Reading at a distance.** Look at the panel from where it will be read, not at a
  screenshot on a monitor. A 4-inch panel at two meters shows the 72-pixel temperature
  well and the 14-pixel scale labels hardly at all.
- **Burn-in on AMOLED.** A static face on an AMOLED panel wears its pixels unevenly:
  the ring and the title would, after months, leave a shadow. Move the whole face by a
  pixel or two every few minutes, dim it when nobody is near, or turn it off at night.
- **Tearing.** The needle is long and diagonal, and with `Pace::Free` a strip can land
  while the panel scans it. On glass a fast-turning needle may show a tear for a frame.
  Pacing LVGL's strips by TE, or rendering whole frames as the C demo does, fixes it at
  a cost in RAM or in latency.
- **The QMI8658's axes.** The axis turn in `Sensors::read` is the emulator's board
  model's. Check it on a real board by tilting it right: the bubble must go left.
- **A magnetometer is not a compass.** The emulator's field is clean. A real BMM150
  reads the earth's field plus the board's own: magnets in a speaker, currents in the
  traces. A heading needs a calibration, at least a hard-iron offset measured by turning
  the board round, and a tilt compensation once the board is not upright.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no panel
> or motion sensors, `ch17_dashboard` stopped at the same bring-up as Chapter 16's
> programs, and `ch17_round_instrument` at its sensors ("the motion sensors: I²C bus:
> The device did not acknowledge its address"). Every item above waits for the boards.

## Common pitfalls

- **Inline styles everywhere.** Each widget's own copy of each property costs pool. A
  dashboard of many tiles that each set five properties inline runs out of pool long
  before one with a shared theme.
- **A grid's sizes in a local array.** LVGL keeps the pointer. The layout reads freed
  stack and the tiles land in odd places, or nowhere. Use `static`s.
- **A text that does not fit.** "1012 hPa" fits a tile; "10125 hPa" or a current in
  four digits may not, and LVGL wraps or clips it. Size tiles for the longest value the
  quantity can take, not the one on the screen today.
- **Redrawing what did not change.** Setting a label's text, even to the same text,
  makes LVGL redraw it. Compare first, through a view model.
- **Events that never arrive.** A child's event reaches a listener only through objects
  that bubble. Set `bubble_events` on the row, and listen on the object it bubbles to.
- **A widget dropped too early.** Dropping an oxivgl wrapper deletes its object. A tab
  view kept in a local variable takes every page with it when `create` returns.
- **A glyph the font lacks.** A box where a character should be. Converted fonts carry
  only the characters you listed; check the list when a text changes.
- **One-character labels.** Scale labels, or a dropdown's text, cut to their first
  character: esp-rom-sys's `strnlen`. Use LVGL's own string functions.
- **Pixels in PSRAM for an image LVGL draws often.** The image's source is read on
  every draw. On the S3 PSRAM is busy with the RGB panel's scanout; keep the pixels in
  internal RAM.
- **A sensor at rest that reads nothing.** Without `--imu-motion`, esp32sim's QMI8658
  reads zeros on every axis: the bubble sits in the middle of the ring, and the roll is
  0° whatever the board does.
- **Floating point that rounds the other way.** `f32::round` and C's `lrintf` disagree
  on halves. When matching another implementation, match its rounding.

## Summary

- A dashboard splits into a model with no LVGL, which owns state and is tested on the
  host, and views that create widgets once and change only what the model says changed.
- One lab task owns the alarms and settings. The panel sends commands through a
  `Channel` and shows the state the task publishes through a `Signal`, so it never
  shows a setting the task has not applied.
- Tabs with the bar at the bottom, a grid of tiles with sizes in `static`s, and
  alignment lay out a 480 × 480 panel. One theme of shared styles keeps the pool small
  and the colors meaningful.
- Fonts are C. `tools/lv_font.py` converts the characters a dashboard needs, a build
  script compiles them with LVGL's headers, and Rust declares them as `extern` statics.
- A chart with a scale per axis shows the last hour; an arc is a gauge; a list holds
  the alarms; a keypad bound to a text area types a value, parsed in the model.
- An `Image` over a static buffer shows pixels the firmware computes, without oxivgl's
  GPL-headed canvas: interpolate temperatures, then color them.
- The round instrument computes its face in the model, rounding as the C demo does,
  and reads Chapter 9's sensors on the Mosaico and a new QMI8658 driver on the AMOLED
  1.8.
- Compared with esp32sim's C demo on the same emulated panel, the Rust face matches
  pixel for pixel except for its two different texts.
- `strnlen` from esp-rom-sys takes a signed limit; LVGL's own string functions avoid it.

## Exercises

1. **A value that shows it changed.** Make a tile's value fade in when it changes, so
   that a glance shows which value just moved.
   *Hint:* LVGL's animations change a style property over time; oxivgl wraps them as
   `Anim`. Animate the label's text opacity from 128 to 255 over 300 ms in
   `OverviewTab::apply`, only for the tiles in `Changes`. Then measure the cost: count
   the strips in the flush, as Chapter 16's `STRIPS` does, with and without the
   animation.

2. **A hardware keyboard.** Type the limit on a CardKB2 instead of the touch keypad.
   *Hint:* keep Waveshare's board and connect esp32sim's `CardKb2` model at 0x5F on
   its I²C bus from a host test, with `SimBuilder::i2c_device`; the test holds the
   model and presses keys on it. In the firmware, a task polls the keyboard on the bus
   the GT911 shares, and oxivgl's `KeypadIndev` reads the keys from a `KeypadState`
   that the task fills. Put the text area in an LVGL group and assign the group to the
   keypad device.

3. **A smoother heat map.** Replace the bilinear interpolation with a bicubic one, and
   show that the creases along the sensor's pixels are gone.
   *Hint:* do it in `ch17-lab-model`, where a test can compare the slope of the
   temperature on both sides of a sensor pixel's boundary, which jumps with bilinear
   and should not with bicubic. Keep integers, and check that
   `pixel_centers_are_the_sensor_values` still passes.

4. **A calmer needle.** The motion script's shakes make the needle jitter. Smooth the
   attitude before it reaches the face.
   *Hint:* Chapter 6's moving average works on each axis of the acceleration and the
   field, in the motion task, before the `Signal`. Smooth the vectors, not the angles:
   an average of 359° and 1° should be 0°, not 180°. Then compare the frame at rest with
   the C demo again, and explain whether it still matches.

5. **Frames in motion.** Compare the two faces at 6 seconds, while the board swings,
   and explain every region that differs.
   *Hint:* save both frames and a third image of the pixels that differ. The needle and
   the bubble differ because the two programs show different moments: count how many
   refreshes each has sent by then in esp32sim's summary of the CO5300 (`RAMWR`), and
   relate the difference to how each one paces its frames.
