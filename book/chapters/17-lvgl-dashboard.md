# Chapter 17 · A Touch Dashboard with LVGL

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

Every run on a chip in this chapter is emulated, in esp32sim 0.5.0, on the board the
table names.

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
/// The quantities on the dashboard. Every value is an `i32` in hundredths of its
/// unit: 2347 is 23.47 °C, 101325 is 1013.25 hPa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Temperature,
    Humidity,
    Pressure,
    Current,
}

impl Quantity {
    pub const ALL: [Self; 4] = [
        Self::Temperature,
        Self::Humidity,
        Self::Pressure,
        Self::Current,
    ];

    /// The quantity's place in [`Quantity::ALL`], and in every array of four
    /// values kept in that order.
    pub const fn index(self) -> usize {
        match self {
            Self::Temperature => 0,
            Self::Humidity => 1,
            Self::Pressure => 2,
            Self::Current => 3,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Temperature => "Temperature",
            Self::Humidity => "Humidity",
            Self::Pressure => "Pressure",
            Self::Current => "Supply current",
        }
    }

    pub const fn unit(self) -> &'static str {
        match self {
            Self::Temperature => "°C",
            Self::Humidity => "%",
            Self::Pressure => "hPa",
            Self::Current => "mA",
        }
    }

    /// How many decimals the dashboard shows: a tenth of a degree, whole units
    /// for the rest. A finer digit would only flicker.
    pub const fn decimals(self) -> u32 {
        match self {
            Self::Temperature => 1,
            _ => 0,
        }
    }

    /// `value` as the dashboard shows it, rounded to its decimals.
    pub fn show(self, value: i32) -> Shown {
        Shown::new(self, value)
    }
}
```

`Readings` holds one value of each, taken at one minute of the lab's clock, and indexes
by `Quantity` through `Index` and `IndexMut`, so `readings[Quantity::Current]` reads
like what it means.

Waveshare's 4-inch board has none of these sensors; Chapter 24 adds them through a
board model of the book's own, and Chapter 25 puts this dashboard on it. Until then, a
simulated lab gives the dashboard a morning worth watching. Each quantity follows a
profile, linear between its points, with a little noise from Chapter 6's `XorShift32`:

```rust
/// A profile: (minute, value) points, the minutes increasing, linear between them.
type Profile = [(u32, i32)];

/// A quiet hour, then someone reflows a board on the bench at 09:02: the air
/// warms by eight degrees and dries, and the supply current jumps while the
/// hot plate's controller switches on.
const TEMPERATURE: &Profile = &[
    (0, 2150),
    (60, 2240),
    (62, 2250),
    (68, 3050),
    (72, 3060),
    (80, 2400),
    (120, 2250),
];
const HUMIDITY: &Profile = &[
    (0, 4400),
    (30, 4620),
    (60, 4350),
    (64, 4200),
    (72, 3800),
    (90, 4300),
];
const PRESSURE: &Profile = &[(0, 101_320), (60, 101_250), (120, 101_190)];
const CURRENT: &Profile = &[
    (0, 11_800),
    (62, 12_000),
    (63, 46_000),
    (64, 45_000),
    (65, 13_000),
    (120, 12_500),
];

/// Each profile, and the noise either way, in hundredths.
const PROFILES: [(&Profile, i32); 4] = [
    (TEMPERATURE, 8),
    (HUMIDITY, 30),
    (PRESSURE, 10),
    (CURRENT, 250),
];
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
/// Which alarm: a number that grows by one for each alarm raised.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlarmId(pub u16);

/// One alarm in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alarm {
    pub id: AlarmId,
    pub quantity: Quantity,
    pub raised_at: Minute,
    /// The value that raised it.
    pub value: i32,
    /// The value has gone back below the limit's margin.
    pub cleared: bool,
    /// Someone has seen it on the panel.
    pub acknowledged: bool,
}

/// What a check of the readings changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Raised(Alarm),
    Cleared(Alarm),
}
```

The log keeps the last six alarms, newest first. Two rules decide what the panel's
switch means. Raising an alarm needs the alarms armed; clearing one does not, so a
panel that someone disarmed does not keep a stale red tile forever:

```rust
/// The alarms of every quantity, and the last `N` of them.
#[derive(Clone, Debug)]
pub struct Alarms<const N: usize> {
    limits: [Option<Limit>; 4],
    /// The alarm each quantity has raised and not yet cleared.
    raised: [Option<AlarmId>; 4],
    armed: bool,
    /// Newest first.
    log: Vec<Alarm, N>,
    next: AlarmId,
}

impl<const N: usize> Alarms<N> {
    pub fn new(limits: [Option<Limit>; 4], armed: bool) -> Self {
        Self {
            limits,
            raised: [None; 4],
            armed,
            log: Vec::new(),
            next: AlarmId(1),
        }
    }

    /// Compares each reading with its limit. Raising needs the alarms armed;
    /// clearing does not, so that a disarmed panel does not keep stale alarms.
    pub fn check(&mut self, readings: &Readings) -> Vec<Event, 4> {
        let mut events = Vec::new();
        for (slot, quantity) in Quantity::ALL.into_iter().enumerate() {
            let Some(limit) = self.limits[slot] else {
                continue;
            };
            let value = readings[quantity];
            let event = match self.raised[slot] {
                None if self.armed && value > limit.above => {
                    let alarm = self.raise(quantity, readings.minute, value);
                    self.raised[slot] = Some(alarm.id);
                    Some(Event::Raised(alarm))
                }
                Some(id) if value < limit.above - limit.margin => {
                    self.raised[slot] = None;
                    self.update(id, |alarm| alarm.cleared = true)
                        .map(Event::Cleared)
                }
                _ => None,
            };
            if let Some(event) = event {
                // Four quantities, four events at most.
                let _ = events.push(event);
            }
        }
        events
    }

    /// Marks an alarm seen. False if the log no longer has it.
    pub fn acknowledge(&mut self, id: AlarmId) -> bool {
        self.update(id, |alarm| alarm.acknowledged = true).is_some()
    }

    pub fn set_limit(&mut self, quantity: Quantity, limit: Option<Limit>) {
        self.limits[quantity.index()] = limit;
    }

    pub fn limit(&self, quantity: Quantity) -> Option<Limit> {
        self.limits[quantity.index()]
    }

    pub fn set_armed(&mut self, armed: bool) {
        self.armed = armed;
    }

    pub fn armed(&self) -> bool {
        self.armed
    }

    /// The log, newest first.
    pub fn log(&self) -> &[Alarm] {
        &self.log
    }

    /// Alarms nobody has acknowledged yet.
    pub fn unacknowledged(&self) -> usize {
        self.log.iter().filter(|alarm| !alarm.acknowledged).count()
    }

    /// Adds an alarm at the front of the log; a full log forgets its oldest.
    fn raise(&mut self, quantity: Quantity, raised_at: Minute, value: i32) -> Alarm {
        let alarm = Alarm {
            id: self.next,
            quantity,
            raised_at,
            value,
            cleared: false,
            acknowledged: false,
        };
        self.next = AlarmId(self.next.0.wrapping_add(1));
        if self.log.is_full() {
            self.log.pop();
        }
        // There is room now, and the front is where the newest goes.
        let _ = self.log.insert(0, alarm);
        alarm
    }

    fn update(
        &mut self,
        id: AlarmId,
        change: impl FnOnce(&mut Alarm),
    ) -> Option<Alarm> {
        let alarm = self.log.iter_mut().find(|alarm| alarm.id == id)?;
        change(alarm);
        Some(*alarm)
    }
}
```

Acknowledging is separate from clearing. A cleared alarm that nobody has seen still
counts on the alarm tab's badge; an acknowledged alarm whose value is still high still
colors its tile red. Those are two different questions, "is something wrong now?" and
"has someone looked?", and a panel that merges them either nags or hides.

### Commands and state

The lab task owns the alarms, and the panel only asks. What it can ask for, and what
the lab task publishes back, are two small types:

```rust
/// What the panel asks of the lab task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Acknowledge(AlarmId),
    /// The temperature alarm's limit, in hundredths of a degree.
    Limit(i32),
    Armed(bool),
}

/// The alarms and settings, as the lab task holds them. The task publishes a
/// copy after every change; the panel shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LabState {
    /// Newest first.
    pub alarms: Vec<Alarm, LOG>,
    pub limit: i32,
    pub armed: bool,
}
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
/// Every minute's readings: each one is a point on the chart.
pub type ReadingChannel = Channel<CriticalSectionRawMutex, Readings, 4>;
pub type ReadingSender = Sender<'static, CriticalSectionRawMutex, Readings, 4>;
pub type ReadingReceiver = Receiver<'static, CriticalSectionRawMutex, Readings, 4>;

/// The alarms and settings: only the latest matters.
pub type StateSignal = Signal<CriticalSectionRawMutex, LabState>;

/// The newest thermal image: an older one is not worth drawing.
pub type ThermalSignal = Signal<CriticalSectionRawMutex, ThermalFrame>;

/// What the user asked for, in order.
pub type CommandChannel = Channel<CriticalSectionRawMutex, Command, 4>;
pub type CommandSender = Sender<'static, CriticalSectionRawMutex, Command, 4>;
pub type CommandReceiver = Receiver<'static, CriticalSectionRawMutex, Command, 4>;

/// LVGL's pool, which only the UI task may read, for a task that reports it.
pub type PoolSignal = Signal<CriticalSectionRawMutex, Pool>;

/// The dashboard's ends of the links, and what it shows before the lab task
/// has published anything.
pub struct Links {
    pub readings: ReadingReceiver,
    pub state: &'static StateSignal,
    pub thermal: &'static ThermalSignal,
    pub commands: CommandSender,
    pub pool: &'static PoolSignal,
    /// The hour before the program started, for the chart.
    pub history: History<HOUR>,
    pub initial: LabState,
}
```

The lab task waits on two things at once, the next minute and the next command, with
`select`. A command does not wait for the minute: a tap on an alarm is acknowledged
within a frame. After every change the task publishes the new state:

```rust
/// Runs the lab: each minute, the readings for the chart and any alarm the
/// readings raised or cleared; between minutes, the panel's commands, at once.
/// After every change it publishes the alarms and settings.
#[embassy_executor::task]
async fn lab(mut bench: Bench, readings: ReadingSender, commands: CommandReceiver) {
    let mut ticker = Ticker::every(MINUTE);
    let mut minutes = 0;
    while minutes < MINUTES {
        match select(ticker.next(), commands.receive()).await {
            Either::First(()) => {
                minutes += 1;
                let (sample, events) = bench.tick();
                for event in &events {
                    println!("lab: {event}");
                }
                if readings.try_send(sample).is_err() {
                    println!("lab: the panel missed {}", sample.minute);
                }
                if !events.is_empty() {
                    STATE.signal(bench.state());
                }
            }
            Either::Second(command) => {
                if bench.apply(command) {
                    println!("lab: {command}");
                    STATE.signal(bench.state());
                }
            }
        }
    }
    if let Some(pool) = POOL.try_take() {
        println!(
            "lvgl: pool {} of {} bytes in use, at most {}",
            pool.used, pool.size, pool.peak
        );
    }
    println!("ch17_dashboard: done");
}

/// The thermal sensor: a new frame five times a second.
#[embassy_executor::task]
async fn thermal() {
    let start = Instant::now();
    let mut ticker = Ticker::every(FRAME);
    loop {
        let at_ms = u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX);
        THERMAL.signal(scene(at_ms));
        ticker.next().await;
    }
}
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
/// The tabs, in the order of their buttons.
pub const TABS: [&str; 5] = ["Overview", "History", "Thermal", "Alarms", "Settings"];
/// The tab bar's height, in pixels: a fingertip and a margin.
pub const TAB_BAR: i32 = 56;

/// The widgets, once `create` has built them.
struct Tabs {
    theme: Theme,
    /// Kept for its object: dropping it would delete the tabs and all on them.
    _view: Tabview<'static>,
    overview: OverviewTab,
    history: HistoryTab,
    thermal: ThermalTab,
    alarms: AlarmsTab,
    settings: SettingsTab,
    /// The number of unacknowledged alarms, on the alarm tab's button.
    badge: Label<'static>,
    /// Where events from inside the tabs arrive: the alarm list and the
    /// settings page.
    listeners: [*mut oxivgl_sys::lv_obj_t; 2],
}
```

`Tabview` keeps a page per tab, slides between them when a button is tapped, and
follows a horizontal swipe on a page, through Chapter 15's touch, with no code of the
dashboard's. The bar is 56 pixels tall, about 8 mm on the 4-inch panel: enough for a
fingertip, tight for a glove.

```rust
fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
    let theme = Theme::new();
    let view = Tabview::new(screen)?;
    view.set_tab_bar_position(DdDir::Bottom)
        .set_tab_bar_size(TAB_BAR);
    let [overview, history, thermal, alarms, settings] =
        TABS.map(|name| view.add_tab(name));
    for page in [&overview, &history, &thermal, &alarms, &settings] {
        page.add_style(&theme.page, Selector::DEFAULT);
    }

    let alarms = AlarmsTab::new(&alarms, &theme)?;
    let listeners = [alarms.list().lv_handle(), settings.lv_handle()];
    let badge = badge(&view, &theme)?;
    self.tabs = Some(Tabs {
        overview: OverviewTab::new(&overview, &theme)?,
        history: HistoryTab::new(&history, &theme, &self.links.history)?,
        thermal: ThermalTab::new(&thermal, &theme)?,
        alarms,
        settings: SettingsTab::new(&settings, &theme)?,
        badge,
        listeners,
        _view: view,
        theme,
    });
    self.show_state();
    Ok(())
}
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
/// Three equal columns; the first row twice as tall as the second. LVGL keeps
/// pointers to these arrays, so they are statics.
static COLUMNS: [i32; 4] = [grid_fr(1), grid_fr(1), grid_fr(1), GRID_TEMPLATE_LAST];
static ROWS: [i32; 3] = [grid_fr(2), grid_fr(1), GRID_TEMPLATE_LAST];

/// Where each quantity's tile goes: (column, row, columns spanned).
const fn cell(quantity: Quantity) -> (i32, i32, i32) {
    match quantity {
        Quantity::Temperature => (0, 0, 3),
        Quantity::Humidity => (0, 1, 1),
        Quantity::Pressure => (1, 1, 1),
        Quantity::Current => (2, 1, 1),
    }
}
```

LVGL keeps pointers to the arrays of column and row sizes and does not copy them, so
they must outlive the page. A `static` does. A local array would be gone when `new`
returns, and the grid would read whatever the stack holds next.

```rust
pub fn new(page: &Obj<'static>, theme: &Theme) -> Result<Self, WidgetError> {
    page.set_grid_dsc_array(&COLUMNS, &ROWS);
    let t = tile(page, theme, Quantity::Temperature)?;
    let h = tile(page, theme, Quantity::Humidity)?;
    let p = tile(page, theme, Quantity::Pressure)?;
    let c = tile(page, theme, Quantity::Current)?;

    let clock = Label::new(&t.panel)?;
    clock.text("--:--").add_style(&theme.dim, Selector::DEFAULT);
    clock.align(Align::TopRight, 0, 0);

    // The gauge sits below the current's name, and the value, in a smaller
    // font than the other tiles', below the gauge.
    let gauge = Arc::new(&c.panel)?;
    gauge.size(GAUGE, GAUGE).align(Align::TopMid, 0, 22);
    gauge.set_bg_angles(135, 45).set_rotation(0);
    gauge.set_range_raw(0, GAUGE_MA);
    gauge.remove_style(None, Part::Knob).remove_clickable();
    gauge.add_style(&theme.track, Selector::DEFAULT);
    gauge.add_style(&theme.gauge, Part::Indicator);
    c.value.add_style(&theme.medium, Selector::DEFAULT);
    c.value.align(Align::BottomMid, 0, 0);
    Ok(Self {
        tiles: [t, h, p, c],
        clock,
        gauge,
    })
}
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
/// One accent, one warning color, and greys: a panel read from across a room
/// needs few colors, each with one meaning.
pub const BLUE: u32 = 0x21_96_f3;
pub const ORANGE: u32 = 0xff_98_00;
pub const RED: u32 = 0xb2_22_22;
pub const DIM: u32 = 0x9e_9e_9e;
pub const TILE: u32 = 0x23_27_2b;
```

oxivgl 0.9.2 has two ways to style a widget. The inline setters, such as
`label.text_color(...)`, give the widget a local style of its own, a few bytes of
LVGL's pool for each property on each widget; the crate marks them deprecated. A
`Style` is built once and added to every widget that uses it, which costs a pointer per
widget. The dashboard builds its styles once, in a `Theme`, and every view takes them
from there:

```rust
/// The styles the dashboard's widgets share. Each widget keeps a reference to
/// the styles it uses, so these live as long as the widgets do.
pub struct Theme {
    /// A tile on the overview: a rounded panel a shade lighter than the screen.
    pub tile: Style,
    /// A tile whose value is in alarm.
    pub alert: Style,
    pub dim: Style,
    pub medium: Style,
    pub large: Style,
    /// The overview's temperature, in the dashboard's own font.
    pub hero: Style,
    /// A tab's page: less padding than LVGL's default.
    pub page: Style,
    /// The count on the alarm tab's button.
    pub badge: Style,
    /// The chart: no padding, so that the scales beside it line up; and no
    /// dot on each point, which on sixty points would hide the line.
    pub chart: Style,
    pub no_points: Style,
    /// The current gauge's arc, and its track.
    pub gauge: Style,
    pub track: Style,
    /// An alarm in the list nobody has acknowledged.
    pub unseen: Style,
}

impl Theme {
    pub fn new() -> Self {
        Self {
            tile: Style::new(|s| {
                s.bg_color_hex(TILE).bg_opa(255).radius(12).pad_all(12);
                s.border_width(0);
            }),
            alert: Style::new(|s| {
                s.bg_color_hex(RED);
            }),
            dim: Style::new(|s| {
                s.text_color_hex(DIM);
            }),
            medium: Style::new(|s| {
                s.text_font(MONTSERRAT_20);
            }),
            large: Style::new(|s| {
                s.text_font(MONTSERRAT_28);
            }),
            hero: Style::new(|s| {
                s.text_font(LAB_DIGITS_72);
            }),
            page: Style::new(|s| {
                s.pad_all(8).pad_row(8).pad_column(8);
            }),
            badge: Style::new(|s| {
                s.bg_color_hex(RED)
                    .bg_opa(255)
                    .radius_circle()
                    .pad_hor(7)
                    .pad_ver(1);
                s.text_color_hex(0xff_ff_ff);
            }),
            chart: Style::new(|s| {
                s.pad_all(0);
            }),
            no_points: Style::new(|s| {
                s.size(0, 0);
            }),
            gauge: Style::new(|s| {
                s.arc_color(color(ORANGE)).arc_width(8);
            }),
            track: Style::new(|s| {
                s.arc_width(8);
            }),
            unseen: Style::new(|s| {
                s.text_color_hex(0xff_6b_6b);
            }),
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::new()
    }
}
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
whose text sits beside the C file. The script writes the committed C file again glyph
for glyph; the committed copy only adds the font's source and license to the header
comment. Fifteen characters at 72 pixels and four bits a pixel come to 11,590 bytes of
glyphs in flash. Converted at 14 pixels, the script's boxes and advances match those of
LVGL's own `montserrat_14`, which `lv_font_conv` made; the pixels differ by a level of
gray here and there, because the two rasterizers hint differently.

The C file needs LVGL's headers and the book's `lv_conf.h`, which is what LVGL itself
is built with. `oxivgl-sys` says where it unpacked LVGL through its `links` key, and
the firmware's tools and the desktop's Cargo configuration say where `lv_conf.h` is, so
`ch17-lab-ui`'s build script can compile the font with the same compiler and flags as
LVGL, for whichever target it is built for:

```rust
const FONTS: [&str; 1] = ["fonts/lab_digits_72.c"];

fn main() {
    // `oxivgl-sys` says where it unpacked LVGL; `tools/fw.py` and the desktop
    // workspace's `.cargo/config.toml` say where `lv_conf.h` is.
    let lvgl = PathBuf::from(env::var("DEP_LV_SRC_DIR").expect("oxivgl-sys's LVGL"));
    let conf =
        PathBuf::from(env::var("DEP_LV_CONFIG_PATH").expect("lv_conf.h's directory"));
    let target = env::var("TARGET").unwrap_or_default();

    let mut build = cc::Build::new();
    build
        .files(FONTS)
        .define("LV_LVGL_H_INCLUDE_SIMPLE", None)
        .define("LV_CONF_INCLUDE_SIMPLE", None)
        .include(&lvgl)
        .include(&conf)
        .warnings(false);
    // The same code-model flags `oxivgl-sys` gives LVGL: calls across the
    // Xtensa address space, and the RISC-V chip's hard-float ABI.
    if target.starts_with("xtensa") {
        build.flag("-mlongcalls");
    } else if target.starts_with("riscv32") {
        build.flag("-march=rv32imafc").flag("-mabi=ilp32f");
    }
    build.compile("lab_fonts");

    for font in FONTS {
        println!("cargo::rerun-if-changed={font}");
    }
    println!("cargo::rerun-if-env-changed=DEP_LV_CONFIG_PATH");
}
```

On the Rust side, the font is an `extern` static that oxivgl's `Font` wraps:

```rust
unsafe extern "C" {
    /// `fonts/lab_digits_72.c`: " -.0123456789°C" and nothing else.
    static lab_digits_72: lv_font_t;
}

/// The big digits, for the overview's temperature.
// SAFETY: the C file defines the symbol as a `const lv_font_t`, which lives for
// the whole program and which LVGL only reads.
pub static LAB_DIGITS_72: Font = unsafe { Font::from_raw(&raw const lab_digits_72) };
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
/// A value rounded to what the dashboard shows: 2347 hundredths of a degree
/// become 235 tenths, "23.5". Two values that look the same are equal, which is
/// what the view model compares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// The value in units of the last digit shown.
    digits: i32,
    decimals: u32,
    unit: &'static str,
}

impl Shown {
    fn new(quantity: Quantity, value: i32) -> Self {
        let decimals = quantity.decimals();
        let step = 10_i32.pow(2 - decimals);
        // Half a step away from zero, then truncate: rounds halves outwards.
        let half = if value < 0 { -step / 2 } else { step / 2 };
        Self {
            digits: value.saturating_add(half) / step,
            decimals,
            unit: quantity.unit(),
        }
    }

    /// The value in units of its last digit: tenths of a degree, whole mA.
    pub const fn digits(self) -> i32 {
        self.digits
    }

    /// The number without its unit, for a label of its own.
    pub fn number(self) -> Number {
        Number(self)
    }
}

/// The number of a [`Shown`] value: "23.5".
#[derive(Clone, Copy, Debug)]
pub struct Number(Shown);

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Shown {
            digits, decimals, ..
        } = self.0;
        let sign = if digits < 0 { "-" } else { "" };
        let abs = digits.unsigned_abs();
        match decimals {
            0 => write!(f, "{sign}{abs}"),
            _ => {
                let scale = 10_u32.pow(decimals);
                let width = usize::try_from(decimals).unwrap_or(1);
                write!(f, "{sign}{}.{:0width$}", abs / scale, abs % scale)
            }
        }
    }
}

impl fmt::Display for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.number(), self.unit)
    }
}
```

The view model is the overview reduced to what a person can see: the clock, each value
as shown, which tiles are red, and the badge's count. Comparing two of them gives a set
of changes, one bit for each part of the screen:

```rust
/// The overview's content: the clock, each value as shown, which values are in
/// alarm, and how many alarms wait to be acknowledged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    pub minute: Minute,
    pub values: [Shown; 4],
    pub alert: [bool; 4],
    pub unacknowledged: usize,
}

impl Overview {
    pub fn new(readings: &Readings, state: &LabState) -> Self {
        Self {
            minute: readings.minute,
            values: Quantity::ALL.map(|q| q.show(readings[q])),
            alert: Quantity::ALL.map(|q| state.alert(q)),
            unacknowledged: state.unacknowledged(),
        }
    }

    /// What differs between this overview, on the panel now, and `newer`.
    pub fn changes(&self, newer: &Self) -> Changes {
        let mut changes = Changes::NONE;
        for (q, quantity) in Quantity::ALL.into_iter().enumerate() {
            if self.values[q] != newer.values[q] {
                changes |= Changes::value(quantity);
            }
            if self.alert[q] != newer.alert[q] {
                changes |= Changes::alert(quantity);
            }
        }
        if self.minute != newer.minute {
            changes |= Changes::CLOCK;
        }
        if self.unacknowledged != newer.unacknowledged {
            changes |= Changes::BADGE;
        }
        changes
    }
}
```

`Changes` is a set of bits with the operators a set should have. `BitOr` and
`BitOrAssign` let the comparison write `changes |= Changes::CLOCK`, and `contains`
reads the set:

```rust
/// A set of the overview's parts: one bit for each value's text, one for each
/// value's alarm color, one for the clock and one for the alarm tab's badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes(u16);

impl Changes {
    pub const NONE: Self = Self(0);
    pub const CLOCK: Self = Self(1 << 8);
    pub const BADGE: Self = Self(1 << 9);

    pub const fn value(quantity: Quantity) -> Self {
        Self(1 << quantity.index())
    }

    pub const fn alert(quantity: Quantity) -> Self {
        Self(1 << (4 + quantity.index()))
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for Changes {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for Changes {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}
```

The UI task keeps the overview it last showed. When the lab publishes new readings or
a new state, it builds the new overview, compares, and touches only what changed:

```rust
/// Compares the overview on the panel with the newest one and changes what
/// differs; then reports LVGL's pool, which only this task may read.
fn show_overview(&mut self) {
    let (Some(tabs), Some(readings)) = (&self.tabs, &self.latest) else {
        return;
    };
    let newer = Overview::new(readings, &self.state);
    let changes = self.shown.changes(&newer);
    tabs.overview.apply(&newer, changes, &tabs.theme);
    if changes.contains(Changes::BADGE) {
        show_badge(&tabs.badge, newer.unacknowledged);
    }
    self.shown = newer;
    self.links.pool.signal(ch16_lab_ui::pool());
}
```

```rust
/// Changes the widgets that `changes` names, to show `overview`.
pub fn apply(&self, overview: &Overview, changes: Changes, theme: &Theme) {
    for (tile, quantity) in self.tiles.iter().zip(Quantity::ALL) {
        let q = quantity.index();
        if changes.contains(Changes::value(quantity)) {
            let mut text = heapless::String::<16>::new();
            let _ = write!(text, "{}", overview.values[q]);
            tile.value.text(&text);
            if quantity == Quantity::Current {
                self.gauge.set_value_raw(overview.values[q].digits());
            }
        }
        if changes.contains(Changes::alert(quantity)) {
            if overview.alert[q] {
                tile.panel.add_style(&theme.alert, Selector::DEFAULT);
            } else {
                tile.panel
                    .remove_style(Some(&theme.alert), Selector::DEFAULT);
            }
        }
    }
    if changes.contains(Changes::CLOCK) {
        let mut text = heapless::String::<8>::new();
        let _ = write!(text, "{}", overview.minute);
        self.clock.text(&text);
    }
}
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
/// Runs between LVGL's timer runs: takes what the lab task published since
/// the last update and changes the widgets that show it.
fn update(&mut self) -> Result<NavAction, WidgetError> {
    self.send(None);
    let mut changed = false;
    while let Ok(readings) = self.links.readings.try_receive() {
        if let Some(tabs) = &self.tabs {
            tabs.history.push(&readings);
        }
        self.latest = Some(readings);
        changed = true;
    }
    if let Some(state) = self.links.state.try_take() {
        self.state = state;
        self.show_state();
        changed = true;
    }
    if changed {
        self.show_overview();
    }
    if let Some(frame) = self.links.thermal.try_take()
        && let Some(tabs) = &mut self.tabs
    {
        tabs.thermal.show(&frame);
    }
    Ok(NavAction::None)
}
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
/// The chart's two axes: tenths of a degree on the left, mA on the right. The
/// left scale labels the same span in whole degrees.
const DEGREES: (i32, i32) = (150, 350);
const DEGREE_LABELS: (i32, i32) = (15, 35);
const MILLIAMPS: (i32, i32) = (0, 600);
const SIZE: (i32, i32) = (360, 330);

/// A reading as the chart's two series take it.
fn points(readings: &Readings) -> (i32, i32) {
    (
        readings[Quantity::Temperature] / 10,
        readings[Quantity::Current] / 100,
    )
}
```

LVGL 9 dropped the chart's own axis labels in favor of `Scale`, a widget of its own that
draws ticks and labels along a line or an arc. A vertical scale on each side of the
chart, as tall as the chart and aligned to its edges with `align_to`, gives the axes
their numbers. The left scale labels the same span as the chart's tenths, but in whole
degrees, 15 to 35:

```rust
pub fn new(
    page: &Obj<'static>,
    theme: &Theme,
    history: &History<HOUR>,
) -> Result<Self, WidgetError> {
    let chart = Chart::new(page)?;
    chart.size(SIZE.0, SIZE.1).align(Align::TopMid, 0, 14);
    chart.add_style(&theme.chart, Selector::DEFAULT);
    chart
        .set_type(ChartType::Line)
        .set_point_count(u32::try_from(HOUR).unwrap_or(60))
        .set_update_mode(ChartUpdateMode::Shift)
        .set_div_line_count(5, 7)
        .set_axis_range(ChartAxis::PrimaryY, DEGREES.0, DEGREES.1)
        .set_axis_range(ChartAxis::SecondaryY, MILLIAMPS.0, MILLIAMPS.1);
    chart.add_style(&theme.no_points, Part::Indicator);
    let temperature = chart.add_series(color(BLUE), ChartAxis::PrimaryY);
    let current = chart.add_series(color(ORANGE), ChartAxis::SecondaryY);
    for readings in history.iter() {
        let (t, c) = points(readings);
        chart
            .set_next_value(&temperature, t)
            .set_next_value(&current, c);
    }

    scale(
        page,
        &chart,
        ScaleMode::VerticalLeft,
        DEGREE_LABELS,
        BLUE,
        theme,
    )?;
    scale(
        page,
        &chart,
        ScaleMode::VerticalRight,
        MILLIAMPS,
        ORANGE,
        theme,
    )?;
    legend(page, "Temperature, °C", BLUE, Align::BottomLeft)?;
    legend(page, "Supply current, mA", ORANGE, Align::BottomRight)?;
    Ok(Self {
        chart,
        temperature,
        current,
    })
}
```

```rust
/// Shifts one minute in on the right; the oldest falls off the left.
pub fn push(&self, readings: &Readings) {
    let (t, c) = points(readings);
    self.chart
        .set_next_value(&self.temperature, t)
        .set_next_value(&self.current, c);
}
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
/* LVGL's own string functions, not the C library's: on the chips, esp-rom-sys
 * supplies strnlen with a signed limit, and LVGL's "no limit", UINT32_MAX, reads
 * as -1 there, so every text LVGL copies before drawing it (a scale's labels, a
 * dropdown's selection) stops after its first character. */
#define LV_USE_STDLIB_STRING    LV_STDLIB_BUILTIN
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
/// One image of the sensor, in hundredths of a degree, row 0 at the top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThermalFrame(pub [[i16; SENSOR]; SENSOR]);

impl ThermalFrame {
    /// The coolest and the warmest pixel.
    pub fn span(&self) -> (i16, i16) {
        self.0
            .iter()
            .flatten()
            .fold((i16::MAX, i16::MIN), |(low, high), &t| {
                (low.min(t), high.max(t))
            })
    }

    /// The temperature at (`x`, `y`), in 256ths of a pixel from the top left
    /// pixel's center: bilinear between the four pixels around the point.
    pub fn at(&self, x: u32, y: u32) -> i32 {
        let last = u32::try_from(SENSOR - 1).unwrap_or(7);
        let split = |v: u32| {
            let cell = (v >> 8).min(last - 1);
            (
                usize::try_from(cell).unwrap_or(0),
                i64::from(v.min(last << 8) - (cell << 8)),
            )
        };
        let ((cx, fx), (cy, fy)) = (split(x), split(y));
        let t = |col: usize, row: usize| i64::from(self.0[row][col]);
        let top = t(cx, cy) * (256 - fx) + t(cx + 1, cy) * fx;
        let bottom = t(cx, cy + 1) * (256 - fx) + t(cx + 1, cy + 1) * fx;
        let value = (top * (256 - fy) + bottom * fy) >> 16;
        i32::try_from(value).unwrap_or(0)
    }
}
```

`render` interpolates first and colors second. Interpolating colors would blend, say,
dark blue and yellow into gray, a color no temperature on the scale has; interpolating
temperatures and coloring each pixel keeps every pixel on the color map. The map is
the "iron" palette of thermal cameras, dark blue through purple and red to pale
yellow, stretched from the frame's coolest pixel to its warmest:

```rust
/// Fills `pixels`, a `side` × `side` RGB565 image, row by row. Each pixel's
/// temperature is interpolated first and colored second: blending two colors
/// would pass through hues that no temperature has. The colors stretch from the
/// frame's coolest pixel to its warmest, which the function returns.
pub fn render(frame: &ThermalFrame, side: usize, pixels: &mut [u16]) -> (i16, i16) {
    let (low, high) = frame.span();
    let range = i32::from(high - low).max(1);
    let last = u32::try_from(SENSOR - 1).unwrap_or(7) << 8;
    let steps = u32::try_from(side.saturating_sub(1).max(1)).unwrap_or(1);
    let position = |p: usize| u32::try_from(p).unwrap_or(0) * last / steps;
    for (row, line) in pixels.chunks_exact_mut(side).enumerate() {
        for (col, pixel) in line.iter_mut().enumerate() {
            let t = frame.at(position(col), position(row));
            let level = (t - i32::from(low)) * 255 / range;
            *pixel = iron(u8::try_from(level.clamp(0, 255)).unwrap_or(0));
        }
    }
    (low, high)
}

/// The "iron" color map of thermal cameras: dark blue for the coolest, through
/// purple, red and orange, to pale yellow for the warmest.
pub fn iron(level: u8) -> u16 {
    const STOPS: [(u8, [u8; 3]); 5] = [
        (0, [0, 0, 32]),
        (64, [96, 0, 144]),
        (128, [208, 32, 64]),
        (192, [248, 144, 0]),
        (255, [255, 248, 200]),
    ];
    let upper = STOPS
        .iter()
        .position(|&(at, _)| at >= level)
        .unwrap_or(4)
        .max(1);
    let ((a, from), (b, to)) = (STOPS[upper - 1], STOPS[upper]);
    let into = u16::from(level - a);
    let span = u16::from(b - a);
    let [r, g, b] = [0, 1, 2].map(|i| {
        let (from, to) = (u16::from(from[i]), u16::from(to[i]));
        (from * (span - into) + to * into) / span
    });
    ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)
}
```

The UI side owns 8 KiB of pixels in a static, and describes them to LVGL as an RGB565
image:

```rust
/// The heat map's side in pixels, and the side LVGL draws it at: four times
/// larger.
const SIDE: usize = 64;
const SHOWN: i32 = 256;

/// The heat map's pixels, RGB565, in internal RAM: 8 KiB that LVGL reads every
/// time it draws the tab.
static PIXELS: ConstStaticCell<[u16; SIDE * SIDE]> =
    ConstStaticCell::new([0; SIDE * SIDE]);
/// LVGL's description of those pixels as an image.
static IMAGE: StaticCell<lv_image_dsc_t> = StaticCell::new();

/// Describes `pixels` to LVGL as a `SIDE` × `SIDE` RGB565 image.
fn describe(pixels: *const u16) -> lv_image_dsc_t {
    let side = u32::try_from(SIDE).unwrap_or(0);
    let mut image = lv_image_dsc_t::default();
    image.header.set_magic(LV_IMAGE_HEADER_MAGIC);
    image
        .header
        .set_cf(lv_color_format_t_LV_COLOR_FORMAT_RGB565);
    image.header.set_w(side);
    image.header.set_h(side);
    image.header.set_stride(side * 2);
    image.data_size = side * side * 2;
    image.data = pixels.cast();
    image
}
```

The pixels stay in internal RAM. LVGL reads them every time it draws the tab, and on
the S3 the RGB panel's scanout already keeps PSRAM busy (Chapter 14). LVGL draws the
image four times larger, 256 × 256, with the widget sized to the result and the image
stretched to fill it:

```rust
/// Builds the tab. Call it once: the pixels are a static.
pub fn new(page: &Obj<'static>, theme: &Theme) -> Result<Self, WidgetError> {
    let pixels = PIXELS.take();
    let image = Image::new(page)?;
    image.set_src(IMAGE.init(describe(pixels.as_mut_ptr())));
    // The widget is as large as the image is drawn, and stretches it to fit.
    image.set_inner_align(ImageAlign::Stretch);
    image.size(SHOWN, SHOWN).align(Align::TopMid, 0, 48);

    let title = Child::new(Label::new(page)?);
    title.text("The bench, from above");
    title.add_style(&theme.medium, Selector::DEFAULT);
    title.align(Align::TopMid, 0, 4);
    let range = Label::new(page)?;
    range.text("--").add_style(&theme.dim, Selector::DEFAULT);
    range.align(Align::BottomMid, 0, -8);
    Ok(Self {
        image,
        pixels,
        range,
    })
}
```

A new frame is rendered into the same pixels, and the image is invalidated so that
LVGL draws it again. This is safe because only the UI task writes the pixels, and only
between two runs of LVGL's timers, never while LVGL draws:

```rust
/// Draws a new frame into the pixels and tells LVGL to draw the image again.
pub fn show(&mut self, frame: &ThermalFrame) {
    let (low, high) = render(frame, SIDE, self.pixels);
    self.image.invalidate();
    let degrees = |t: i16| Temperature::from_centi(i32::from(t));
    let mut text = heapless::String::<48>::new();
    let _ = write!(text, "coolest {}   warmest {}", degrees(low), degrees(high));
    self.range.text(&text);
}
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
/// Shows `alarms`, if they differ from what the list shows: alarms change a
/// few times an hour, so the list is built again rather than edited.
pub fn show(&mut self, alarms: &[Alarm], theme: &Theme) {
    if self.shown == alarms {
        return;
    }
    self.rows.clear();
    self.list.clean();
    for alarm in alarms {
        let icon = if alarm.acknowledged {
            &symbols::OK
        } else {
            &symbols::WARNING
        };
        let mut text = heapless::String::<48>::new();
        let _ = write!(text, "{alarm}");
        if alarm.cleared {
            let _ = text.push_str(", cleared");
        }
        let row = self.list.add_button(Some(icon), &text);
        if !alarm.acknowledged {
            row.add_style(&theme.unseen, Selector::DEFAULT);
        }
        // The tap goes up to the list, where the view listens.
        row.bubble_events();
        let _ = self.rows.push((row, alarm.id));
    }
    self.shown = alarms.iter().copied().collect();
    if alarms.is_empty() {
        self.empty.remove_flag(ObjFlag::HIDDEN);
    } else {
        self.empty.add_flag(ObjFlag::HIDDEN);
    }
}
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
/// Listens on the screen, as every view does, and on the two objects that
/// the dashboard's controls report to: one level up, not all the way.
fn register_events_on(&mut self, screen: &Obj<'static>) {
    register_event_on(self, screen.lv_handle());
    let listeners = self.tabs.as_ref().map(|tabs| tabs.listeners);
    for listener in listeners.into_iter().flatten() {
        register_event_on(self, listener);
    }
}
```

The handler matches the event's target against the rows it made, and returns the alarm
to acknowledge, if it is not acknowledged already:

```rust
/// The alarm whose row `event` tapped, if it is not acknowledged yet.
pub fn clicked(&self, event: &Event) -> Option<AlarmId> {
    if event.code() != EventCode::CLICKED {
        return None;
    }
    let target = event.target_handle();
    let (_, id) = self
        .rows
        .iter()
        .find(|(row, _)| row.lv_handle() == target)?;
    let alarm = self.shown.iter().find(|alarm| alarm.id == *id)?;
    (!alarm.acknowledged).then_some(*id)
}
```

```rust
fn on_event(&mut self, event: &Event) -> NavAction {
    let Some(tabs) = &mut self.tabs else {
        return NavAction::None;
    };
    let command = tabs
        .alarms
        .clicked(event)
        .map(Command::Acknowledge)
        .or_else(|| tabs.settings.on_event(event));
    self.send(command);
    NavAction::None
}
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
pub fn new(page: &Obj<'static>, theme: &Theme) -> Result<Self, WidgetError> {
    let caption = Child::new(Label::new(page)?);
    caption
        .text("Alarm above")
        .add_style(&theme.medium, Selector::DEFAULT);
    caption.align(Align::TopLeft, 4, 12);

    // One line of digits and a point, five characters at most.
    let entry = Textarea::new(page)?;
    entry
        .set_one_line(true)
        .set_accepted_chars(c"0123456789.")
        .set_max_length(5);
    entry.width(120).align(Align::TopLeft, 140, 0);
    let unit = Child::new(Label::new(page)?);
    unit.text("°C").add_style(&theme.medium, Selector::DEFAULT);
    unit.align(Align::TopLeft, 270, 12);

    let armed = Switch::new(page)?;
    armed.align(Align::TopRight, -84, 8);
    armed.bubble_events();
    let label = Child::new(Label::new(page)?);
    label
        .text("Armed")
        .add_style(&theme.medium, Selector::DEFAULT);
    label.align(Align::TopRight, 0, 12);

    let status = Label::new(page)?;
    status.text("").add_style(&theme.dim, Selector::DEFAULT);
    status.align(Align::TopLeft, 4, 60);

    // LVGL's keypad types into the entry; its ✓ key sends READY.
    let keypad = Keyboard::new(page)?;
    keypad.set_mode(KeyboardMode::Number).set_textarea(&entry);
    keypad.height(220);
    keypad.bubble_events();
    Ok(Self {
        entry,
        keypad,
        status,
        armed,
        shown: None,
    })
}
```

The keypad and the switch bubble their events to the page, where the dashboard listens.
On `READY`, the text is parsed in the model, which knows nothing of LVGL and is tested
on the host with every malformed input worth trying:

```rust
/// Why a typed limit was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LimitError {
    Empty,
    /// Not digits with at most one point and two decimals.
    NotANumber,
    /// A number, but outside the range the panel allows, in hundredths.
    OutOfRange(RangeInclusive<i32>),
}

/// Parses a temperature typed on the keypad into hundredths of a degree, and
/// checks it against `range`, also in hundredths.
pub fn parse_limit(text: &str, range: RangeInclusive<i32>) -> Result<i32, LimitError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(LimitError::Empty);
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 3 || fraction.len() > 2 {
        return Err(LimitError::NotANumber);
    }
    if !digits(whole) || !digits(fraction) {
        return Err(LimitError::NotANumber);
    }
    let number = |s: &str| s.parse::<i32>().map_err(|_| LimitError::NotANumber);
    let hundredths = match fraction.len() {
        0 => 0,
        1 => number(fraction)? * 10,
        _ => number(fraction)?,
    };
    let value = number(whole)? * 100 + hundredths;
    if range.contains(&value) {
        Ok(value)
    } else {
        Err(LimitError::OutOfRange(range))
    }
}
```

```rust
/// What `event` asks the lab task to do, if anything: a typed limit when the
/// ✓ key is pressed, or the switch's new position.
pub fn on_event(&mut self, event: &Event) -> Option<Command> {
    if event.matches(&*self.armed, EventCode::VALUE_CHANGED) {
        return Some(Command::Armed(self.armed.has_state(ObjState::CHECKED)));
    }
    if !event.matches(&*self.keypad, EventCode::READY) {
        return None;
    }
    let typed = self.entry.get_text().unwrap_or("");
    match parse_limit(typed, ALLOWED) {
        Ok(limit) => {
            self.entry.set_text("");
            // The lab task's state will say when it has applied it.
            self.shown = None;
            Some(Command::Limit(limit))
        }
        Err(error) => {
            let mut text = heapless::String::<40>::new();
            let _ = write!(text, "{typed}: {error}");
            self.status.text(&text);
            None
        }
    }
}
```

A refused limit stays on the panel with the reason, "50: between 15 and 45 °C", and
sends nothing. An accepted one is sent, and the text area is emptied. What the tab
shows next is not what was typed but what the lab task published after applying it:
the placeholder in the empty text area, the status line and the switch all come from
`LabState`:

```rust
/// Shows the settings the lab task holds: what it applied, not what was typed.
pub fn show(&mut self, state: &LabState) {
    if self.shown == Some((state.limit, state.armed)) {
        return;
    }
    self.shown = Some((state.limit, state.armed));
    let limit = Temperature::from_centi(state.limit);
    let mut placeholder = heapless::String::<8>::new();
    let _ = write!(
        placeholder,
        "{}.{}",
        state.limit / 100,
        state.limit % 100 / 10
    );
    self.entry.set_placeholder_text(&placeholder);
    let mut text = heapless::String::<40>::new();
    let _ = write!(text, "Alarm above {limit}");
    self.status.text(&text);
    if state.armed {
        self.armed.add_state(ObjState::CHECKED);
    } else {
        self.armed.remove_state(ObjState::CHECKED);
    }
}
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
/// The simulated lab's seed; the alarm above 28 °C, armed.
const SEED: u32 = 17;
const LIMIT: i32 = 2800;
const ARMED: bool = true;

/// One minute of the lab each second, from 09:00 to 09:15.
const MINUTE: Duration = Duration::from_secs(1);
const MINUTES: u32 = 16;
/// The thermal sensor's frames, five a second.
const FRAME: Duration = Duration::from_millis(200);
```

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("ch17_dashboard: on the {}", esp_hal::chip!());

    let parts = ch16_lvgl::board_parts!(peripherals);
    let lvgl =
        ch16_lvgl::start(parts, peripherals.FROM_CPU_INTR2).expect("LVGL starts");

    // The hour before 09:00, for the chart; then the lab runs on its own.
    let mut bench = Bench::new(SEED, LIMIT, ARMED);
    let mut history = History::new();
    bench.backfill(&mut history);
    let initial = bench.state();
    spawner.spawn(lab(bench, READINGS.sender(), COMMANDS.receiver()).expect("one lab"));
    spawner.spawn(thermal().expect("one thermal task"));

    let dashboard = Dashboard::new(Links {
        readings: READINGS.receiver(),
        state: &STATE,
        thermal: &THERMAL,
        commands: COMMANDS.sender(),
        pool: &POOL,
        history,
        initial,
    });
    // Held while the UI runs: dropping it would remove LVGL's input device.
    let _pointer = lvgl.pointer;
    lvgl.ui.run(dashboard, RenderConfig::default()).await
}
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
ch17_dashboard: on the esp32s3
touch: GT911 (firmware 0x1060), 480 × 480, polled every 15 ms
lab: alarm 1 raised: 09:03 Supply current 458 mA
lab: acknowledge alarm 1
lab: alarm 1 cleared
lab: alarm 2 raised: 09:07 Temperature 29.2 °C
lab: limit 26.00 °C
lab: disarmed
lvgl: pool 19928 of 61864 bytes in use, at most 33948
ch17_dashboard: done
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
/// The dashboard's layout, from `ch17-lab-ui`: the five tabs along the bottom,
/// 96 pixels wide each, and on the pages above them (from y = 0) the alarm list's
/// first row, the settings' keypad and switch, and an empty stretch to swipe on.
struct Layout;

impl Layout {
    const TAB_Y: u16 = 452;
    const TAB_WIDTH: u16 = 96;
    const FIRST_ALARM: (u16, u16) = (200, 28);
    const SWITCH: (u16, u16) = (362, 31);
    const KEY_2: (u16, u16) = (148, 225);
    const KEY_6: (u16, u16) = (241, 278);
    const KEY_READY: (u16, u16) = (378, 278);
    const SWIPE: [(u16, u16); 2] = [(80, 140), (400, 140)];
}

/// The tabs, in the order of the tab bar.
#[derive(Clone, Copy, Debug)]
enum Tab {
    Overview,
    History,
    Thermal,
    Alarms,
    Settings,
}

impl Tab {
    const ALL: [Tab; 5] = [
        Tab::Overview,
        Tab::History,
        Tab::Thermal,
        Tab::Alarms,
        Tab::Settings,
    ];

    /// The middle of the tab's button.
    fn button(self) -> (u16, u16) {
        let index = self as u16;
        (
            Layout::TAB_WIDTH / 2 + Layout::TAB_WIDTH * index,
            Layout::TAB_Y,
        )
    }

    fn screen(self) -> String {
        format!("ch17-tab-{self:?}").to_lowercase()
    }
}
```

```rust
/// When each tab is shown, from the reset, and what the user does there: the
/// lab raises its first alarm at 09:03, about three seconds in.
fn dashboard_script() -> TouchScript {
    let tap = Duration::from_millis(100);
    let mut script = TouchScript::new();
    script
        .press(seconds(1.5), Tab::History.button(), tap)
        .press(seconds(3.0), Tab::Thermal.button(), tap)
        .press(seconds(4.5), Tab::Alarms.button(), tap)
        // The newest alarm is the first row: the current's, at 09:03.
        .press(seconds(5.0), Layout::FIRST_ALARM, tap)
        .press(seconds(9.0), Tab::Settings.button(), tap)
        // A new limit on the keypad, 26 °C, then the alarms disarmed.
        .press(seconds(9.6), Layout::KEY_2, tap)
        .press(seconds(10.0), Layout::KEY_6, tap)
        .press(seconds(10.4), Layout::KEY_READY, tap)
        .press(seconds(11.5), Layout::SWITCH, tap)
        // A swipe to the right turns back one page, to the alarms.
        .swipe(
            seconds(12.5),
            Layout::SWIPE[0],
            Layout::SWIPE[1],
            seconds(0.3),
        )
        .press(seconds(14.0), Tab::Overview.button(), tap);
    script
}

/// When each tab's screen is taken: just before the user leaves it, and on the
/// settings page just before the switch.
fn shown_until(tab: Tab) -> f64 {
    match tab {
        Tab::Overview => 1.4,
        Tab::History => 2.9,
        Tab::Thermal => 4.4,
        Tab::Alarms => 8.9,
        Tab::Settings => 11.4,
    }
}
```

The test runs the chip to just before each tap that leaves a tab and keeps the frame,
then runs to the end. It checks that the swipe turned back to the alarms tab, that the
commands reached the lab task in order, two pixels of the final overview, and the
golden file:

```rust
#[test]
fn the_dashboard_follows_the_lab_and_the_user() -> Result<(), SimError> {
    let chip = Chip::S3;
    let firmware = Firmware::build(chip, "ch17-lvgl", "ch17_dashboard")?;
    let mut sim = Sim::builder(&firmware)
        .board(Board::WaveshareLcd4b)
        .script(dashboard_script().text())
        .boot()?;
    // Each tab as the user saw it, before moving on.
    let mut tabs = Vec::new();
    for tab in Tab::ALL {
        sim.run_for(seconds(shown_until(tab)) - sim.now())?;
        tabs.push((tab, sim.frame()?));
    }
    // The swipe on the settings page turned back one page, to the alarms.
    sim.run_for(seconds(13.5) - sim.now())?;
    let swiped = sim.frame()?;
    assert_eq!(pixel(&swiped, underline(Tab::Alarms)), Some(BLUE));
    assert_ne!(pixel(&swiped, underline(Tab::Settings)), Some(BLUE));
    sim.run_until_console("ch17_dashboard: done", Duration::from_secs(20))?;

    // The user's commands reached the lab in the order they were made.
    let lines = sim.program_lines();
    let commands: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.strip_prefix("lab: "))
        .filter(|l| !l.starts_with("alarm"))
        .collect();
    assert_eq!(
        commands,
        ["acknowledge alarm 1", "limit 26.00 °C", "disarmed"]
    );

    // Back on the overview: the temperature's tile is red, for alarm 2, and the
    // humidity's is not; the badge on the alarms tab counts that one alarm.
    let frame = sim.frame()?;
    assert_eq!(pixel(&frame, Point::new(20, 200)), Some(ALARM_RED));
    assert_eq!(pixel(&frame, Point::new(20, 380)), Some(TILE));
    golden::check(
        &golden::firmware_file("ch17-lvgl", "ch17_dashboard", chip),
        &lines,
    )?;
    for (tab, frame) in &tabs {
        bless_screen(frame, &tab.screen(), chip)?;
    }
    Ok(())
}
```

With `SIM_BLESS=1` the test also writes the five tab screens above, so the book's images
come from the same run as its assertions.

## Iterating on the desktop

The desktop program is Chapter 16's, with the dashboard in the window and two threads
where the firmware has two tasks:

```rust
/// The firmware's lab task, as a thread: each minute the readings and the alarms'
/// changes; between minutes, the panel's commands, applied as they come.
fn lab(mut bench: Bench, readings: ReadingSender, commands: CommandReceiver) {
    let mut due = Instant::now() + MINUTE;
    loop {
        while let Ok(command) = commands.try_receive() {
            if bench.apply(command) {
                println!("lab: {command}");
                STATE.signal(bench.state());
            }
        }
        if Instant::now() >= due {
            due += MINUTE;
            let (sample, events) = bench.tick();
            for event in &events {
                println!("lab: {event}");
            }
            // The window may be held still while it is dragged: a missed
            // minute is a gap in the chart, not a stalled lab.
            let _ = readings.try_send(sample);
            if !events.is_empty() {
                STATE.signal(bench.state());
            }
        }
        thread::sleep(POLL);
    }
}

/// The thermal sensor: a new frame five times a second.
fn thermal() {
    let start = Instant::now();
    loop {
        let at_ms = u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX);
        THERMAL.signal(scene(at_ms));
        thread::sleep(FRAME);
    }
}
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
/// The C demo's colors: its first accent, the needle's two ends, the hub, the
/// minor ticks and the small print.
const ACCENT: u32 = 0x18_c8_ff;
const NORTH: u32 = 0xff_3b_30;
const SOUTH: u32 = 0x9a_a5_b1;
const HUB: u32 = 0xe5_e7_eb;
const MINOR: u32 = 0x4a_55_68;
const SMALL_PRINT: u32 = 0x8b_95_a1;
```

```rust
fn create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError> {
    let (w, h) = self.size;
    let black = Style::new(|s| {
        s.bg_color_hex(0).bg_opa(255);
    });
    screen
        .add_style(&black, Selector::DEFAULT)
        .remove_scrollable();

    let ring = Style::new(|s| {
        s.radius_circle().border_width(2).border_opa(255);
        s.border_color(color(ACCENT));
    });
    let level = plain(screen, &ring)?;
    level
        .size(2 * LEVEL_RADIUS, 2 * LEVEL_RADIUS)
        .align(Align::Center, 0, 0);
    let ball = Style::new(|s| {
        s.radius_circle().bg_opa(255).bg_color(color(ACCENT));
    });
    let bubble = plain(screen, &ball)?;
    bubble.size(2 * BUBBLE_RADIUS, 2 * BUBBLE_RADIUS);
    bubble.pos(w / 2 - BUBBLE_RADIUS, h / 2 - BUBBLE_RADIUS);

    // The ring of ticks: 73 over the full circle, every sixth a major one.
    let ticks = Style::new(|s| {
        s.arc_width(0);
    });
    let major = Style::new(|s| {
        s.length(18).line_width(4).line_color(color(ACCENT));
    });
    let minor = Style::new(|s| {
        s.length(8).line_width(2).line_color(color(MINOR));
    });
    let scale = Scale::new(screen)?;
    scale.remove_clickable();
    let diameter = w.min(h) - 24;
    scale.size(diameter, diameter).center();
    scale.set_mode(ScaleMode::RoundInner).set_range(0, 360);
    scale.set_angle_range(360).set_rotation(270);
    scale
        .set_total_tick_count(73)
        .set_major_tick_every(6)
        .set_label_show(false);
    scale.add_style(&ticks, Part::Main);
    scale.add_style(&major, Part::Indicator);
    scale.add_style(&minor, Part::Items);

    let needle = |hex| {
        Style::new(|s| {
            s.line_width(8).line_color(color(hex)).line_rounded(true);
        })
    };
    let (south_look, north_look) = (needle(SOUTH), needle(NORTH));
    let disc = Style::new(|s| {
        s.radius_circle().bg_opa(255).bg_color(color(HUB));
    });
    let (needles, hub) = if self.compass {
        let south = Line::new(&scale)?;
        south.add_style(&south_look, Selector::DEFAULT);
        let north = Line::new(&scale)?;
        north.add_style(&north_look, Selector::DEFAULT);
        let hub = plain(screen, &disc)?;
        hub.size(18, 18).center();
        (Some((north, south)), Some(hub))
    } else {
        (None, None)
    };

    let small = text(MONTSERRAT_20, NORTH);
    let north = self
        .compass
        .then(|| label(screen, &small, "N"))
        .transpose()?;
    // The heading above the level and the title below it, as far from the
    // center as the C demo puts them on its 456-pixel ring: 146 pixels.
    let offset = diameter * 146 / 456;
    let large = text(MONTSERRAT_32, 0xff_ff_ff);
    let heading = label(screen, &large, "---°")?;
    heading.align(Align::Center, 0, -offset);
    let accent = text(MONTSERRAT_20, ACCENT);
    let title = label(screen, &accent, "Lab Monitor")?;
    title.align(Align::Center, 0, offset);
    let print = text(MONTSERRAT_14, SMALL_PRINT);
    let uptime = label(screen, &print, "")?;
    uptime.align(Align::BottomMid, 0, -36);

    self.widgets = Some(Widgets {
        scale,
        needles,
        bubble,
        north,
        heading,
        uptime,
        _level: level,
        _hub: hub,
        _title: title,
    });
    // Each widget keeps the styles added to it: they need no owner here.
    Ok(())
}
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
/// The board's sensors, turned into the screen's frame: x to the right, y down
/// the screen, z into the case.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Attitude {
    /// The accelerometer, in g: at rest, the reaction to gravity.
    pub acceleration: [f32; 3],
    /// The magnetometer, in µT, if the board has one.
    pub field: Option<[f32; 3]>,
}

/// What the face shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Face {
    /// The compass: where the needle points, in whole degrees clockwise from
    /// the screen's right, and the heading of the screen's top edge.
    pub compass: Option<Compass>,
    /// The bubble's center, in pixels from the level's center.
    pub bubble: (i32, i32),
    /// How far the screen is turned from upright, in whole degrees.
    pub roll: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Compass {
    pub needle: i32,
    pub heading: i32,
    /// Where the "N" beyond the needle's tip goes, from the face's center.
    pub north: (i32, i32),
}
```

```rust
impl Face {
    pub fn new(attitude: &Attitude) -> Self {
        let [ax, ay, _] = attitude.acceleration;
        // The accelerometer reads the reaction to gravity: the bubble goes the
        // other way, as far as the ring lets it.
        let room = LEVEL_RADIUS - BUBBLE_RADIUS;
        let (mut bx, mut by) = (whole(-ax * 64.0), whole(-ay * 64.0));
        let r = libm::sqrtf(f32_from(bx * bx + by * by));
        if r > f32_from(room) {
            (bx, by) = (
                truncate(f32_from(bx * room) / r),
                truncate(f32_from(by * room) / r),
            );
        }
        let compass = attitude.field.map(|[x, y, _]| {
            let field = libm::atan2f(y, x);
            let reach = f32_from(NEEDLE_LENGTH + 22);
            Compass {
                needle: whole(field.to_degrees()).rem_euclid(360),
                heading: whole(270.0 - field.to_degrees()).rem_euclid(360),
                north: (
                    truncate(libm::cosf(field) * reach),
                    truncate(libm::sinf(field) * reach),
                ),
            }
        });
        Self {
            compass,
            bubble: (bx, by),
            roll: whole(libm::atan2f(-ax, -ay).to_degrees()),
        }
    }
}

/// The compass point of a heading: N, NE, E and so on.
pub fn cardinal(heading: i32) -> &'static str {
    const NAMES: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    let sector = (heading + 22).rem_euclid(360) / 45;
    usize::try_from(sector).map_or("N", |i| NAMES[i])
}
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
/// The address with its SA0 pin high, as the board wires it.
pub const ADDRESS: u8 = 0x6b;
const WHO_AM_I: u8 = 0x05;

mod register {
    pub const WHO_AM_I: u8 = 0x00;
    /// Serial interface: bit 6 makes multi-byte reads step through registers.
    pub const CTRL1: u8 = 0x02;
    /// Accelerometer: full scale in bits 6:4, output rate in bits 3:0.
    pub const CTRL2: u8 = 0x03;
    /// Which sensors run: bit 0 the accelerometer.
    pub const CTRL7: u8 = 0x08;
    /// X, Y and Z, low byte first.
    pub const AX_L: u8 = 0x35;
}

/// ±8 g, 250 samples a second.
const FULL_SCALE_8G: u8 = 0b010;
const RATE_250HZ: u8 = 0b0011;
```

```rust
/// Checks the chip's identity, then turns the accelerometer on at ±8 g.
pub async fn new(mut i2c: I2C) -> Result<Self, Error<I2C::Error>> {
    let mut found = [0];
    i2c.write_read(ADDRESS, &[register::WHO_AM_I], &mut found)
        .await?;
    if found[0] != WHO_AM_I {
        return Err(Error::WrongChip {
            expected: WHO_AM_I,
            found: found[0],
        });
    }
    i2c.write(ADDRESS, &[register::CTRL1, 1 << 6]).await?;
    let ctrl2 = FULL_SCALE_8G << 4 | RATE_250HZ;
    i2c.write(ADDRESS, &[register::CTRL2, ctrl2]).await?;
    i2c.write(ADDRESS, &[register::CTRL7, 1]).await?;
    Ok(Self {
        i2c,
        // 16384 counts a g at ±2 g, half as many at each wider range.
        lsb_per_g: f32::from(16384_u16 >> FULL_SCALE_8G),
    })
}
```

It returns Chapter 9's `Acceleration`, so the two boards' sensors meet in one type.
`Sensors` hides which board it is, with a field per sensor and a `cfg` per chip, the one
place in the program that knows. The QMI8658 sits a quarter turn round on its board,
its x up the screen and its y to the right, and `read` turns its axes into the screen's:

```rust
/// The accelerometer, and the magnetometer if the board has one.
pub struct Sensors {
    #[cfg(feature = "s31")]
    imu: Bmi270<Device>,
    #[cfg(feature = "s31")]
    compass: Bmm150<Device>,
    #[cfg(feature = "s3")]
    imu: Qmi8658<Device>,
}

impl Sensors {
    /// Starts the bus and the sensors on it.
    #[cfg(feature = "s31")]
    pub async fn new(parts: BusParts) -> Result<Self, SensorError> {
        let bus = bus(parts);
        let imu = Bmi270::new(I2cDevice::new(bus), bmi270::ADDRESS, &mut Delay).await?;
        let address = bmm150::MOSAICO_ADDRESSES[0];
        let compass = Bmm150::new(I2cDevice::new(bus), address, &mut Delay).await?;
        Ok(Self { imu, compass })
    }

    #[cfg(feature = "s3")]
    pub async fn new(parts: BusParts) -> Result<Self, SensorError> {
        let imu = Qmi8658::new(I2cDevice::new(bus(parts))).await?;
        Ok(Self { imu })
    }

    /// Reads the sensors once.
    #[cfg(feature = "s31")]
    pub async fn read(&mut self) -> Result<Attitude, SensorError> {
        let a = self.imu.acceleration().await?;
        let MagneticField { x, y, z } = self.compass.field().await?;
        Ok(Attitude {
            acceleration: [a.x, a.y, a.z],
            field: Some([x, y, z]),
        })
    }

    #[cfg(feature = "s3")]
    pub async fn read(&mut self) -> Result<Attitude, SensorError> {
        let a = self.imu.acceleration().await?;
        // The QMI8658's x runs up the screen and its y to the right.
        Ok(Attitude {
            acceleration: [a.y, -a.x, a.z],
            field: None,
        })
    }
}
```

### The program

The instrument takes no touch, so its glue is Chapter 16's without the touch task: the
panel's flush on an interrupt executor, and LVGL on the main task. A motion task reads
the sensors ten times a second, as the C demo does, and hands each reading to the face
through a `Signal`, since only the newest attitude matters:

```rust
/// Reads the sensors and hands each reading to the face, which takes the latest.
#[embassy_executor::task]
async fn motion(mut sensors: Sensors) {
    let mut ticker = Ticker::every(PERIOD);
    for reading in 1..=LINES * PER_LINE {
        ticker.next().await;
        let attitude = match sensors.read().await {
            Ok(attitude) => attitude,
            Err(error) => {
                println!("motion: {error}");
                continue;
            }
        };
        ATTITUDE.signal(attitude);
        if reading % PER_LINE == 0 {
            let face = Face::new(&attitude);
            let (x, y) = face.bubble;
            let second = reading / PER_LINE;
            match face.compass {
                Some(compass) => println!(
                    "{second} s: bubble ({x:+}, {y:+}), heading {}° {}",
                    compass.heading,
                    cardinal(compass.heading)
                ),
                None => {
                    println!("{second} s: bubble ({x:+}, {y:+}), roll {}°", face.roll)
                }
            }
        }
    }
    println!("ch17_round_instrument: done");
}
```

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 32 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("ch17_round_instrument: on the {}", esp_hal::chip!());

    let parts = ch17_lvgl::instrument_parts!(peripherals);
    let ui = ch17_lvgl::start(parts.display, peripherals.FROM_CPU_INTR2);
    let sensors = match Sensors::new(parts.bus).await {
        Ok(sensors) => sensors,
        Err(error) => panic!("the motion sensors: {error}"),
    };
    spawner.spawn(motion(sensors).expect("one motion task"));

    let size = (i32::from(SIZE.0), i32::from(SIZE.1));
    let instrument = Instrument::new(&ATTITUDE, size, COMPASS, CHIP);
    ui.run(instrument, RenderConfig::default()).await
}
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
ch17_round_instrument: on the esp32s31
1 s: bubble (+0, +50), heading 270° W
2 s: bubble (+0, +50), heading 270° W
3 s: bubble (+0, +50), heading 271° W
4 s: bubble (+26, +42), heading 288° W
5 s: bubble (+34, +35), heading 275° W
6 s: bubble (+37, +32), heading 279° W
7 s: bubble (+10, +48), heading 248° W
8 s: bubble (-45, +21), heading 191° S
ch17_round_instrument: done
```

On the S3, with the AMOLED 1.8 (`--board waveshare-amoled18-v2 --flash-mb 16
--psram-mb 8 --imu-motion 1`):

```text
ch17_round_instrument: on the esp32s3
1 s: bubble (+0, +50), roll 0°
2 s: bubble (+0, +50), roll 0°
3 s: bubble (+0, +50), roll 0°
4 s: bubble (+26, +42), roll 31°
5 s: bubble (+34, +35), roll 44°
6 s: bubble (+37, +32), roll 49°
7 s: bubble (+10, +48), roll 12°
8 s: bubble (-45, +21), roll -65°
ch17_round_instrument: done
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
/// One of the demo programs esp32sim's repository ships for its browser page, such
/// as `s31-mosaico-demo`: its bootloader, partition table and application, from
/// `web/wasm/fw/public` in the checkout Cargo made of the revision the book pins,
/// merged into one image as `tools/fw.py image` merges the book's own.
pub fn esp32sim_demo(chip: Chip, name: &str) -> Result<Self, SimError> {
    let public = paths::esp32sim_dir()?
        .join("web")
        .join("wasm")
        .join("fw")
        .join("public");
    let parts = [
        (chip.bootloader_offset(), format!("{name}-bootloader.bin")),
        (PARTITION_TABLE, format!("{name}-ptable.bin")),
        (APPLICATION, format!("{name}.bin")),
    ];
    let mut image = Vec::new();
    for (offset, file) in parts {
        let path = public.join(file);
        if image.len() > offset {
            return Err(SimError::Setup(format!(
                "{}: the part before it runs past {offset:#x}",
                path.display()
            )));
        }
        let bytes = fs::read(&path).map_err(SimError::io(&path))?;
        // Erased flash between the parts, as on a chip.
        image.resize(offset, 0xff);
        image.extend_from_slice(&bytes);
    }
    let images = paths::target_dir(chip).join("images");
    fs::create_dir_all(&images).map_err(SimError::io(&images))?;
    let path = images.join(format!("{name}.bin"));
    fs::write(&path, image).map_err(SimError::io(&path))?;
    Ok(Firmware {
        chip,
        name: name.to_owned(),
        image: path,
        elf: None,
    })
}
```

The test boots both on `mosaico` with the motion script, runs each for 2.5 seconds,
while the board is still at rest, and counts the pixels that differ in bands of rows,
from the top of the panel to the bottom:

```rust
/// The parts of the Mosaico's face, as bands of rows of the 480 × 480 panel,
/// top to bottom: the ring's ticks run through all of them.
const REGIONS: [(&str, std::ops::Range<usize>); 7] = [
    ("ring, top", 0..74),
    ("heading", 74..116),
    ("level and needle", 116..356),
    ("title", 356..392),
    ("hint", 392..420),
    ("uptime", 420..456),
    ("ring, bottom", 456..480),
];

/// How many pixels differ between two frames of the same size, in each region.
fn differences(a: &Frame, b: &Frame) -> Vec<(&'static str, usize)> {
    REGIONS
        .iter()
        .map(|(name, rows)| {
            let differ = a
                .rows()
                .zip(b.rows())
                .skip(rows.start)
                .take(rows.len())
                .map(|(a, b)| a.iter().zip(b).filter(|(p, q)| p != q).count())
                .sum();
            (*name, differ)
        })
        .collect()
}
```

```rust
#[test]
fn the_instrument_draws_the_c_demos_face() -> Result<(), SimError> {
    let chip = Chip::S31;
    let at_rest = seconds(2.5);
    let mut frames = Vec::new();
    for (screen, firmware) in [
        (
            "ch17-face-c",
            Firmware::esp32sim_demo(chip, "s31-mosaico-demo")?,
        ),
        (
            "ch17-face-rust",
            Firmware::build(chip, "ch17-lvgl", "ch17_round_instrument")?,
        ),
    ] {
        let mut sim = Sim::builder(&firmware)
            .board(Board::Mosaico)
            .imu_motion(1)
            .boot()?;
        sim.run_for(at_rest)?;
        let frame = sim.frame()?;
        bless_screen(&frame, screen, chip)?;
        frames.push(frame);
    }
    let lines: Vec<String> = differences(&frames[0], &frames[1])
        .into_iter()
        .map(|(region, count)| format!("{region}: {count} pixels differ"))
        .collect();
    for line in &lines {
        println!("{line}");
    }
    golden::check(
        &golden::firmware_file("ch17-lvgl", "ch17_face_vs_c_demo", chip),
        &lines,
    )
}
```

The result is a golden file:

```text
ring, top: 0 pixels differ
heading: 0 pixels differ
level and needle: 0 pixels differ
title: 977 pixels differ
hint: 1165 pixels differ
uptime: 0 pixels differ
ring, bottom: 0 pixels differ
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
