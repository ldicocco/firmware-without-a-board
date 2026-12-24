# Chapter 25 · Capstone: The Lab Monitor on Two Chips

Twenty-four chapters built the Lab Monitor in pieces, each in a program of its own: a
sensor pipeline here, a dashboard there, a network task, a settings store, a watchdog,
an updater, a board for the emulator to run them on. This chapter puts the pieces into
one firmware and builds that firmware twice: for an ESP32-S3 on Waveshare's 4-inch
square touch panel, and for an ESP32-S31 on Espressif's ESP-Mosaico with its round
AMOLED. At the hardware level the two boards share almost nothing. Different CPU
architectures, different toolchains, a parallel RGB panel against a quad-SPI one, an
audio codec on one and not the other, Bluetooth on one and not the other.

They share almost everything else, and that is the point of the chapter. Since Chapter 6
the book's programs have kept their logic in `no_std` crates tested on the host and
their hardware in a thin layer at the edge. In the capstone that habit pays off: the
logic is the Lab Monitor itself, the same code on both chips, and each board gets a
board-support crate that maps the product onto its pins, panel and peripherals. One
Cargo feature picks the board. The differences are real, and the chapter collects them
in one place at the end, as a review of what a HAL can hide and what it cannot.

Putting the pieces together also finds what no single chapter could. Two of the
book's earlier designs did not survive the combination: the task map of Chapter 22,
which put the panel on the second core, and the main stack the earlier programs left
to the linker. Each section says what changed and why, with the run that showed it.
You will build, test and run the whole product without a board: host tests for the
logic, and emulated tests on each chip, on the board model of Chapter 24, for the
firmware.

**In this chapter you will learn:**

- how to structure a firmware product as logic, UI, drivers and board-support crates,
  and select the board at build time with one Cargo feature, without scattered `cfg`s
- how the Lab Monitor's tasks are mapped onto executors and priorities, and why it
  uses one core
- how to lay out flash and memory for a product with a UI, a network and updates
- how to add Chapter 19's configuration page as a second way to the same settings,
  and how to measure what it costs the S3's main stack
- how to close the power-cut window of an OTA activation with a marker of your own,
  and how to test it at every moment that matters
- how to test the whole firmware on the host and in the emulator, on both chips
- what the two chips needed differently, and why

## What runs where

Every run in this chapter is emulated, in esp32sim 0.5.0, on the lab board of Chapter
24: `waveshare-lcd4b` for the ESP32-S3, `mosaico` for the ESP32-S31, each with the
sensor board on its I²C bus. The one exception is the run on the plain carriers near the
end, which shows the product without its sensor board. The "Run on a board" note at the
end adds what a real S3 board showed.

| Program | ESP32-S3 | ESP32-S31 | What it is |
| --- | --- | --- | --- |
| `lab_monitor` | yes | yes | the product, version 1.0.0 |
| `lab_monitor_v2` | yes | yes | version 1.1.0, which the update tests serve |
| `lab_monitor_broken` | yes | yes | version 1.1.1, whose self-test panics |
| `lab_monitor_faults` | yes | no | the product with a fault planted per boot (Chapter 23's watchdog test) |
| `lab_monitor_ble` | built | no | the product with Chapter 20's Bluetooth LE service |

The code is in six crates in `code/firmware/`, and the tests in three files of
`code/host/firmware-tests/tests/`: `ch25_lab_monitor.rs` (the product starting, a day in
the lab, and the configuration page), `ch25_updates.rs` (updates, rollback and the power
cut) and `ch25_recovery.rs` (the watchdog, on the S3). `lab-board` gained the parts the
S3 product adds to its carrier; the harness gained nothing, and `tools/fw.py` and
`tools/run_examples.py` gained two small things, which come up where they matter.

## The crates

| Crate | Chip | What it holds |
| --- | --- | --- |
| `lab-core` | none (`no_std`, host-tested) | what a board has, the alarms and settings behind the lab task, the status color, the chime for an alarm, the bench's tilt, the update marker and the boot decision |
| `lab-drivers` | none (`embedded-hal-async`) | the sensor board of Chapter 24, the ES8311 codec, the MPU-6500 accelerometer |
| `lab-ui` | both (oxivgl) | the view: Chapter 17's dashboard or a round face, the status ring around it, the tilt line |
| `bsp-lcd4b` | ESP32-S3 | the Waveshare board: RGB panel, GT911 touch, I²C bus, speaker, LED ring, tilt sensor |
| `bsp-mosaico` | ESP32-S31 | the Mosaico: CO5300 panel, CST9220 touch, I²C bus |
| `lab-monitor` | both | the tasks, the flash, the network and the configuration page, the updater, and the five programs |

`lab-core` is the crate the rest stand on. It holds nothing new that an earlier
chapter could have tested better, so it reuses their logic crates and adds what only
the product needs. The first thing it adds is a description of a board as data, so
that the rest of the firmware can read what the board has instead of asking which chip
it was built for:

```rust
/// The panel's outline: the dashboard needs corners, the round face does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Square,
    Round,
}

/// A chain of WS2812 LEDs on one pin (Chapter 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusLeds {
    pub pin: u8,
    pub count: usize,
}

/// What the product adds to a carrier besides Chapter 24's sensor board, or
/// takes from the carrier for itself. A board without one leaves it `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extras {
    /// The codec that plays the alarm's tone, on the carrier's bus.
    pub tone: Option<Device>,
    /// The status ring, beside the panel's own.
    pub leds: Option<StatusLeds>,
    /// The accelerometer that says whether the bench is level.
    pub tilt: Option<Device>,
}

/// One board's capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardInfo {
    /// The board's name, as esp32sim's `--board` knows it.
    pub name: &'static str,
    /// The chip, as esp-hal names it.
    pub chip: &'static str,
    pub shape: Shape,
    /// Whether the firmware may offer Bluetooth LE on this chip.
    pub ble: bool,
    /// Where the sensor board plugs in (Chapter 24's wiring).
    pub carrier: Carrier,
    pub extras: Extras,
}
```

`Extras` is what the product adds to a carrier besides the sensor board. The S3's
product has three, all on the Waveshare board:

```rust
/// The ES8311 the Waveshare board has beside its speaker.
pub const CODEC: Device = Device {
    name: "es8311",
    address: 0x18,
};

/// Twelve WS2812s on GPIO 15, which the Waveshare board's panel, touch,
/// codecs and backlight leave free.
pub const RING: StatusLeds = StatusLeds { pin: 15, count: 12 };

/// An MPU-6500 with its AD0 pin high: 0x68 is the AMG8833's.
pub const TILT: Device = Device {
    name: "mpu6500",
    address: 0x69,
};

impl Extras {
    /// Nothing beyond the sensor board.
    pub const NONE: Self = Self {
        tone: None,
        leds: None,
        tilt: None,
    };

    /// The S3's product: the codec's tone, the ring and the tilt sensor.
    pub const LCD4B: Self = Self {
        tone: Some(CODEC),
        leds: Some(RING),
        tilt: Some(TILT),
    };

    /// The parts the product adds to the carrier's bus: the tilt sensor; the
    /// codec is the carrier's own.
    pub fn on_bus(&self) -> impl Iterator<Item = Device> {
        self.tilt.into_iter()
    }
}
```

The ring's pin and the tilt sensor's address are data in `lab-core`, which also
re-exports Chapter 24's wiring, and `lab-board` reads them from there. So does the
firmware, for the codec's and the tilt sensor's addresses and the ring's length:
Chapter 24's rule holds, and the board model and the firmware cannot disagree about
them, because there is only one place that says them. The ring's pin is the one number
written twice. esp-hal names a pin by its type, for the reason Chapter 24 gave, so
`bsp-lcd4b` takes `GPIO15` in its `Parts`, and nothing checks it against `RING.pin`.

`lab-drivers` has the drivers the product needs beyond Chapter 9's: Chapter 24's
sensor board (moved here from the chapter's program), the ES8311 codec that the
Waveshare board has beside its speaker, and an MPU-6500 accelerometer for the tilt.
They are generic over `embedded-hal-async`'s `I2c`, so the host tests run them against
fakes. `lab-ui` has the view, which the next section shows with the board-support
crates, and `lab-monitor` has everything that runs: the tasks, the network, the flash
and the updater.

## One feature, two boards

The firmware crate depends on both board-support crates, each optional, and each of
its two features picks one and sets the chip of every crate that has one:

```toml
# The board: exactly one. Each feature picks its board-support crate and sets
# the chip of every crate that has one.
[features]
s3 = [
    "dep:bsp-lcd4b",
    "bsp-lcd4b/s3",
    "esp-hal/esp32s3",
    "esp-rtos/esp32s3",
    "esp-bootloader-esp-idf/esp32s3",
    "esp-println/esp32s3",
    "esp-backtrace/esp32s3",
    "esp-alloc/esp32s3",
    "esp-radio/esp32s3",
    "ch18-wifi/s3",
    "ch21-storage/s3",
    "ch23-robust/s3",
]
s31 = [
    "dep:bsp-mosaico",
    "bsp-mosaico/s31",
    "esp-hal/esp32s31",
    "esp-rtos/esp32s31",
    "esp-bootloader-esp-idf/esp32s31",
    "esp-println/esp32s31",
    "esp-backtrace/esp32s31",
    "esp-alloc/esp32s31",
    "esp-radio/esp32s31",
    "ch18-wifi/s31",
    "ch21-storage/s31",
    "ch23-robust/s31",
]
# Bluetooth LE beside Wi-Fi, which needs esp-radio's coexistence, on the S3
# only (esp32sim has no S31 Bluetooth model, and the book's S31 programs do not
# use esp-radio's): its RAM comes out of the board's draw buffers.
ble = [
    "bsp-lcd4b?/ble",
    "esp-radio/ble",
    "esp-radio/coex",
    "esp-radio/unstable",
    "dep:bt-hci",
    "dep:ch20-ble-logic",
]
```

`lib.rs` refuses no board, two boards, and Bluetooth without the S3, with
`compile_error!`, as every crate since Trial T1 has. Then it gives the chosen crate
one name:

```rust
#[cfg(feature = "s3")]
pub use bsp_lcd4b as bsp;
#[cfg(feature = "s31")]
pub use bsp_mosaico as bsp;
```

From here on, nothing in `lab-monitor` names a board. It names `bsp`, and each
board-support crate offers the same items under the same names:

- `BOARD`, the board's `BoardInfo`, and `SIZE`, the panel in pixels;
- `RECLAIMED_HEAP` and `DRAM_HEAP`, how much internal RAM the heap may take, and
  where (the section on memory explains why the board decides);
- `Parts`, the peripherals the board's task takes, and `board_parts!`, a macro that
  moves them out of esp-hal's `Peripherals`;
- `start`, which runs the board's task and returns LVGL, ready for the view.

This is a contract by names rather than a trait. A trait would need an associated type
for `Parts`, which differs completely between the boards, and a `start` that takes it,
and nothing would ever call the trait generically: the firmware is built for one board
at a time. Names are what the compiler checks either way. If `bsp-mosaico` forgets
`DRAM_HEAP`, the S31 build fails on the line that uses it.

`start` takes the links between the board's task and the rest, which `lab-ui` defines
because every type in them is a channel or signal of the views or of `lab-core`:

```rust
/// What a board's task sends the rest of the firmware, and what it takes.
/// Both boards take the same links; a board without a speaker, a ring or a
/// tilt sensor leaves those links alone.
pub struct BoardLinks {
    /// One sample a second, to the lab task.
    pub samples: &'static SampleChannel,
    /// Which sensors answered, once.
    pub present: &'static PresentSignal,
    /// Each AMG8833 frame, to the dashboard's thermal tab.
    pub thermal: &'static ThermalSignal,
    /// The bench's tilt, to the panel.
    pub tilt: &'static TiltSignal,
    /// Each alarm raised or cleared, from the lab task, for the speaker.
    pub cues: &'static CueChannel,
    /// The status ring's color, from the lab task, for the LEDs.
    pub ring: &'static RingSignal,
    /// False in safe mode (Chapter 23): the sensors stay off.
    pub sense: bool,
}
```

The Mosaico's crate takes the same links and leaves the cues, the ring and the tilt
alone. The view reads `BoardInfo` too: the square panel gets Chapter 17's dashboard,
the round one a face of its own, and the tilt line appears only on a board with a tilt
sensor:

```rust
/// The square panel's dashboard or the round panel's face. Each is a few
/// KiB of labels and charts, made once, so each lives on the heap.
enum Face {
    Square(Box<Dashboard>),
    Round(Box<RoundFace>),
}

/// What the view takes besides the face's links: the device's status for the
/// ring, the bench's tilt, and the display's heartbeat.
pub struct Feeds {
    pub status: &'static StatusSignal,
    pub tilt: &'static TiltSignal,
    /// Called on every update: the display's heartbeat for the supervisor
    /// (Chapter 23), which then knows the UI is still drawing.
    pub beat: fn(),
}

pub struct LabView {
    face: Face,
    shape: Shape,
    size: (i32, i32),
    feeds: Feeds,
    /// Whether the board has a tilt sensor, so a line for it.
    tilts: bool,
    ring: Option<StatusRing>,
    tilt: Option<TiltLine>,
}

impl LabView {
    pub fn new(
        board: &BoardInfo,
        size: (i32, i32),
        links: Links,
        feeds: Feeds,
    ) -> Self {
        let face = match board.shape {
            Shape::Square => Face::Square(Box::new(Dashboard::new(links))),
            Shape::Round => Face::Round(Box::new(RoundFace::new(links, board.name))),
        };
        Self {
            face,
            shape: board.shape,
            size,
            feeds,
            tilts: board.extras.tilt.is_some(),
            ring: None,
            tilt: None,
        }
    }
}
```

There is no board or chip `cfg` in `lab-core` or `lab-ui`. A board that lacks something
says so in its data, and the code that would use it does nothing.

## Tasks, executors and one core

Chapter 22 planned the product's task map with the panel on the second core. The
capstone runs everything on core 0:

| Executor | Priority | Tasks |
| --- | --- | --- |
| interrupt executor (`FROM_CPU_INTR2`) | 2 | the board: LVGL's flushes, touch, sensors, speaker, LED ring |
| thread mode | 1 | LVGL and the view; the lab task, the keeper, Wi-Fi, MQTT, the configuration page's two servers, the updater, the supervisor |
| esp-radio's own threads | | Wi-Fi's driver and supplicant |

```rust
// The board's task on an interrupt executor; LVGL and the view on this
// one, for good.
let board = BoardLinks {
    samples: &SAMPLES,
    present: &PRESENT,
    thermal: &THERMAL,
    tilt: &TILT,
    cues: &CUES,
    ring: &RING,
    sense: !safe,
};
let parts = bsp::board_parts!(peripherals);
let lvgl = match bsp::start(parts, peripherals.FROM_CPU_INTR2, board) {
    Ok(lvgl) => lvgl,
    Err(error) => {
        println!("lvgl: {error:?}");
        return;
    }
};
let face = Links {
    readings: READINGS.receiver(),
    state: &STATE,
    thermal: &THERMAL,
    commands: COMMANDS.sender(),
    pool: &POOL,
    history: History::new(),
    initial,
};
let feeds = Feeds {
    status: &STATUS,
    tilt: &TILT,
    beat: display_beat,
};
let view = LabView::new(&bsp::BOARD, bsp::SIZE, face, feeds);
// Held while the view runs: LVGL forgets a pointer device once it is
// dropped, and the panel would no longer take touches.
let _pointer = lvgl.pointer;
lvgl.ui.run(view, RenderConfig::default()).await
```

The board's task runs on an interrupt executor at priority 2, so a strip LVGL has
drawn reaches the panel, and a sample reaches the lab task, even while the thread-mode
executor is busy. LVGL runs on the main task, as in Chapter 17, and the rest of the
firmware shares that executor.

Inside the board's task, the touch controller, the sensor board, the tilt sensor and
the codec share I2C0. Chapter 15 left open whether such parts would bring their
requests to the touch task or share the bus behind a mutex. The product takes the
mutex: each part has a driver of its own that wants a bus to call, so each gets
embassy-embedded-hal's `I2cDevice` over one embassy-sync `Mutex`, and since every one
of them runs in the board's one task, they take turns without waiting on another
executor.

The two-core plan failed twice, once on each chip. On the S31, the first build put
LVGL and the view on core 1. The emulated chip never drew a frame: the CO5300 received
no `RAMWR` at all, and both cores spun inside esp-rtos, core 0 in
`SoftwareInterrupt<1>::raise` and core 1 in its software-interrupt handler, each
waiting on the other. Chapter 22's programs ran on both cores of the emulated S31, but
none of them combined esp-radio's scheduler with an executor on the second core. On
the S3, the second core needed a stack of its own in internal RAM, and the S3's main
RAM was already full: with LVGL's 64 KiB pool, esp-radio's statics and the product's
buffers, the link failed with "cannot move location counter backwards" until the
core-1 stack went.

One core is enough. The Lab Monitor samples once a second and redraws a few labels
at a time; its heaviest work, a full redraw of the 480 × 480 panel, takes about 25 ms
of the S3's emulated time. The S31's hang is a question this chapter leaves open: an
ESP-Mosaico would tell whether esp32sim or esp-rtos is at fault (Chapter 26). On the
S3, the second core waits for RAM, not for a fix (Exercise 5).

### The supervisor's start

Chapter 23's supervisor watches two tasks here: the lab task, which takes the sensors'
samples, and the display, which beats from the view's every update. The network task
is not watched, because its waits take seconds on purpose; a panic there still
restarts the chip and leaves a record.

The first run on the S3 restarted every second and a half, then fell into safe mode:

```text
supervisor: the display task has been silent for 515 ms (its limit is 500 ms); the watchdog is no longer fed
start: 19 after a Watchdog reset: the display task stopped reporting 1166 ms into boot 18
start: 18 crashes in a row: safe mode, sensors off, waiting for an update
```

The display was not stuck. Heartbeats printed from the view and the lab task showed
both falling silent at the same moment, 651 ms after boot, and esp32sim's `--profile`
found the core inside `SHA1Transform`: WPA2's key derivation, 4,096 rounds of
HMAC-SHA1 over the passphrase, which esp-radio's supplicant runs in a thread of higher
priority than the executor. On the emulated S3 that holds the only core for 515 ms,
all of it in software (the SHA blocks in the emulator's `[emu] crypto:` line are the
bootloader's check of the image, not this); what it takes on a real S3 is one of
Chapter 26's checks for a board. So the supervisor starts once the start-up is over:

```rust
/// Starts the supervisor once the start-up is over: the panel has drawn,
/// so the display has a heartbeat to give, and the first join has ended,
/// whose WPA2 key derivation holds the only core for half a second on the S3.
/// A panel that never draws leaves the lab task watched alone.
#[embassy_executor::task]
async fn guard(spawner: Spawner, rwdt: Rwdt, safe: bool) {
    let up = with_timeout(START_UP, DISPLAY_UP.wait()).await;
    let mut link = LINK.receiver().expect("a free receiver");
    let _ = with_timeout(START_UP, link.get_and(|state| state.is_online())).await;
    let watched: &'static [Task] = match (safe, up) {
        (false, Ok(())) => &WATCHED,
        (true, Ok(())) => &SAFE,
        (false, Err(_)) => &WATCHED[..1],
        (true, Err(_)) => &[],
    };
    spawner.spawn(watchdog::supervise(rwdt, watched).expect("one supervisor"));
    let plural = if watched.len() == 1 { "" } else { "s" };
    println!("supervisor: watching {} task{plural}", watched.len());
}

/// A boot that lasts a minute forgives the crashes before it.
#[embassy_executor::task]
async fn stable(boot: ch23_robust_logic::Memory) {
    Timer::after(Duration::from_millis(ch23_robust_logic::boot::STABLE_MS)).await;
    let mut memory = kept::read().unwrap_or(boot);
    memory.stable();
    kept::write(&memory);
    println!("start: stable for a minute; the crash count starts again");
}
```

A join after the router comes back may run the same derivation. The day in the lab below
includes such a join, and it did not trip the supervisor; why it did not, this chapter
leaves open, and Chapter 26 lists the rejoin among what to time on a board. A product
that joins often could store the derived key and skip the derivation: esp-radio's
`Password` takes up to 64 bytes, which is room for the key written as 64 hexadecimal
digits (Exercise 2).

The same reasoning found a second stall, in the updater. Checking a downloaded image
reads the whole slot back and hashes it, nearly 1.4 MiB, and the first version did it in
one synchronous loop that held the core for 598 ms. Now it yields after each sector.

### Memory

| | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| Heap in RAM the bootloader used | 64 KiB | 64 KiB |
| Heap in main RAM | none | 16 KiB |
| Main stack (what main RAM leaves) | 26.3 KiB (35.6 without the configuration page) | 141.9 KiB (151.2 without it) |
| LVGL's pool (static) | 64 KiB | 64 KiB |
| Framebuffer | 450 KiB in PSRAM | none (the CO5300 keeps the picture) |
| LVGL's draw buffers (static) | 2 × 37.5 KiB (2 × 18.75 KiB with BLE) | 2 × 37.5 KiB |
| Application image | 1.38 MiB | 1.42 MiB |

The heap is set by the board, because the two chips need it in different places:

```rust
/// The heap in internal RAM, in bytes: all of the RAM the second-stage
/// bootloader used (64 KiB of its 64.02), and none of the main RAM, which
/// LVGL's pool and the main stack need. The main stack is what the main RAM
/// leaves over, and LVGL draws on it: with 16 KiB of heap there, 19 KiB of
/// stack was too little, and the overflow wrote into Wi-Fi's state below.
pub const RECLAIMED_HEAP: usize = 64 * 1024;
pub const DRAM_HEAP: usize = 0;
```

That comment records the hardest bug of the chapter. With the S31's arrangement on
both chips (64 KiB in the bootloader's RAM, 16 KiB in main RAM), the S3 crashed in the
day-in-the-lab test, 662 ms after power-on, deep inside esp-radio (the book was on
esp-hal 1.2.3 then, as the path shows):

```text
panicked at .../esp-hal-1.2.3/src/exception_handler/mod.rs:10:5:
Exception occurred on ProCpu 'LoadProhibited'
```

The backtrace, through `xtensa-esp32s3-elf-addr2line`, ended in `wpa_set_bss` and
`pmksa_cache_get`: the supplicant reading a pointer from its own state that was not a
pointer. The same image ran cleanly on the command line, and in the test that only
started the product. `nm -n` on the ELF showed why it could depend on the run: the
supplicant's state, `gWpaSm` and `g_wpa_supp`, sits at the very end of `.bss`, and the
main stack starts right below it, at `_stack_end` (0x3fcd6d00). The main stack is not
a fixed size on the S3: it is what is left of main RAM after the statics, 19 KiB here.
LVGL draws on it. esp32sim's `--watch 0x3fcd7500` stopped at the first frame, 0.49 s
after boot, with the stack within 2 KiB of its end on the plain board; on the lab
board, with five sensors' readings on the dashboard, it went past the end and wrote
over Wi-Fi's state.

Moving the S3's whole heap into the RAM the bootloader leaves gave the stack the 16 KiB
the heap had held. Before the move, a start-up with Wi-Fi, MQTT and LVGL left at least
32.5 KiB of the 80 KiB heap free, so it used at most 47.5 KiB. The heap takes the 64 KiB
of that RAM that esp-bootloader-esp-idf leaves (it keeps the top 8 KiB for the second
core's start-up), about 16.5 KiB more than it needs, which is room enough. On the S31
nothing changed: its main RAM is larger, and leaves 141.9 KiB of stack, the
configuration page included.

The Bluetooth LE build needs about 38 KiB more of the same RAM, for esp-radio's
controller, its coexistence with Wi-Fi and Chapter 20's host, and at first it did not
link ("cannot move location counter backwards"). Its `ble` feature turns on
`bsp-lcd4b`'s, which halves LVGL's two draw buffers to 20 rows each, 37.5 KiB in all;
that left the build 34.9 KiB of stack, a little less than the product's 35.6 KiB. The
configuration page, later in the chapter, takes about 9.3 KiB from each, which leaves
25.6 KiB and 26.3 KiB. Whether the Bluetooth LE build's heap is enough with both radios
running is for a board to show, since the emulator cannot start the controller.

> [!NOTE]
> **Emulator:** esp-hal guards the main stack by default: it writes a guard word 60
> bytes above the stack's end (`__stack_chk_guard`, at 0x3fcd6d3c in the image that
> crashed) and sets one of the Xtensa core's data watchpoints on it, so that on silicon
> the first write there stops the firmware with a debug exception. esp32sim keeps the
> watchpoint registers, `DBREAKA` and `DBREAKC`, but never checks a load or store
> against them, so the emulated S3 ran on past the guard. What esp32sim did give is
> repeatability: the same image on the same board crashed at the same instruction every
> time, which is what made `nm` and `--watch` useful.

## The flash

Both boards have 16 MiB of flash. The partition table gives each application slot
3 MiB, room for the 1.4 MiB the product takes and for it to grow, and adds one sector
for the update marker:

```text
# The Lab Monitor's flash (Chapter 25), for the 16 MiB both boards have: two
# application slots of 3 MiB, since LVGL, Wi-Fi and the rest take about 1.4 MiB
# (Chapter 23's 1.875 MiB slots leave too little room to grow); Chapter 21's
# settings and log; and one sector for the update marker, which the updater
# writes before it selects a slot. The last 9.9 MiB are free.
# Name,     Type, SubType,   Offset,    Size
nvs,        data, nvs,       0x9000,    0x4000
otadata,    data, ota,       0xd000,    0x2000
phy_init,   data, phy,       0xf000,    0x1000
ota_0,      app,  ota_0,     0x10000,   0x300000
ota_1,      app,  ota_1,     0x310000,  0x300000
settings,   data, undefined, 0x610000,  0x4000
log,        data, undefined, 0x614000,  0xC000
marker,     data, undefined, 0x620000,  0x1000
```

espflash 4.7.0 writes merged images for a 4 MiB flash unless told otherwise, and this
table ends at 6.1 MiB. `tools/fw.py` reads the crate's `partitions.csv` and passes
`--flash-size` with the next power of two at or above its end, here 8 MiB; Chapter 23's
table fits in 4 MiB, so its images are unchanged. `run_examples.py` does the same.

## What the firmware does

### The lab task

The board's task samples the sensor board once a second and sends each `Sample` to the
lab task, which runs it through the alarms of Chapter 17 with the limits of Chapter
21's settings, in a `Monitor` from `lab-core`:

```rust
fn observe(&mut self, sample: &lab_core::Sample) {
    let minute = self.monitor.minute();
    let (readings, events) = self.monitor.observe(sample);
    // A full channel drops the reading: the panel is behind.
    let _ = READINGS.try_send(readings);
    LIVE.immediate_publisher().publish_immediate(readings);
    #[cfg(feature = "ble")]
    crate::ble::feed(&readings);
    for event in &events {
        println!("lab: {event}");
        if let Some(logged) = logged(event) {
            keep(Keep::Event(logged));
        }
        if self.tone {
            let _ = CUES.try_send(Cue::from(event));
        }
    }
    if !events.is_empty() {
        self.publish_state();
    }
    self.since_report += 1;
    if self.since_report >= self.monitor.settings().report_period_s {
        self.since_report = 0;
        println!("lab: {}", sample.line(minute));
        let _ = REPORTS.try_send(readings);
    }
    watchdog::beat(Task::Sensors);
}
```

The lab task writes nothing to the flash itself. It hands each alarm and each change
of settings to the keeper, which waits for the flash while an update holds it, so the
lab task never does:

```rust
/// Writes the log and the settings, one at a time, as the lab task hands
/// them over. The flash may be busy for seconds with an update; this task
/// waits for it, so that the lab task does not.
#[embassy_executor::task]
pub async fn keeper(flash: &'static Shared, boot: u32) {
    loop {
        let what = KEEP.receive().await;
        let mut flash = flash.lock().await;
        let event = match &what {
            Keep::Event(event) => *event,
            Keep::Settings(settings) => match flash.save_settings(settings).await {
                Ok(()) => Logged::SettingsSaved,
                Err(error) => {
                    println!("keeper: settings: {error}");
                    continue;
                }
            },
        };
        let stamped = Stamped {
            boot,
            uptime_ms: kept::uptime_ms(),
            event,
        };
        if let Err(error) = flash.append(&stamped).await {
            println!("keeper: log: {error}");
        }
    }
}
```

Commands come from the panel and from MQTT through one channel, and a new limit goes
through the settings' own check, so the network cannot set what the flash would refuse
to keep (`Monitor::apply` in `lab-core`, tested on the host).

### The status ring

Chapter 12 drove a ring of LEDs. The product shows the device's state in one color:

```rust
/// What the tasks report about the device: the lab task its alarms, the
/// network task the link, the updater a trial, the boot safe mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Alarms that are raised and nobody has acknowledged.
    pub unacknowledged: usize,
    /// An alarm still raised, acknowledged or not.
    pub raised: bool,
    pub online: bool,
    /// The firmware is an update on trial, not yet confirmed.
    pub on_trial: bool,
    /// Three crashes in a row (Chapter 23): the sensors are off.
    pub safe_mode: bool,
}

/// The ring's colors, the most urgent first: one color, one meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ring {
    /// An alarm nobody has seen: red.
    Alarm,
    /// Safe mode: magenta.
    Safe,
    /// An alarm seen but still raised: orange.
    Raised,
    /// No network: blue.
    Offline,
    /// An update on trial: cyan.
    Trial,
    /// All is well: green.
    Calm,
}

impl Status {
    /// The color that says the most urgent thing about the device.
    pub fn ring(&self) -> Ring {
        if self.unacknowledged > 0 {
            Ring::Alarm
        } else if self.safe_mode {
            Ring::Safe
        } else if self.raised {
            Ring::Raised
        } else if !self.online {
            Ring::Offline
        } else if self.on_trial {
            Ring::Trial
        } else {
            Ring::Calm
        }
    }
}

impl Ring {
    /// Every color, the most urgent first.
    pub const ALL: [Self; 6] = [
        Self::Alarm,
        Self::Safe,
        Self::Raised,
        Self::Offline,
        Self::Trial,
        Self::Calm,
    ];

    /// The color, as `0xRRGGBB`.
    pub const fn rgb(self) -> u32 {
        match self {
            Self::Alarm => 0xe5_39_35,
            Self::Safe => 0xd8_1b_60,
            Self::Raised => 0xff_98_00,
            Self::Offline => 0x1e_88_e5,
            Self::Trial => 0x00_ac_c1,
            Self::Calm => 0x43_a0_47,
        }
    }

    /// One LED's color, red, green and blue: the panel's color at a quarter
    /// of its value, since a WS2812 at full current dazzles at arm's length.
    pub fn led(self) -> [u8; 3] {
        let [_, r, g, b] = self.rgb().to_be_bytes();
        [r / 4, g / 4, b / 4]
    }
}
```

The lab task works the status out from its alarms, the link, the updater and the boot,
prints each change of color, and signals it to the panel and to the LEDs. The panel
draws the ring on both boards, as an outline around its edge, square or round:

```rust
pub struct StatusRing {
    outline: Obj<'static>,
    /// One style per color, built once: changing the color swaps a style
    /// rather than setting a property, which would cost LVGL's pool.
    colors: [(Ring, Style); 6],
    shown: Option<Ring>,
}

impl StatusRing {
    /// An outline around a panel of `size` pixels: a circle on a round
    /// panel, the panel's edge on a square one.
    pub fn new(
        screen: &Obj<'static>,
        shape: Shape,
        size: (i32, i32),
    ) -> Result<Self, WidgetError> {
        let look = style(|s| {
            s.bg_opa(0).border_width(WIDTH).border_opa(255);
            match shape {
                Shape::Round => s.radius_circle(),
                Shape::Square => s.radius(0),
            };
        });
        let outline = Obj::new(screen)?;
        outline
            .remove_style_all()
            .remove_clickable()
            .remove_scrollable();
        outline.add_style(&look, Selector::DEFAULT);
        let (w, h) = size;
        outline.size(w, h).pos(0, 0);
        let colors = Ring::ALL.map(|ring| {
            let color = style(|s| {
                s.border_color_hex(ring.rgb());
            });
            (ring, color)
        });
        Ok(Self {
            outline,
            colors,
            shown: None,
        })
    }

    /// Shows `ring`'s color, if it is not the one shown.
    pub fn show(&mut self, ring: Ring) {
        if self.shown == Some(ring) {
            return;
        }
        let find = |wanted| self.colors.iter().find(|(ring, _)| *ring == wanted);
        if let Some((_, old)) = self.shown.and_then(find) {
            self.outline.remove_style(Some(old), Selector::DEFAULT);
        }
        if let Some((_, new)) = find(ring) {
            self.outline.add_style(new, Selector::DEFAULT);
        }
        self.shown = Some(ring);
    }
}
```

On the S3, twelve WS2812s on GPIO 15 show it as well, driven by the RMT as in Chapter
12, at a quarter of the panel's brightness:

```rust
/// The status ring: every LED in the ring's color, sent again each time the
/// lab task signals one.
async fn glow(
    rmt: RMT<'static>,
    channel: RingChannel,
    pin: GPIO15<'static>,
    colors: &'static RingSignal,
) {
    let rmt = match Rmt::new(rmt, RmtConfig::default()) {
        Ok(rmt) => rmt.into_async(),
        Err(error) => {
            println!("ring: RMT: {error:?}");
            return;
        }
    };
    let config = TxConfig::default()
        .with_tick_rate(Rate::from_mhz(RMT_MHZ))
        .with_idle_level(Level::Low);
    let mut leds = match rmt.async_tx_channel(channel, config) {
        Ok(channel) => channel.with_pin(pin),
        Err(error) => {
            println!("ring: RMT: {error:?}");
            return;
        }
    };
    let Some(timing) = Timing::at_mhz(RMT_MHZ) else {
        println!("ring: the RMT's clock does not fit a WS2812's timing");
        return;
    };
    loop {
        let ring = colors.wait().await;
        if let Err(error) = show(&mut leds, &timing, ring).await {
            println!("ring: {error:?}");
        }
    }
}

/// Sends one color to every LED of the ring, then the reset.
async fn show(
    leds: &mut TxChannel<'_, Async>,
    timing: &Timing,
    ring: Ring,
) -> Result<(), TxError> {
    let [r, g, b] = ring.led();
    let chain = [Rgb { r, g, b }; RING.count];
    let mut codes = [PulseCode::end_marker(); CODES];
    for (code, pulse) in codes.iter_mut().zip(pulses(&chain, timing)) {
        *code = PulseCode::new(Level::High, pulse.high, Level::Low, pulse.low);
    }
    codes[CODES - 1] = PulseCode::new(Level::Low, timing.reset, Level::Low, 0);
    leds.transmit_async(&codes).await
}
```

`RingChannel` is channel 0 with the RAM of channels 1 to 6, as in Chapter 12, and here
it matters: with one block, the refills come from the board's task on an executor that
also runs LVGL and Wi-Fi, and every frame ended in `TxError::Underrun`.

The Waveshare board has no LEDs of its own, so `lab-board` adds the ring when a test
asks for the product's extras: a `Ws2812Chain` from esp-soc on the ring's pin, which
the S3's RMT model feeds through the board's `rmt_frame`. A test reads the colors with
`Sim::leds`, as Chapter 12's did on `atech14`:

```rust
/// The same board with the parts the product adds on the Waveshare board
/// (Chapter 25): the status ring on its pin, and the tilt sensor on the
/// bus. The codec is the carrier's own. A part the carrier has no room
/// for is an error, and so is any part on the Mosaico, which the product
/// leaves as it is.
pub fn with_extras(mut self, extras: Extras) -> Result<Self, LabBoardError> {
    let carrier = self.carrier.name;
    if self.chip == Chip::S31 && extras != Extras::NONE {
        let part = match extras {
            Extras { leds: Some(_), .. } => "status ring",
            Extras { tilt: Some(_), .. } => "tilt sensor",
            _ => "alarm tone",
        };
        return Err(LabBoardError::NotOnCarrier { carrier, part });
    }
    if let Some(StatusLeds { pin, count }) = extras.leds {
        self.extras.ring = Some((pin, Ws2812Chain::new(count)));
    }
    if let Some(tilt) = extras.tilt {
        if self.carrier.name_of(tilt.address).is_some() {
            return Err(LabBoardError::AddressTaken {
                carrier,
                address: tilt.address,
                sensor: tilt.name,
            });
        }
        self.extras.tilt = Some((tilt, Arc::default()));
    }
    Ok(self)
}
```

### The alarm's sound

The S3 board has a speaker behind an ES8311 codec. Chapter 13 played its chimes on
`atech14`, whose amplifier takes I²S directly; the ES8311 is a codec, and does nothing
until it is set up over I²C: its clocks, the serial format, power to the converter and
the volume. The driver in `lab-drivers` follows the sequence of Espressif's
`es8311_init` for a codec that takes its clocks from the chip, written as data so the
host tests can check it step by step:

```rust
/// One step of the bring-up: a register written, a register changed in
/// some bits, or a pause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Write {
        register: u8,
        value: u8,
    },
    /// Keeps the bits of `keep` that the register has, and sets `set`.
    Update {
        register: u8,
        keep: u8,
        set: u8,
    },
    WaitMs(u32),
}

const fn write(register: u8, value: u8) -> Step {
    Step::Write { register, value }
}

const fn update(register: u8, keep: u8, set: u8) -> Step {
    Step::Update {
        register,
        keep,
        set,
    }
}

/// The bring-up for slave mode, MCLK from its pin at 4.096 MHz, 16 kHz and
/// 16-bit I²S, the DAC on, the ADC's path set as esp-bsp sets it.
pub const START: [Step; 22] = [
    // Reset the digital part, then start it again.
    write(0x00, 0x1F),
    Step::WaitMs(20),
    write(0x00, 0x00),
    write(0x00, 0x80),
    // Clocks: MCLK from the pin, every clock on.
    write(0x01, 0x3F),
    // SCLK not inverted.
    update(0x06, !0x20, 0x00),
    // The divider table's row for 4.096 MHz and 16 kHz: no pre-divider, no
    // multiplier, oversampling 16, ADC and DAC dividers 1, LRCK 256.
    update(0x02, 0x07, 0x00),
    write(0x03, 0x10),
    write(0x04, 0x10),
    write(0x05, 0x00),
    update(0x06, 0xE0, 0x03),
    update(0x07, 0xC0, 0x00),
    write(0x08, 0xFF),
    // Slave mode: the chip drives BCLK and LRCK.
    update(0x00, 0xBF, 0x00),
    // Serial ports in and out: I²S, 16 bits.
    write(0x09, 0x0C),
    write(0x0A, 0x0C),
    // Power: analog on, the ADC's modulator, the DAC, the output driver.
    write(0x0D, 0x01),
    write(0x0E, 0x02),
    write(0x12, 0x00),
    write(0x13, 0x10),
    // The ADC's equalizer bypassed with DC offset removal; the DAC's too.
    write(0x1C, 0x6A),
    write(0x37, 0x08),
];
```

The order matters on a board: the codec's internal clocks run from the master clock on
MCLK, so the I²S stream starts first, with `with_mclk`, and the codec second:

```rust
/// The speaker: Chapter 13's stream on I²S0, with the master clock the codec
/// runs from; then the codec, once that clock runs; then a chime for each cue,
/// and silence between them, forever.
async fn speak(parts: SpeakerParts, bus: &'static Bus, cues: &'static CueChannel) {
    let config = TdmConfig::new_tdm_philips()
        .with_sample_rate(Rate::from_hz(RATE_HZ))
        .with_data_format(DataFormat::Data16Channel16)
        .with_channels(Channels::STEREO);
    let i2s = match I2s::new(parts.i2s, parts.dma, config) {
        Ok(i2s) => i2s.with_mclk(parts.mclk).into_async(),
        Err(error) => {
            println!("speaker: I2S0: {error:?}");
            return;
        }
    };
    let speaker = i2s
        .i2s_tx
        .with_bclk(parts.bclk)
        .with_ws(parts.ws)
        .with_dout(parts.dout)
        .build();
    let mut buffer = dma_tx_stream_buffer!(8000, 1000);
    let mut sound: Option<Sound> = None;
    buffer.push_with(|out| fill(out, &mut sound));
    let mut stream = match speaker.write(buffer) {
        Ok(stream) => stream,
        Err((error, ..)) => {
            println!("speaker: {error:?}");
            return;
        }
    };
    let mut codec = Es8311::new(I2cDevice::new(bus), CODEC.address);
    let started = match codec.start(&mut Delay).await {
        Ok(()) => codec.play_at(CODEC_VOLUME).await,
        Err(error) => Err(error),
    };
    match started {
        Ok(()) => println!("speaker: {} ready, {} kHz", CODEC.name, RATE_HZ / 1000),
        Err(error) => println!("speaker: {}: {error}", CODEC.name),
    }
    loop {
        if let Err(error) = stream.wait_for_available_async().await {
            println!("speaker: {error:?}");
            return;
        }
        if sound.is_none()
            && let Ok(cue) = cues.try_receive()
        {
            println!("speaker: {cue:?}");
            sound = Some(Sound::chime(cue.into(), RATE_HZ, VOLUME));
        }
        stream.push_with(|out| fill(out, &mut sound));
    }
}

/// Fills `out` with whole frames: the chime while it lasts, silence after,
/// so the codec never hears a gap. Returns the bytes written.
fn fill(out: &mut [u8], sound: &mut Option<Sound>) -> usize {
    let whole = out.len() - out.len() % AUDIO_FRAME_BYTES;
    let out = &mut out[..whole];
    let played = sound.as_mut().map_or(0, |sound| write_stereo16(sound, out));
    out[played..].fill(0);
    if played < whole {
        *sound = None;
    }
    whole
}
```

The lab task sends a `Cue` for each alarm event, and `lab-core` maps it to Chapter
13's chimes, a falling pair three times for an alarm and a rising pair for all clear.

> [!NOTE]
> **Emulator:** esp32sim's `waveshare-lcd4b` answers the ES8311's identity registers
> (0x83, 0x11) and accepts every other write without modeling it, so the codec's
> bring-up is checked for its bus traffic, not its effect. `Sim::audio` records what
> I2S0 sends, which is what the codec would turn into sound.

### The bench's tilt

The S3 product adds an MPU-6500 accelerometer at 0x69 (0x68 is the AMG8833's), for the
leveling line on the dashboard. `lab-core` turns an acceleration into an angle from
level, in tenths of a degree, and the board's task prints each change between level
and tilted:

```rust
/// The tilt sensor, and whether the bench was level at the last reading.
struct Bench {
    mpu6500: Mpu6500<Device>,
    level: Option<bool>,
}

impl Bench {
    fn new(mpu6500: Mpu6500<Device>) -> Self {
        Self {
            mpu6500,
            level: None,
        }
    }

    /// Reads the tilt, sends it to the panel, and prints it when the bench
    /// goes from level to tilted or back.
    async fn check(&mut self, links: &BoardLinks) {
        let acceleration = match self.mpu6500.acceleration().await {
            Ok(acceleration) => acceleration,
            Err(error) => {
                println!("tilt: {error:?}");
                return;
            }
        };
        let Some(tilt) = Tilt::of(acceleration) else {
            return;
        };
        links.tilt.signal(tilt);
        if self.level.replace(tilt.is_level()) != Some(tilt.is_level()) {
            println!("bench: {tilt}");
        }
    }
}
```

In `lab-board` the tilt sensor is esp-soc's MPU-6500 model with a motion clock of its
own, so `SimBuilder::imu_motion(1)` moves it through esp32sim's handling script, which
holds the board upright, as a panel on a wall, and then swings and turns it. The first
reading is 90° from level and no later one comes within two degrees of level, so the
start-up test prints one line, "bench: tilted 90.0°". Without the script the sensor
lies flat, and the day in the lab prints "bench: level (0.0°)".

### The network

Wi-Fi and the clock are Chapter 18's; MQTT is Chapter 19's, cut down to what the
product needs: a report every period, at QoS 0 rather than Chapter 19's QoS 1 with a
backlog, since the next report is a period away and the log keeps the alarms; the
status as a retained message with a will; the settings retained when they change; and
commands on `set/+`:

```rust
/// One session over `socket`, until the connection fails. `settings` keeps
/// the last settings the lab task sent, to announce on each connection.
async fn session(
    socket: &mut TcpSocket<'_>,
    clock: WallClock,
    settings: &mut SettingsJson,
) -> Result<(), Ended> {
    let topics = Topics::new(DEVICE);
    let (status, readings) = (topics.status(), topics.readings());
    let (settings_topic, commands) = (topics.settings(), topics.commands());
    let mut buffer = AllocBuffer;
    let mut client: Mqtt<'_, _> = Client::new(&mut buffer);
    let offline = MqttBinary::from_slice(b"offline").expect("short");
    let will = WillOptions::new(name(&status), offline).retain();
    let options = ConnectOptions::new()
        .keep_alive(KeepAlive::Seconds(KEEP_ALIVE))
        .clean_start()
        .will(will);
    let id = MqttString::from_str(DEVICE).expect("a short name");
    client.connect(socket, &options, Some(id)).await?;
    println!("mqtt: connected to {BROKER} at {} ms", millis());
    client
        .publish(&retained(name(&status)), Bytes::from("online"))
        .await?;
    if let Some(json) = json(settings) {
        client
            .publish(&retained(name(&settings_topic)), Bytes::from(json.as_str()))
            .await?;
    }
    let filter = TopicFilter::new(MqttString::from_str(&commands).expect("short"))
        .expect("a valid filter");
    client
        .subscribe(filter, &SubscriptionOptions::new())
        .await?;

    let report_options = PublicationOptions::new(TopicReference::Name(name(&readings)));
    let mut ping = Ticker::every(Duration::from_secs(u64::from(KEEP_ALIVE.get()) / 2));
    loop {
        match select4(
            client.poll_header(),
            REPORTS.receive(),
            SETTINGS.wait(),
            ping.next(),
        )
        .await
        {
            Either4::First(header) => match client.poll_body(header?).await? {
                Event::Publish(message) => {
                    if let TopicReference::Name(topic)
                    | TopicReference::Mapping(topic, _) = &message.topic
                    {
                        let topic = topic.as_ref().as_str();
                        match topics.command(topic, message.message.as_bytes()) {
                            Ok(command) => COMMANDS.send(command).await,
                            Err(error) => println!("mqtt: {topic}: {error}"),
                        }
                    }
                }
                Event::Suback(_) => println!("mqtt: subscribed to {commands}"),
                _ => {}
            },
            Either4::Second(values) => {
                let uptime = Instant::now().as_micros();
                let report = Report::new(clock.at(uptime), &values);
                let json: heapless::String<160> =
                    serde_json_core::to_string(&report).map_err(|_| Ended::Protocol)?;
                client
                    .publish(&report_options, Bytes::from(json.as_str()))
                    .await?;
            }
            Either4::Third(state) => {
                let changed = SettingsJson::from(&state);
                if let Some(json) = json(&changed) {
                    client
                        .publish(
                            &retained(name(&settings_topic)),
                            Bytes::from(json.as_str()),
                        )
                        .await?;
                }
                *settings = changed;
            }
            Either4::Fourth(()) => client.ping().await?,
        }
    }
}
```

### The configuration page

The product also serves Chapter 19's configuration page, as a second way to see and
change the same settings. MQTT stays as it is. The page is Chapter 19's file,
compiled into the firmware from that chapter's crate, and the router is Chapter 19's:
the page, the settings as JSON, the form's target, and the live view over a
WebSocket. What is new is how the page joins the product, and what it costs.

The form's commands go where the panel's and MQTT's go:

```rust
/// `GET /api/settings`: what the lab task last announced,
/// `{"limit":30.0,"armed":true}`; 503 before the lab task has started.
async fn settings() -> Result<impl IntoResponse, (StatusCode, &'static str)> {
    let shown: Settings = SHOWN
        .try_get()
        .ok_or((StatusCode::SERVICE_UNAVAILABLE, "starting\n"))?;
    let json: heapless::String<64> =
        serde_json_core::to_string(&shown).expect("settings fit 64 bytes");
    Ok(Response::ok(json).with_content_type("application/json"))
}

/// `POST /settings` from the page's form: the commands go to the lab task,
/// like the panel's and MQTT's, and the browser back to the page. A limit
/// out of range is refused with 400.
async fn save(
    picoserve::extract::Form(form): picoserve::extract::Form<SettingsForm>,
) -> Result<Redirect, (StatusCode, heapless::String<64>)> {
    let commands = form.commands().map_err(|error| {
        let mut text = heapless::String::new();
        let _ = writeln!(text, "limit: {error}");
        (StatusCode::BAD_REQUEST, text)
    })?;
    println!("page: new settings from the form");
    for command in commands {
        COMMANDS.send(command).await;
    }
    Ok(Redirect::to("/"))
}
```

`save` refuses a limit the form cannot parse or that is out of range, with 400, as in
Chapter 19, and sends the rest through `COMMANDS`. From there a command from the page
is the same as one from MQTT: the lab task checks it with `Monitor::apply`, hands a new
limit to the keeper, which saves it, and announces the change, so the broker gets the
new retained settings and the panel shows them. The page has no way to the flash or to
the broker of its own.

The lab task feeds the page through two more links:

```rust
/// The lab task to the configuration page: every reading, to each viewer of
/// the live view (one at a time, since the page serves two connections), and
/// the settings as last announced, for any request to read.
pub static LIVE: PubSubChannel<Cs, Readings, 2, 1, 0> = PubSubChannel::new();
pub static SHOWN: Watch<Cs, Announced, 1> = Watch::new();
```

`SHOWN` holds the settings as last announced. The lab task sends them at start and
whenever MQTT gets them, and `settings` reads them with `try_get`, which does not
wait; until the lab task has started, it answers 503 rather than a default the device
does not hold. `LIVE` carries each reading to the live view. The lab task publishes
with `publish_immediate`, which never waits: with no viewer a reading goes nowhere,
and a viewer that falls behind loses the older of the two readings the channel keeps,
rather than holding up the alarms. The live view stamps its reports with the wall
clock, which the MQTT task puts in a `OnceLock`, `net::CLOCK`, once SNTP has answered;
a viewer that connects before that waits for it.

The servers are Chapter 19's, with fewer tasks and smaller buffers:

```rust
/// How many connections the page serves at once. Chapter 19 had three; the
/// product has two, to keep internal RAM for the main stack: the live view
/// keeps one for as long as the page is open, and the page and its settings
/// take turns on the other.
pub const WEB_TASKS: usize = 2;

/// Each connection's buffers, in bytes: what TCP has received and not read,
/// what it has to send, and picoserve's for a request's head. A browser's
/// request fits in 1 KiB, and the page goes out in pieces.
const RX: usize = 512;
const TX: usize = 512;
const HTTP: usize = 1024;

/// picoserve's defaults: 5 s for a request to start, one request a
/// connection.
static CONFIG: Config = Config::const_default();

/// Starts the page's servers on `stack`.
pub fn start(spawner: Spawner, stack: Stack<'static>) {
    for id in 0..WEB_TASKS {
        spawner.spawn(web(id, stack).expect("a free server task"));
    }
}

/// One server: a connection at a time on `PORT`.
#[embassy_executor::task(pool_size = WEB_TASKS)]
async fn web(id: usize, stack: Stack<'static>) -> ! {
    let app = router();
    let (mut rx, mut tx, mut http) = ([0; RX], [0; TX], [0; HTTP]);
    picoserve::Server::new(&app, &CONFIG, &mut http)
        .listen_and_serve(id, stack, PORT, &mut rx, &mut tx)
        .await
        .into_never()
}
```

The page needs three requests: the page itself, then, from its script, the settings and
the live view. With two tasks, the live view keeps one for as long as the page is open,
and the page and its settings take turns on the other, since each connection ends after
one response. A second browser's page and settings load on the free task; its live view
is closed at once with code 1013, "try again later", because `LIVE` has one subscriber.
A request that arrives while both tasks are busy finds no socket listening, and the
browser tries again. Each task's buffers are half of Chapter 19's, so the two tasks hold
4 KiB of them where Chapter 19's three held 12 KiB. The page is 1,902 bytes and goes out
in pieces through 512; a form's body is a few dozen bytes; and a browser's request head,
which picoserve reads into its 1 KiB, is usually a few hundred bytes when it carries no
cookies, and nothing on the device sets any. A real browser's head is one of Chapter
26's checks.

The reason for the cuts is the S3's main stack. A server task is a static future: its
buffers and picoserve's state live in the task's pool, in main RAM, and on the S3 the
main stack is what main RAM leaves over (the section on memory). `nm` shows what the
page's statics take, and so how much stack each build would have without them:

| | Before the page | With the page |
| --- | --- | --- |
| S3 main stack | 35.6 KiB (36,424 bytes) | 26.3 KiB (26,888 bytes) |
| S3 main stack, Bluetooth LE build | 34.9 KiB | 25.6 KiB (26,192 bytes) |
| S31 main stack | 151.2 KiB | 141.9 KiB (145,336 bytes) |
| Heap free before the tasks (S3, S31) | 65,536, 81,920 bytes | unchanged |

Of the 9,536 bytes on the S3, the two server tasks take 8,672 (`page::web::POOL`,
2 KiB of buffers and about 2.2 KiB of picoserve's state each), two more sockets in
`StackResources` 704, and the links and the clock the rest. By the same arithmetic,
Chapter 19's three tasks with 4 KiB of buffers each would have taken about 20 KiB, and
left a stack of about 16 KiB.

How much stack is enough, the build cannot say: only a run can. Painting the main stack
with a pattern at start-up and finding the deepest word that changed, which is Exercise
4, gave the answer on the lab board. Through the start-up, this section's test and the
day in the lab, alarms included, the S3's main stack reached 21,208 bytes below its top,
of 26,888, so 5,616 bytes (5.5 KiB) were never touched. That fits with the overflow
earlier in the chapter, where 19 KiB was not enough on the lab board. It is room enough
in the emulator. On a board, where esp-hal's stack guard works and LVGL's draws may go
deeper with other data, it needs measuring again (Chapter 26 says how). If the stack
ever needs more, the next step is the buffers in the S3's 8 MiB of PSRAM; it is not
free, because the board's task adds PSRAM to the heap only once it starts, after the
page's tasks, and TCP's buffers in PSRAM go through the cache.

The S31 has five times the S3's stack, and runs the same page with the same numbers.

The test plays a browser's visit to the page, on both chips:

```rust
#[test]
fn the_page_changes_the_settings_on_both_chips() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let broker = Broker::new();
        let lan = lab_lan(&broker);
        let board = lab_board(chip, Environment::steady(Conditions::default()))?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .air(lab_air(&lan))
            .boot()?;
        sim.run_until_console("mqtt: subscribed", seconds(10))?;

        // The page, then its form as a browser posts it: a new limit, and
        // the alarms' box unticked.
        let (page, form) = (
            HttpRequest::get("/"),
            HttpRequest::post_form("/settings", "limit=26.5"),
        );
        lan.dial(80, page.clone());
        lan.dial(80, form.clone());
        sim.run_for(seconds(1))?;
        // The settings as the page reads them back, and the live view.
        let (settings, viewer) = (HttpRequest::get("/api/settings"), Viewer::default());
        lan.dial(80, settings.clone());
        lan.dial(80, viewer.clone());
        sim.run_for(seconds(3))?;
        golden::check(
            &golden_file("ch25_lab_monitor_page", chip),
            &sim.program_lines(),
        )?;

        let page = page.response().expect("the page");
        assert_eq!(page.status, 200, "{chip}");
        assert!(
            page.text()
                .contains(r#"<form method="post" action="/settings">"#)
        );
        let form = form.response().expect("the form's answer");
        assert_eq!((form.status, form.header("location")), (303, Some("/")));
        let settings = settings.response().expect("the settings");
        assert_eq!(settings.text(), r#"{"limit":26.5,"armed":false}"#, "{chip}");
        // MQTT announces what the page changed.
        assert_eq!(
            broker.retained("lab/bench-3/settings"),
            Some(br#"{"limit":26.5,"armed":false}"#.to_vec()),
            "{chip}"
        );
        let watched = viewer.state.borrow();
        let (status, accept) = watched.upgraded.clone().expect("an upgrade");
        assert_eq!((status, accept.as_bytes()), (101, &accept_key(KEY)[..]));
        assert!(
            watched.messages.len() >= 2,
            "{chip}: {:?}",
            watched.messages
        );
        assert!(watched.messages[0].contains(r#""temperature":21.5"#));

        // The new limit is in the flash: the next power-on starts with it.
        let flash = sim.power_off();
        let board = lab_board(chip, Environment::steady(Conditions::default()))?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .air(lab_network(&Broker::new()))
            .flash(flash)
            .boot()?;
        sim.run_until_console("settings: ", seconds(5))?;
        let lines = sim.program_lines();
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("settings: alarm 10.00 to 26.50 C")),
            "{chip}: {lines:#?}"
        );
    }
    Ok(())
}
```

It needs the lab's network as well as its air, to dial the device with `Lan::dial`, so
the test builds the two apart, with `lab_lan` and `lab_air`. The page and the form go
first, together, on the two tasks; then the settings and a viewer, together again. The
viewer is Chapter 19's, cut down: it asks for the upgrade, reads the response's head,
and keeps the text of every frame. The S3's run ends, in its golden file
(`ch25_lab_monitor_page-s3.txt`):

```text
mqtt: subscribed to lab/bench-3/set/+
page: new settings from the form
lab: limit 26.50 °C, saved
lab: disarmed
page: a viewer connected
```

The form's new limit and its unticked box reach the lab task as two commands, as they
would over MQTT. The assertions check what a browser and a dashboard would see: the
page, the form's 303 back to it, the settings read back as
`{"limit":26.5,"armed":false}`, the same settings retained on the broker, the
upgrade's accept key, and the live view's reports. Then the test cuts the power, boots
from the flash the run left, and finds "settings: alarm 10.00 to 26.50 C" in the
start-up: the page's limit was saved, not only shown.

The test hands the flash from one boot to the next with `power_off` and `flash`. On
the command line, `--flash-file` (Chapter 21) does the same between two runs: the
settings, the log, the update marker and `otadata` stay in the file, and `tools/fw.py`
writes only the new program on top, as `espflash flash` does on a board (Chapter 26).

> [!NOTE]
> **Emulator:** Chapter 19 gave the emulated S31 a MAC address of its own, because its
> eFuse held none and esp32sim's NAT then starts no connection to the device. That was
> the S31 without a board, which is how Chapter 19 ran. On `--board mosaico` the eFuse
> has an address: a first build of the product kept Chapter 19's `ensure_mac`, and it
> never printed its line. The page's connections arrive without it, so the product
> leaves it out: only the S31 without a board needs the fallback.

The page answers anyone on the lab's network, as the broker does, with no password and
no TLS. Leaving the page out was the other choice, since a web server is a second way
in to secure. The product takes Chapter 19's trade for a lab's own network, and
Exercise 7 adds a password to the form.

## A day in the lab

The test that checks the product as a whole scripts a day in the lab, a second of
emulated time for each minute of the lab's clock:

```rust
/// A day in the lab, a second of emulated time for each of the program's
/// minutes: the air warms past the 30 °C limit between 15 s and 25 s, a
/// soldering station on the bench supply draws 650 mA from 34 s to 38 s,
/// and the air cools again from 40 s.
fn day() -> Environment {
    Environment::steady(Conditions::default())
        .hold_until(seconds(15))
        .then(seconds(25), |lab| Conditions { air: 31.5, ..lab })
        .hold_until(seconds(34))
        .then(seconds(34), |lab| Conditions {
            supply_milliamps: 650.0,
            ..lab
        })
        .hold_until(seconds(38))
        .then(seconds(38), |lab| Conditions {
            supply_milliamps: 120.0,
            ..lab
        })
        .hold_until(seconds(40))
        .then(seconds(45), |lab| Conditions { air: 24.0, ..lab })
}
```

It runs on both chips with a broker and an update server on the lab's network, and
drives what happens: the air passes the limit, a dashboard raises the limit over MQTT,
the supply's alarm comes and goes, and the router loses power until the radio notices:

```rust
#[test]
fn a_day_in_the_lab_raises_and_clears_the_alarms() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let broker = Broker::new();
        let air = lab_network(&broker);
        let board = lab_board(chip, day())?;
        let mut sim = Sim::builder(&firmware)
            .board(board.base())
            .board_model(board)
            .air(air.clone())
            .boot()?;

        // The air passes the limit: the alarm is raised everywhere at once.
        sim.run_until_console("lab: alarm 1 raised", seconds(30))?;
        // The speaker's stream so far: silence, from its start.
        let silence = sim.audio().samples.len();
        sim.run_for(seconds(3))?;
        bless_screen(&sim.frame()?, "ch25-alarm", chip)?;
        if chip == Chip::S3 {
            assert_eq!(sim.leds()?, [Ring::Alarm.led(); 12], "the ring is red");
            let audio = sim.audio();
            let first = audio.samples.iter().position(|&s| s != 0);
            let start = at(&audio, first.expect("a chime"));
            let raised = at(&audio, silence);
            // The chime follows the line within the stream's queue, half a second.
            assert!(
                start >= raised && start - raised < Duration::from_millis(600),
                "{start:?} {raised:?}"
            );
            let high = audio.between(start, Duration::from_millis(150));
            let low = audio.between(
                start + Duration::from_millis(200),
                Duration::from_millis(150),
            );
            let (high, low) = (
                frequency(high, audio.rate_hz),
                frequency(low, audio.rate_hz),
            );
            assert!(
                high.abs_diff(880) <= 2 && low.abs_diff(660) <= 2,
                "{high} {low} Hz"
            );
        }

        // The lab's dashboard raises the limit over MQTT: the alarm clears.
        broker.publish("lab/bench-3/set/limit", b"33");
        sim.run_until_console("lab: alarm 1 cleared", seconds(5))?;

        // The supply's alarm comes and goes with the soldering station.
        sim.run_until_console("lab: alarm 2 cleared", seconds(15))?;

        // The router loses power. The radio notices when its beacons stop,
        // and the router comes back then.
        sim.clear_air()?;
        sim.run_until_console("link: lost the network", seconds(25))?;
        sim.set_air(&air)?;
        sim.run_until_console("mqtt: connected", seconds(20))?;
        sim.run_for(seconds(2))?;
        golden::check(
            &golden_file("ch25_lab_monitor_day", chip),
            &sim.program_lines(),
        )?;
        assert_eq!(
            broker.retained("lab/bench-3/settings"),
            Some(br#"{"limit":33.0,"armed":true}"#.to_vec()),
            "{chip}"
        );
        assert_eq!(
            broker.retained("lab/bench-3/status"),
            Some(b"online".to_vec()),
            "{chip}"
        );
        // Four reports of five: the one sent while the radio still thought it
        // was joined is lost (QoS 0); the next waits for the session to end,
        // and goes out after the rejoin.
        let reports = broker
            .messages()
            .iter()
            .filter(|message| message.topic == "lab/bench-3/readings")
            .count();
        assert_eq!(reports, 4, "{chip}");
        bless_screen(&sim.frame()?, "ch25-evening", chip)?;
        if chip == Chip::S3 {
            assert_eq!(sim.leds()?, [Ring::Calm.led(); 12], "the ring is green");
        }
    }
    Ok(())
}
```

The S3's run, from its golden file (`ch25_lab_monitor_day-s3.txt`):

```text
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 1 after a PowerOn reset: the power came on
ota: lab-monitor 1.0.0 in Ota0: a confirmed image
settings: alarm 10.00 to 30.00 C, report every 10 s, brightness 80 %
memory: 65536 bytes of internal heap free before the tasks
board: touch GT911, firmware 4192
aht20 at 0x38: ready
bmp280 at 0x76: ready
ina226 at 0x41: ready
tcs34725 at 0x29: ready
amg8833 at 0x68: ready
speaker: es8311 ready, 16 kHz
status: blue: offline
link: online at 10.0.2.15 after 1200 ms
supervisor: watching 2 tasks
bench: level (0.0°)
time: set at 2201 ms
ota: no update: the server answered 404
mqtt: connected to localhost at 2206 ms
mqtt: subscribed to lab/bench-3/set/+
lab: 08:09 21.5 °C 45 % 1013 hPa 120 mA, light 4000, surface 21.50 °C
lab: 08:19 27.0 °C 45 % 1013 hPa 120 mA, light 4000, surface 21.50 °C
lab: alarm 1 raised: 08:23 Temperature 31.0 °C
status: red: an alarm nobody has acknowledged
speaker: Raised
lab: limit 33.00 °C, saved
lab: alarm 1 cleared
status: green: all is well
speaker: Cleared
lab: 08:29 31.5 °C 45 % 1013 hPa 120 mA, light 4000, surface 21.50 °C
lab: alarm 2 raised: 08:33 Supply current 650 mA
status: red: an alarm nobody has acknowledged
speaker: Raised
lab: alarm 2 cleared
status: green: all is well
speaker: Cleared
lab: 08:39 30.8 °C 45 % 1013 hPa 120 mA, light 4000, surface 21.50 °C
lab: 08:49 24.0 °C 45 % 1013 hPa 120 mA, light 4000, surface 21.50 °C
mqtt: connection lost at 55586 ms: network: ConnectionReset
link: lost the network at 56086 ms: Ok(BeaconTimeout)
link: online at 10.0.2.15 after 57123 ms
mqtt: connected to localhost at 58125 ms
mqtt: subscribed to lab/bench-3/set/+
start: stable for a minute; the crash count starts again
```

On the S31 the lines are the same but for the board's own (its first line, the heap,
the touch controller), the speaker's and the tilt's, which the Mosaico product does not
have, and the timing: the link is up after 972 ms rather than 1,200, so the S31 samples
the warming air a little earlier (30.8 °C at the alarm rather than 31.0), and its run
ends a few milliseconds before the minute's "stable" line. Three things in the run are
worth a closer look.

The alarm reaches every output within the same second. The line prints, the panel's
ring and the S3's LEDs turn red, and the chime starts as soon as the speaker's stream
has played what it had queued; the test checks that it starts within 600 ms of the
line, and that its notes are 880 and 660 Hz. Here is each panel three seconds after
the first alarm:

![The dashboard on the S3 in an alarm: the temperature card red, the ring red around the panel](../images/screens/ch25-alarm-s3.png)

![The round face on the S31 in an alarm: the newest alarm in red, the ring red](../images/screens/ch25-alarm-s31.png)

The new limit is announced once. The first version of the lab task published the
settings again with every alarm, because an alarm changes the state the panel shows; it
now sends them to MQTT only when the limit or the switch changed, and the broker's log
shows one retained update for one command.

The router's loss costs one report. The radio notices a missing router by its
beacons, 17.5 seconds after the power went, and until then the station believes it is
joined: the report of 08:39 goes out at QoS 0 and is lost, and the MQTT session ends
only when TCP gives up, at 55.6 s. The report of 08:49 waits in its channel
meanwhile and goes out after the rejoin, so four reports of five reach the broker,
which the test asserts. The late one carries the time it was sent, 58 s, rather than
the time it was measured; Exercise 6 fixes that. Losing a reading now and then is the
trade the product makes for QoS 0, and the alarms do not depend on it: they are in the
log, and the alarm that matters most is on the panel, on the ring and in the speaker,
none of which needs the network.

## Updates with a marker

Chapter 23 left two windows open in its updates, and its Exercise 4 suggested how to
close one of them; the Lab Monitor does. The application rolls back, with espflash's
bootloader, as in Chapter 23. The window that stays open is a crash between the first
boot of a new image and the moment it claims itself, early in `app::run`, which only a
bootloader with rollback closes. The window this section closes is a power cut in the
middle of the activation itself.

esp-bootloader-esp-idf activates a slot in two writes to the OTA data:
`activate_next_partition` gives the slot's entry the next sequence number, keeping
whatever state the entry had, and `set_current_ota_state(New)` then writes the state.
Cut the power between the two, and the bootloader starts the new image with an old
state, `Undefined` on a first update. Chapter 23's decision runs such an image as
settled, with no trial and no way back. The Lab Monitor writes a marker of its own
first, eight bytes in a sector of its own:

```rust
/// "An update just selected this slot": eight bytes at the start of the
/// `marker` partition. Erased flash, or anything else, is no marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marker {
    slot: u8,
}

impl Marker {
    pub const LEN: usize = 8;
    const MAGIC: [u8; 4] = *b"LMup";

    /// A marker for OTA slot `slot` (0 for `ota_0`).
    pub const fn new(slot: u8) -> Self {
        Self { slot }
    }

    pub const fn slot(self) -> u8 {
        self.slot
    }

    /// The bytes to write: the magic, the slot, and the slot inverted, so
    /// that a sector programmed halfway is not read as a marker.
    pub fn encode(self) -> [u8; Self::LEN] {
        let [m0, m1, m2, m3] = Self::MAGIC;
        [m0, m1, m2, m3, self.slot, !self.slot, 0, 0]
    }

    pub fn decode(bytes: &[u8; Self::LEN]) -> Option<Self> {
        match *bytes {
            [m0, m1, m2, m3, slot, check, 0, 0]
                if [m0, m1, m2, m3] == Self::MAGIC && check == !slot =>
            {
                Some(Self { slot })
            }
            _ => None,
        }
    }
}
```

and activates only after it:

```rust
/// Selects `slot` for the next boot, the marker first: from the moment the
/// OTA data names the slot, the marker says it is new, whatever state its
/// entry still holds.
fn activate(flash: &mut Flash, slot: AppPartitionSubType) -> Result<(), UpdateError> {
    flash.set_marker(Marker::new(index(slot)))?;
    let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
    let mut ota = OtaUpdater::new(flash.storage(), &mut buffer)?;
    let (_, next) = ota.next_partition()?;
    if next != slot {
        return Err(UpdateError::SlotMoved);
    }
    ota.activate_next_partition()?;
    ota.set_current_ota_state(OtaImageState::New)?;
    Ok(())
}
```

At boot, a selected slot that the marker names is new, whatever its state says:

```rust
/// What this boot must do first: Chapter 23's four cases, and one more that
/// only the marker can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtBoot {
    /// A new image's first boot: claim it, test it, then confirm it.
    Trial,
    /// The image was on trial and the chip reset before it confirmed.
    RollBack,
    /// The bootloader started another slot than the selected one, which
    /// failed its trial.
    RolledBack,
    /// A confirmed image: nothing to do.
    Settled,
    /// The marker names the selected slot, but the bootloader started the
    /// other one: the selected slot kept a state the bootloader skips, from
    /// an earlier update. The new image never ran, so it has not failed:
    /// finish its activation.
    NeverStarted,
}

impl AtBoot {
    /// Decides from whether the running slot is the selected one, the
    /// selected slot's state, and whether the marker names the selected slot.
    #[must_use]
    pub fn decide(
        running_is_selected: bool,
        selected: SlotState,
        marked: bool,
    ) -> Self {
        match (running_is_selected, selected, marked) {
            (true, SlotState::New, _) => Self::Trial,
            (true, SlotState::PendingVerify, _) => Self::RollBack,
            // Selected, never claimed: the power went off between the two
            // writes of the activation.
            (true, _, true) => Self::Trial,
            (true, _, false) => Self::Settled,
            (false, _, true) => Self::NeverStarted,
            (false, _, false) => Self::RolledBack,
        }
    }
}
```

`NeverStarted` is the one case only the marker can tell: the marker names the selected
slot, but the bootloader started the other one, because the selected slot still had a
state the bootloader skips, from an earlier update that failed. The new image has
never run, so it has not failed; the boot finishes its activation and restarts. The
boot clears the marker once it has acted on it, and `lab-core`'s host tests check the
whole decision against Chapter 23's when there is no marker, and on a model of the
flash with a cut after every write.

### An update and a rollback

`ch25_updates.rs` serves version 1.1.0 from the test's update server, then version
1.1.1, whose self-test reads a calibration table past its end:

```rust
#[test]
fn an_update_is_confirmed_and_a_broken_one_rolled_back() -> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let v2 = app_image(&Firmware::build(chip, "lab-monitor", "lab_monitor_v2")?);
        let broken =
            app_image(&Firmware::build(chip, "lab-monitor", "lab_monitor_broken")?);

        // 1.1.0 arrives, restarts the device, goes on trial and confirms
        // itself once it is online and its sensors have started.
        let (air, _) = serving(&v2);
        let mut sim = boot(&firmware, &air, None)?;
        sim.run_until_console("ota: online, sensors started", seconds(40))?;
        sim.run_until_console("is not newer", seconds(10))?;
        assert_in_order(
            &sim,
            &[
                "ota: lab-monitor 1.0.0 in Ota0: a confirmed image",
                "ota: lab-monitor 1.1.0 is newer: taking it",
                "ota: 1.1.0 written to Ota1",
                "ota: Ota1 selected; restarting",
                "ota: lab-monitor 1.1.0 in Ota1: a new image's first boot: on trial",
                "ota: online, sensors started: 1.1.0 confirmed",
                "ota: no update: 1.1.0 is not newer",
            ],
        );
        assert_eq!(sim.reboots(), 1, "{chip}");

        // 1.1.1 fails its self-test: the device goes back to 1.1.0 and
        // refuses 1.1.1 from then on.
        let (air, files) = serving(&broken);
        let mut sim = boot(&firmware, &air, Some(sim.power_off()))?;
        sim.run_until_console("was installed before and rolled back", seconds(40))?;
        assert_in_order(
            &sim,
            &[
                "ota: lab-monitor 1.1.0 in Ota1: a confirmed image",
                "ota: 1.1.1 written to Ota0",
                "ota: Ota0 selected; restarting",
                "ota: lab-monitor 1.1.1 in Ota0: a new image's first boot: on trial",
                "panicked at lab-monitor/src/bin/lab_monitor_broken.rs",
                "index out of bounds: the len is 3 but the index is 3",
                "panic: written down; restarting",
                "ota: lab-monitor 1.1.1 in Ota0: an image on trial did not confirm",
                "ota: lab-monitor 1.1.0 in Ota1: back on the previous image",
                "ota: 1.1.1 failed its trial; it will not be taken again",
                "ota: no update: 1.1.1 was installed before and rolled back",
            ],
        );
        assert_eq!(files.requests().len(), 2, "{chip}");
        // The S3 keeps its crash record through the reset; the emulated S31
        // clears its RTC memory (Trial T8).
        if chip == Chip::S3 {
            assert_in_order(&sim, &["start: 3 after a Software reset: a panic"]);
        }
    }
    Ok(())
}
```

On the S3, the first phase:

```text
ota: lab-monitor 1.0.0 in Ota0: a confirmed image
...
ota: downloading 1444752 bytes into Ota1
mqtt: connected to localhost at 2206 ms
ota: lab-monitor 1.1.0 is newer: taking it
mqtt: subscribed to lab/bench-3/set/+
ota: 1.1.0 written to Ota1, 1444752 bytes in 2830 ms, read back
ota: Ota1 selected; restarting
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 2 after a Software reset: the firmware restarted itself
ota: lab-monitor 1.1.0 in Ota1: a new image's first boot: on trial
...
status: blue: offline
link: online at 10.0.2.15 after 1201 ms
ota: online, sensors started: 1.1.0 confirmed
supervisor: watching 2 tasks
status: green: all is well
...
ota: no update: 1.1.0 is not newer
```

and the second, from a power-on with the flash the first left (the boot count starts
again, since a power-on clears the crash record):

```text
ota: lab-monitor 1.1.1 is newer: taking it
mqtt: subscribed to lab/bench-3/set/+
ota: 1.1.1 written to Ota0, 1444864 bytes in 2830 ms, read back
ota: Ota0 selected; restarting
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 2 after a Software reset: the firmware restarted itself
ota: lab-monitor 1.1.1 in Ota0: a new image's first boot: on trial
====================== PANIC ======================
panicked at lab-monitor/src/bin/lab_monitor_broken.rs:33:24:
index out of bounds: the len is 3 but the index is 3
...
panic: written down; restarting
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 3 after a Software reset: a panic 39 ms into boot 2
ota: lab-monitor 1.1.1 in Ota0: an image on trial did not confirm itself: rolling back
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 4 after a Software reset: the firmware restarted itself
ota: lab-monitor 1.1.0 in Ota1: back on the previous image after a rollback
ota: 1.1.1 failed its trial; it will not be taken again
...
ota: no update: 1.1.1 was installed before and rolled back
```

The 1.1.0 image is 1,444,752 bytes on the S3 and 1,486,064 on the S31, in 3 MiB slots;
the download and its check take 2.8 s and 2.3 s of emulated time. The broken image
panics 39 ms into its first boot, before it could claim itself, so the next boot finds
a trial that did not end, rolls back, and remembers the version it refused.

The status ring would show cyan while an update is on trial, but only between the
link coming up and the confirmation; the sensors have answered by then, so the trial
ends in the same millisecond and the ring goes from blue to green.

### Cutting the power around the activation

The test that matters most cuts the power at the moments when each write lands, and
on each side of them. It needs to know those moments to the microsecond, and finds
them from the flash a cut leaves behind:

```rust
/// Where the update's two partitions are in the flash: the marker's sector,
/// and the second entry of the OTA data, which the first update writes.
const MARKER: usize = 0x62_0000;
const SECOND_ENTRY: usize = 0xe000;
/// An entry's sequence number, then its state 24 bytes on; `New` is 0.
const SELECTED_SEQ: u32 = 2;
const NEW: u32 = 0;

/// How far the update had got when the power went off, read from the flash
/// the cut left behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Moment {
    /// No marker yet: the image is still being checked.
    Before,
    /// The marker is written; the OTA data still selects the old slot: the
    /// new slot's entry is not written yet, or is erased for a moment to be
    /// written again.
    Marked,
    /// The OTA data selects the new slot, whose state is not written yet:
    /// the window the marker closes.
    Window,
    /// The new slot is selected, and `New`.
    Activated,
}

impl Moment {
    const ALL: [Self; 4] = [Self::Before, Self::Marked, Self::Window, Self::Activated];

    fn of(flash: &FlashImage) -> Self {
        let word = |at: usize| {
            flash
                .get(at..at + 4)
                .and_then(|bytes| bytes.try_into().ok())
                .map_or(u32::MAX, u32::from_le_bytes)
        };
        let marked = flash.get(MARKER..MARKER + 4) == Some(b"LMup".as_slice());
        match (marked, word(SECOND_ENTRY), word(SECOND_ENTRY + 24)) {
            (false, ..) => Self::Before,
            (true, SELECTED_SEQ, NEW) => Self::Activated,
            (true, SELECTED_SEQ, _) => Self::Window,
            (true, ..) => Self::Marked,
        }
    }

    /// The first line of the next boot about the slots: the old version as
    /// it was, or the new one on trial.
    fn next_boot(self) -> &'static str {
        match self {
            Self::Before | Self::Marked => {
                "ota: lab-monitor 1.0.0 in Ota0: a confirmed image"
            }
            Self::Window | Self::Activated => {
                "ota: lab-monitor 1.1.0 in Ota1: a new image's first boot: on trial"
            }
        }
    }
}
```

One run finds when the line about the read-back reaches the console and when the device
restarts. The line is printed before the marker is written, but the program goes on
while the console's bytes make their way out, so the two can reach the harness in either
order: in the runs below the line arrives 96 µs after the marker lands on the S3 and
16 µs before it on the S31. A line that comes after the marker is why the first version
of the test, which started its search at the line, found the marker already there, so
the search now starts 10 ms earlier, and the test checks that a cut there finds nothing
written. Between the two, a bisection finds the first microsecond at which the marker
has landed, and the first at which the state has, each probe a run from power-on that
the harness cuts with `power_off`. A bisection needs an answer that changes once, and
the window does not give one: the state's write erases the entry before it programs it,
and the blank entry reads as `Marked` again. So the test steps back from the state 8 µs
at a time until a cut lands inside the window, and bisects from there for where the
sequence number opens it and where the erase closes it. Then it cuts at each of those
four moments, one microsecond before each, and through the window, boots from what each
cut left, and checks the first line about the slots:

```rust
#[test]
fn a_power_cut_around_the_activation_starts_the_old_version_or_the_new_on_trial()
-> Result<(), Box<dyn Error>> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "lab-monitor", "lab_monitor")?;
        let v2 = app_image(&Firmware::build(chip, "lab-monitor", "lab_monitor_v2")?);
        let (air, _) = serving(&v2);
        // After a cut, a server with nothing newer than 1.0.0: each boot shows
        // what the cut left, and installs nothing over it.
        let (quiet, _) = serving(&app_image(&firmware));

        // One run finds the activation: around the line that says the image
        // was read back, which reaches the console just before or just after
        // the marker is written, and before the restart.
        let mut sim = boot(&firmware, &air, None)?;
        let read_back = sim.run_until_console("read back", seconds(60))?;
        let restart = sim.run_until_console("selected; restarting", seconds(5))?;
        let before = read_back - Duration::from_millis(10);
        let untouched = Moment::of(&cut(&firmware, &air, before)?);
        assert_eq!(untouched, Moment::Before, "{chip}");

        // The marker and the state `New` land once and stay: a bisection
        // finds each to the microsecond.
        let marked =
            first_cut(&firmware, &air, (before, restart), |m| m >= Moment::Marked)?;
        let activated = first_cut(&firmware, &air, (marked, restart), |m| {
            m == Moment::Activated
        })?;

        // The window does not stay: the state's write erases the entry first,
        // which reads as `Marked` again. Cuts 8 µs apart, back from the state,
        // find one inside the window; two more bisections find where the
        // sequence number opens it and where the erase closes it.
        let micros = Duration::from_micros;
        let mut inside = activated;
        loop {
            inside -= micros(8);
            assert!(inside > marked, "{chip}: no window before {activated:?}");
            if Moment::of(&cut(&firmware, &air, inside)?) == Moment::Window {
                break;
            }
        }
        let opens =
            first_cut(&firmware, &air, (marked, inside), |m| m >= Moment::Window)?;
        let erased = first_cut(&firmware, &air, (inside, activated), |m| {
            m != Moment::Window
        })?;
        let firsts = [marked, opens, erased, activated];
        eprintln!(
            "{chip}: read back {read_back:?}, writes land at {firsts:?}, restart {restart:?}"
        );

        // Cuts on each side of each change, and through the window.
        let mut cuts = vec![before, read_back, restart];
        for first in firsts {
            cuts.extend([first - micros(1), first]);
        }
        let step = ((erased - opens) / 4).max(micros(1));
        cuts.extend((1..4).map(|i| opens + step * i).filter(|&at| at < erased));
        cuts.sort();
        cuts.dedup();

        let mut seen = Vec::new();
        for at in cuts {
            let flash = cut(&firmware, &air, at)?;
            let moment = Moment::of(&flash);
            let mut sim = boot(&firmware, &quiet, Some(flash))?;
            sim.run_until_console("ota: no update", seconds(30))?;
            eprintln!("{chip}: cut at {at:?}: {moment:?}");
            assert_in_order(&sim, &[moment.next_boot()]);
            if moment >= Moment::Window {
                assert_in_order(
                    &sim,
                    &["ota: online, sensors started: 1.1.0 confirmed"],
                );
            }
            seen.push(moment);
        }
        // Every moment was cut into, the window too.
        for moment in Moment::ALL {
            assert!(
                seen.contains(&moment),
                "{chip}: no cut at {moment:?}: {seen:?}"
            );
        }
    }
    Ok(())
}
```

On the S3 it prints what it found and where it cut:

```text
s3: read back 4.031010262s, writes land at [4.030913995s, 4.031228003s, 4.031288885s, 4.031319885s], restart 4.031556395s
s3: cut at 4.021010262s: Before
s3: cut at 4.030912995s: Before
s3: cut at 4.030913995s: Marked
s3: cut at 4.031010262s: Marked
s3: cut at 4.031227003s: Marked
s3: cut at 4.031228003s: Window
s3: cut at 4.031243223s: Window
s3: cut at 4.031258443s: Window
s3: cut at 4.031273663s: Window
s3: cut at 4.031287885s: Window
s3: cut at 4.031288885s: Marked
s3: cut at 4.031318885s: Marked
s3: cut at 4.031319885s: Activated
s3: cut at 4.031556395s: Activated
```

The marker lands 96 µs before the read-back line reaches the console, the new sequence
number 314 µs after the marker, the erase before the state's write 61 µs after that, and
the state `New` 31 µs after the erase; the restart follows 237 µs later. On the S31 the
marker, the sequence number, the erase and the state land at 3.341533 s, 3.341766 s,
3.341819 s and 3.341844 s: a window of 53 µs. Every one of the fourteen cuts on each
chip booted as `next_boot` says: the old version, confirmed, after a cut that found the
old slot selected, and 1.1.0 on trial, then confirmed, after a cut that found the new
one selected. Without the marker, the cuts inside the window would have started 1.1.0 as
a settled image, which `lab-core`'s host test shows on its model of the flash.

Two cuts after the sequence number read as `Marked`: the one at the erase, and the one
a microsecond before the state lands. Each write rewrites its entry's sector, erasing it
first, and a cut between the erase and the programming leaves the entry blank, as it
leaves it one microsecond before the sequence number lands. The bootloader then takes
the other entry, the old
slot runs, the boot clears a marker for a slot that is not selected, and the update
comes again from the server. A blank entry is the bootloader's case, not the marker's,
and it is safe because ESP-IDF's format keeps two entries for exactly this.

The whole test takes about 40 minutes, nearly all of it in the search's runs from
power-on, and most of them on the S31: esp32sim is slow to emulate esp-hal's flash
driver there, since each time the driver turns the cache off or on, the emulator marks
every page of the PSRAM as possibly changed code. It is the slowest test in the book,
and the one that says the most about a product that will be updated in the field.

## The watchdog, the crash record and safe mode

On the S3, `lab_monitor_faults` plants a fault per boot, eight seconds in, as Chapter
23's recovery program did, but in the product's own tasks:

```rust
fn faults(boot: u32) -> Option<(Task, Fault)> {
    match boot {
        1 => Some((Task::Sensors, Fault::Hang)),
        2 => Some((Task::Display, Fault::Spin)),
        3 => Some((Task::Sensors, Fault::Panic)),
        _ => None,
    }
}
```

```rust
/// Runs the fault planted in `task`, once its time has come: a spin or a
/// panic here. A hang is the caller's to do, since only a task can await
/// forever: this returns it.
pub fn fault_point(task: Task) -> Option<Fault> {
    let planted = [Fault::Hang, Fault::Spin, Fault::Panic]
        .into_iter()
        .find(|&fault| PLANTED[1].load(Ordering::Relaxed) == u8::from(fault))
        .filter(|_| PLANTED[0].load(Ordering::Relaxed) == u8::from(task))
        .filter(|_| kept::uptime_ms() >= FAULT_AT_MS)?;
    PLANTED[0].store(0, Ordering::Relaxed);
    println!("faults: the {task} task goes wrong: {planted:?}");
    match planted {
        Fault::Hang => return Some(Fault::Hang),
        Fault::Spin => loop {
            core::hint::spin_loop();
        },
        Fault::Panic => {
            let reading: Option<u16> = core::hint::black_box(None);
            let _ = reading.expect("the lab task found no reading");
        }
    }
    None
}
```

`ch25_recovery.rs` boots it on the lab board and waits for safe mode:

```text
faults: the sensors task goes wrong: Hang
supervisor: the sensors task has been silent for 1139 ms (its limit is 1000 ms); the watchdog is no longer fed
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 2 after a Watchdog reset: the sensors task stopped reporting 8951 ms into boot 1
...
faults: the display task goes wrong: Spin
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 3 after a Watchdog reset: the watchdog reset the chip; the display task was the last to start a step
...
faults: the sensors task goes wrong: Panic
====================== PANIC ======================
panicked at lab-monitor/src/app.rs:121:29:
the lab task found no reading
...
panic: written down; restarting
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 4 after a Software reset: the sensors task panicked 8062 ms into boot 3
start: 3 crashes in a row: safe mode, sensors off, waiting for an update
ota: lab-monitor 1.0.0 in Ota0: a confirmed image
settings: alarm 10.00 to 30.00 C, report every 10 s, brightness 80 %
memory: 65536 bytes of internal heap free before the tasks
status: magenta: safe mode
board: touch GT911, firmware 4192
sensors: off in safe mode
speaker: es8311 ready, 16 kHz
link: online at 10.0.2.15 after 1200 ms
supervisor: watching 1 task
```

Chapter 23's `Task` calls the lab task `Sensors`, so the lines name it the sensors
task. The hang is the supervisor's case: the lab task falls silent, the supervisor
notices after 1,139 ms against a limit of 1 s and stops feeding the watchdog. The spin
leaves no supervisor line, because the display spins on the thread-mode executor,
where the supervisor runs too; nothing feeds the watchdog, it resets the chip, and the
breadcrumb names the last task to start a step. The panic is written down by the panic
handler itself.

The breadcrumb needed one change to Chapter 23's `kept` module. It survives a reset,
and in the update test the broken 1.1.1, which panics 39 ms into its first boot before
any task has started a step, was first reported as "the display task panicked": the
breadcrumb was the previous boot's. `kept::clear_step` now forgets it once the boot
has read the record, so a crash before the tasks start blames none, as the update's
run shows ("a panic 39 ms into boot 2").

Each restart writes down why, the next boot prints it, and the third crash in a row
starts safe mode: the sensors off, the ring magenta, the network and the updater on,
waiting for a version that works.

> [!NOTE]
> **S31:** the faults program is built for the S3 only. In esp32sim 0.5.0 the S31's
> RTC watchdog does not count and a reset clears its LP memory (Trial T8), so the hang
> would last forever and the crash record would not survive. The supervisor and the
> crash record are the same code on both chips, and the S31's product runs them; only
> this test cannot. The S31's update run shows the same loss: after each reset it prints
> "start: 1 after a Software reset: an unknown reset", with no count and no record.

## Testing the product

Most of the product is tested without a chip. In the firmware workspace, `cargo
+stable test -p lab-core -p lab-drivers` runs 31 tests on the host. `lab-core` has 21
beside its code (the alarms at the saved limit and with a sensor missing, a new limit
checked and saved, the status's order of urgency, a chime per event, the tilt's
thresholds, the samples' rounding, each board's extras on the carrier's bus, the marker
written, damaged and erased) and four in `tests/power_cut.rs`, which model the OTA data
and the marker as a list of flash states, cut after every write of every activation,
from fresh flash and after earlier updates and rollbacks, and check each next boot with
and without the marker: with it, every cut starts the old version or the new one on
trial; without it, the test finds the window. `lab-drivers` has six, against the
ES8311's and the MPU-6500's registers. In the host workspace, `lab-board` has ten,
among them the ring taken from the RMT's frames on its pin and the product's extras on
the Waveshare board only.

The emulated tests run each program on both chips, unless the table at the start says
otherwise, through `Firmware::build` and the lab board:

| Test | File | What it checks |
| --- | --- | --- |
| `the_lab_monitor_starts_and_reports_on_both_chips` | `ch25_lab_monitor.rs` | the start-up against a golden file per chip; the first report on the broker; the tilt on the S3 |
| `a_day_in_the_lab_raises_and_clears_the_alarms` | `ch25_lab_monitor.rs` | the day above, its golden file, the chime, the LEDs, the broker's retained messages, the panels |
| `the_page_changes_the_settings_on_both_chips` | `ch25_lab_monitor.rs` | the configuration page, the form, the settings read back, the live view, the broker's retained settings, and the new limit in the flash after a power cut |
| `an_update_is_confirmed_and_a_broken_one_rolled_back` | `ch25_updates.rs` | an update and a rollback |
| `a_power_cut_around_the_activation_starts_the_old_version_or_the_new_on_trial` | `ch25_updates.rs` | the marker: cuts at each write of the activation, on each side, and through the window |
| `three_faults_in_a_row_end_in_safe_mode_on_the_s3` | `ch25_recovery.rs` | the supervisor, the crash record, safe mode |

`tools/run_examples.py` runs `lab_monitor` on the plain carriers, with neither the
sensor board nor the broker, and checks it against the golden files beside the crate.
The product must carry on without them, and does, here on the S3 (`lab_monitor-s3.txt`):

```text
lab-monitor: waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), 12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE
start: 1 after a PowerOn reset: the power came on
ota: lab-monitor 1.0.0 in Ota0: a confirmed image
settings: alarm 10.00 to 30.00 C, report every 10 s, brightness 80 %
memory: 65536 bytes of internal heap free before the tasks
board: touch GT911, firmware 4192
aht20 at 0x38: missing
bmp280 at 0x76: missing
ina226 at 0x41: missing
tcs34725 at 0x29: missing
amg8833 at 0x68: missing
tilt: mpu6500 at 0x69: I²C bus: The device did not acknowledge its address
no sensors: is the sensor board plugged in?
speaker: es8311 ready, 16 kHz
status: blue: offline
link: online at 10.0.2.15 after 1200 ms
supervisor: watching 2 tasks
```

The build-only programs are built for their chips, `lab_monitor_ble` with the `ble`
feature: `run_examples.py`'s `build-only` directive takes `features=`, which it
adds to the chip's.

> [!NOTE]
> **Emulator:** a board of your own is called at every tick of the emulated chip's
> clock, when it says it uses GPIO edges, as `lab-board` must for its sensors' clock. In
> the host workspace's dev profile, `lab-board` and `sim-harness` (into which the
> emulator's main loop is compiled, since it is generic over the chip) were built
> without optimization, and the product on the lab board took 8.4 s of wall time per
> emulated second, thirteen times as long as on the plain board. `code/host/Cargo.toml`
> therefore builds both with `opt-level = 3`, and `ch25_lab_monitor`, all three tests on
> both chips, takes about 32 s.

## Running it in the browser

esp32sim's page runs its built-in boards only, so it can show the Lab Monitor on the
plain `waveshare-lcd4b` or `mosaico`, where it starts without its sensor board, says
so, and carries on, as the golden files of `run_examples.py` show. It cannot show the
product on `lab-board`: that needs the harness, or `lab-board` upstream in esp32sim.
The book publishes no links to its images, so load the product by hand, as Appendix E
describes: `tools/fw.py s3 parts -p lab-monitor --bin lab_monitor` (or `s31`) cuts the
image into the page's three files. Keep the board's own 16 MB of flash in the page's
form, since this partition table ends at 6.1 MiB.

## Two chips, two dialects: a review

| Concern | ESP32-S3 | ESP32-S31 | Chapter |
| --- | --- | --- | --- |
| Toolchain | `esp-1.100`, `build-std` | stable Rust | 1, Appendix A |
| Panel | ST7701S over LCD_CAM RGB, framebuffer in PSRAM | CO5300 over quad SPI, TE | 14 |
| LVGL | oxivgl, strips copied into the framebuffer | oxivgl, strips straight to the CO5300 | 16, 17 |
| Face | Chapter 17's dashboard (square) | a round face | 17, this chapter |
| Status ring | on the panel, and 12 WS2812s on the RMT | on the panel | 12 |
| Alarm sound | ES8311 codec on I2S0 | none: esp-hal 1.3's I²S driver not yet tried | 13 |
| Tilt | MPU-6500 at 0x69 | none in the product | this chapter |
| Bluetooth LE | `lab_monitor_ble`, board only (T6) | no: esp-radio has it since 1.0.0-rc.0, esp32sim does not | 20 |
| Configuration page | picoserve, two connections, emulated | the same, emulated | 19, this chapter |
| Watchdog, crash record, safe mode | emulated (T8) | same code; not testable in esp32sim (T8) | 23 |
| Updates with the marker | emulated | emulated | 23, this chapter |
| Cores | one, for RAM | one, because two hung in esp32sim | 22, this chapter |
| Heap | 64 KiB in the bootloader's RAM | 64 + 16 KiB | 8, this chapter |
| Main stack | 26.3 KiB, what main RAM leaves with the page (5.5 KiB never touched) | 141.9 KiB | 8, this chapter |
| Sleep | not used; deep sleep emulated, light sleep board only (T8) | not used; esp-hal 1.3's driver not yet tried | 23 |

What the S3 build adds, beyond the S31's: the chime through the ES8311 with its I²C
bring-up, captured by `Sim::audio`; the LED ring on the RMT, read by `Sim::leds`; the
tilt sensor on the dashboard; and the Bluetooth LE build. Both builds serve the
configuration page beside MQTT. On the S3 it costs about 9.3 KiB of a main stack that
has 26.3 KiB left, and fits only with two server tasks and smaller buffers than
Chapter 19's; on the S31, whose stack is five times larger, it is the same code. What
remains impossible on the S3, at the book's versions:

- **Bluetooth LE in the emulator.** esp32sim's controller model wants ESP-IDF's
  symbols, and esp-radio's blob then spins (Trial T6); the service is tested on the
  host (Chapter 20) and built here, for a board.
- **The codec's effect.** The ES8311 model answers its identity and nothing more, so
  a wrong register value would pass; only a board's speaker tells.
- **Light sleep.** The emulated S3 wakes from deep sleep on its RTC timer (Chapter 23),
  but never from light sleep (T8). The Lab Monitor, which runs from mains, uses
  neither.
- **The second core.** On the S3 the reason is RAM: a second core's stack did not fit
  beside LVGL's pool and esp-radio's statics (the hang inside esp-rtos was the S31's).
  Exercise 5 tries again now that the heap has left main RAM.

The S31 keeps the reduced set mostly by necessity. esp-hal 1.3.0 has an I²S driver for
it, but the book has not yet tried it against esp32sim's model
(Chapter 13), so no chime; its RMT has no esp32sim model (Trial T11), so a WS2812 ring
would go out as Chapter 12's SPI bit stream, which `lab-board` does not decode
(Exercise 3). Two gaps are choices: the Mosaico's haptic motor is a plain GPIO that the
product leaves for a board ("On a board" below), and the Mosaico already has an IMU,
the BMI270, at the 0x69 the S3 product gives its MPU-6500, so a tilt line there would
read the BMI270, on a round face with no room for it.

## Putting it together: a Lab Monitor from power-on

What happens after power-on, on either chip:

1. `app::run` brings up esp-hal at the highest CPU clock, gives the heap the RAM the
   board names, and starts esp-rtos.
2. Chapter 23's boot record says how the last run ended; three crashes in a row start
   safe mode.
3. The flash's one owner reads the slots and the marker, and settles them: an update
   on trial claims itself and runs its self-test, a failed trial rolls back, an
   activation the power cut short is finished.
4. Chapter 21's settings and log come up, and the boot is logged.
5. The tasks start: the lab task, the keeper, Wi-Fi and MQTT, the configuration
   page's two servers, the updater, the guard that starts the supervisor once the
   panel has drawn and the link is up, and the timer that forgives the crashes after a
   stable minute.
6. The board's task starts on its interrupt executor, and LVGL runs the view on the
   main task for good.

The same image then keeps the lab: a sample a second through the alarms, every alarm
on the panel, the ring, the speaker, the log and MQTT, a new limit from MQTT or the
page saved and announced once, the readings live in a browser, an update checked,
tried and confirmed or rolled back.

## On a board

> [!NOTE]
> **On a board:** the Waveshare ESP32-S3-Touch-LCD-4B and the ESP-Mosaico are real
> boards; the sensor board is a set of breakouts wired to each board's I²C bus at the
> addresses `lab-board` uses, the MPU-6500 with its AD0 pin high, and the WS2812 ring on
> GPIO 15 with its own 5 V supply and a level shifter. Check that GPIO 15 is free on
> your revision of the Waveshare board, and that the ES8311's register values give a
> sound you can hear: the emulator does not model them. On the Mosaico, a product would
> add sound through esp-hal's I²S driver for the S31, once it has been tried (Chapter
> 13's chimes need no change), and a pulse on the vibration motor, a plain GPIO, for an
> alarm (Chapter 12's motor code). Open the configuration page from a browser on the
> lab's network and check that the browser's request fits picoserve's 1 KiB, and measure
> the S3's main stack again with the page open. Chapter 26's checklist covers the rest,
> from strapping pins to the stack's guard.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), which has none
> of the product's parts, `lab_monitor` first started in safe mode, as "start: 5 after
> a Other reset" with "3 crashes in a row", though it had not crashed. Writing the
> flash does not power the chip down, and espflash's reset through the USB port is not
> a power-on, so RTC fast memory still held the boot history and crash record that
> `ch23_watchdog_recovery` (Chapter 23), run earlier that day, had left in the same
> block, magic number and CRC included. After any reset but a power-on, the boot logic
> trusts that block, and so the Lab Monitor took the other program's four boots for its
> own. In safe mode it found no panel (`board: panel: I²C: The acknowledgment check
> failed`) and went on without it, joined a home router's network after 1,658 ms
> (1,200 in esp32sim), set its clock at 1,760 ms, said once that the broker's name
> `localhost` has no address, the fix the board's first runs led to (Chapter 19), and
> found no update; its supervisor watched no task, since safe mode turns the sensors
> off and the panel was missing. After a reset by the EN line through the board's UART
> bridge, which the chip reports as a power-on, it started as a fresh product does:
> its first lines were lost while the USB port came back, its first join failed
> (`AuthenticationExpired`) and the second got it online after 5,325 ms, its clock was
> set at 5,390 ms, the same line about the broker followed, and its supervisor watched
> one task, the lab task, where the emulated run, with a panel, watches two. To start
> a board clean after another program, power it on ("Working with the board" in
> Appendix I). Chapter 26's "The Lab Monitor on a board" lists the checks that wait
> for the real boards.

## Common pitfalls

- **A main stack that is what is left over.** On the S3 the main stack is the end of
  main RAM after the statics, and a heap there shrinks it without a word. An overflow
  writes over whatever the linker put below it; in the Lab Monitor that was Wi-Fi's
  state, and the crash appeared in the supplicant. Check `_stack_end` and the symbols
  below it with `nm -n`, and keep the heap out of main RAM when LVGL draws on that
  stack.
- **A supervisor that starts too early.** WPA2's key derivation holds the core for half
  a second, longer than the display's limit. Start the supervisor when the start-up is
  over, not when the first task is up.
- **A long loop in an async function.** A synchronous loop over 1.4 MiB of flash is
  600 ms with no `.await`, and every task on the same executor misses its heartbeat.
  Yield inside it.
- **Server tasks counted as code.** A picoserve task's buffers and state are a static
  future in main RAM, and on the S3 every byte of it comes out of the main stack.
  Count a task with `nm` before adding it, and measure the stack after.
- **The second core for free.** It costs a stack in internal RAM, and on the emulated
  S31 it hung beside esp-radio. Measure what one core leaves before reaching for two.
- **Settings sent with every state change.** Retained messages are for what changed;
  separate the settings from the alarms that share a state type.
- **An unoptimized board model.** A `BoardModel` that uses GPIO edges runs at every
  tick; build it with optimization even in tests.
- **A reading stamped when it is sent.** A report that waits out a lost session goes
  out later with the wrong time; stamp it when it is measured (Exercise 6).
- **A search that starts at a console line.** A line can reach the harness after the
  write that follows it in the program; start a search for a moment a little earlier,
  and check that the start is before it.
- **Flash size from espflash's default.** A partition table past 4 MiB needs
  `--flash-size` on the merged image, or espflash refuses it.

## Summary

The Lab Monitor is one firmware for two chips: `lab-core` decides, `lab-drivers` talks
to the parts, `lab-ui` draws, a board-support crate per board maps it all onto pins
and peripherals, and one Cargo feature picks the board. What a board has is data, so
the logic and the UI hold no board `cfg`.

Combining the chapters found what none of them could alone. The task map runs on one
core, because two hung on the emulated S31 and did not fit the S3's RAM. The S3's heap
moved out of main RAM, because LVGL's stack overflowed into Wi-Fi's state. The
supervisor starts after the first join, because WPA2's key derivation holds the core for
515 ms, and the updater yields while it checks an image. The update's activation is safe
against a power cut at any microsecond, because a marker written first makes the new
slot `New` whatever the OTA data's state, and a test finds and cuts at every write.
Chapter 19's configuration page joins MQTT as a second way to the same settings, through
the same channel to the lab task, which checks, saves and announces a change whichever
way it came; two server tasks with half of Chapter 19's buffers each keep the S3's main
stack 5.5 KiB beyond the deepest point the emulated runs reached. The S3 build is as
full as the emulator allows, with a codec, an LED ring, a tilt sensor and the page, and
the S31 build does what its HAL allows, page included.

## Exercises

1. **Acknowledge from the network.** Add a `set/ack` command that acknowledges the
   newest alarm, so a dashboard can silence the ring.
   *Hint:* `Command::Acknowledge` exists, and `Monitor::apply` already handles it;
   `ch19_protocols_logic::settings::command` refuses a setting it does not know, so
   `ack` needs a case there or in `lab-monitor`'s topics before it. Extend the day test
   to publish it after the first alarm and check that the S3's LEDs turn orange.

2. **Store the derived key.** Make the S3 join without the half-second derivation.
   *Hint:* derive the PMK once with PBKDF2-HMAC-SHA1 (4,096 rounds, the SSID as the
   salt), keep it in the settings, and pass it as a 64-character hexadecimal password.
   Read how esp-radio's `StationConfig` and `Password` pass it on, and measure the join
   with `--profile`, as this chapter did.

3. **A ring for the Mosaico.** Give the S31 product Chapter 12's ring as an SPI bit
   stream on a free pin, and teach `lab-board` to decode it.
   *Hint:* the board's `spi_tx` sees the bytes; each WS2812 bit is a pattern of SPI
   bits, so the decoder is Chapter 12's encoder backwards. `Extras` takes the ring;
   `LabBoard::with_extras` must stop refusing it on the Mosaico.

4. **Measure the stack.** Make an overflow like this chapter's visible in the emulator,
   where esp-hal's guard cannot fire: fill the main stack with a pattern at start-up,
   and print the deepest point it reached every minute.
   *Hint:* `_stack_end` and `_stack_start` are linker symbols; declare them as `extern
   "C"` statics and take their addresses. Find the stack pointer from a local in a plain
   function called from `main`: a local of the async `main` lives in its task's future,
   a static, not on the stack. Run the day in the lab and compare the S3 before and
   after the heap moved, and with the configuration page against the figure in its
   section.

5. **The second core, again.** Now that the S3's heap is out of main RAM, move the
   board's task to core 1 on the S3 and see whether it fits and runs.
   *Hint:* Chapter 22's `esp_rtos::start_second_core` takes a stack in internal RAM,
   and the main stack shrinks by as much. Run the measurement of Exercise 4 first, and
   keep the interrupt executor on the core whose interrupts it uses.

6. **Stamp a report when it is measured.** A report that waited out a lost session
   carries the time it was sent. Send the sample's time with its values.
   *Hint:* the lab task knows the uptime of each sample; put it in what goes through
   `REPORTS`, and let `net.rs` turn it into wall-clock time with the same `clock.at`.
   The day test can then check that the late report's time is its sample's, not the
   rejoin's.

7. **A password for the form.** The page changes the settings for anyone on the lab's
   network. Make the form need a password, and leave reading open.
   *Hint:* add a `password` field to the form's type, compare it with one set at build
   time, as `lab-monitor`'s `settings` module sets the broker (`option_env!`), and
   answer 403 when it is wrong; the page needs a password box. The page's test can post
   the form once without it and check that the limit did not change. A password sent
   over plain HTTP is readable on the network, so say in the page what it protects
   against: a mistake, not an attacker.
