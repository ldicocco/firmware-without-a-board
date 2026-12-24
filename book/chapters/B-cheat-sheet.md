# Appendix B · esp-hal and Embassy Cheat Sheet

This appendix collects the APIs the book uses, grouped the way you reach for them while
writing firmware: setting up a crate, starting the chip, pins, time, the scheduler,
tasks and their messages, memory, the console, the buses and DMA, then the chapters'
own subjects (displays, touch, LVGL, sound, the network, storage, robustness), the
emulator as a test bench and as a library, the application descriptor, and a board on
your desk. Each entry names the type or function, shows its shape, and says where the
book explains it.

Every name here was checked against the crate sources, on 7 December 2026 for the core
crates and on 8 December 2026 for the later chapters' sections, brought to the esp-hal
1.3 release on 16 December 2026, and checked again on 23 December 2026 against these
versions: esp-hal 1.3.0, esp-rtos 0.5.0, esp-alloc 0.12.0, esp-println 0.19.0,
esp-backtrace 0.21.0, esp-bootloader-esp-idf 0.7.0, embassy-executor 0.10.0,
embassy-time 0.5.2, embassy-sync 0.8.0, embassy-futures 0.1.2, embassy-embedded-hal
0.6.0 and static_cell 2.1.1; oxivgl 0.9.2, esp-radio 1.0.0-rc.0, embassy-net 0.9.1,
edge-dhcp 0.8.1 and the other crates of Chapters 19 to 21; esp32sim's library at 0.5.0;
and the book's own `sim-harness` and `lab-board`. The code fences are fragments, marked
`rust,ignore`: they show the shape of a call, not a program that compiles on its own.
The chapters' programs are the compiled versions.

Two labels recur. **unstable** means the item needs esp-hal's `unstable` feature, which
the book enables for every crate (Chapter 1). **S31** marks a place where the ESP32-S31
differs from the ESP32-S3.

## Building and running

`tools/fw.py` builds a program for one chip, turns it into a flash image and boots it in
esp32sim (Appendix A explains each step):

```sh
tools/fw.py s3  build -p ch01-hello --bin ch01_hello
tools/fw.py s31 image -p ch01-hello --bin ch01_hello
tools/fw.py s3  run   -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
tools/fw.py s31 run   -p t1-embassy --bin t1_embassy --debug -- --max-seconds 2
```

Everything after `--` goes to esp32sim. `--debug` builds the dev profile instead of
release. What the script runs for each chip:

| Step | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| build | `cargo +esp-1.100 build --target xtensa-esp32s3-none-elf -Zbuild-std=core,alloc --features s3` | `cargo +stable build --target riscv32imafc-unknown-none-elf --features s31` |
| image | `espflash save-image --chip esp32s3 --merge <elf> <bin>` | `espflash save-image --chip esp32s31 --merge <elf> <bin>` |
| run | `esp32sim --chip s3 --boot rom --rom esp32s3_rev0_rom.elf ...` | `esp32sim --chip s31 --boot rom --rom esp32s31_rev0_rom.elf ...` |

Both runs add `--flash-mb 4 --flash-image <bin> --elf <elf> --console usb`, and
`--board none` unless you pass a `--board` of your own (`--flash-mb 4` is left out when
you give a size or `--board mosaico`). When the crate has a `partitions.csv` beside its
`Cargo.toml`, the image step adds `--partition-table` with it, and `--flash-size` when
the table reaches past 4 MiB (Chapters 21 and 25). Each toolchain builds into its
own target directory, `code/firmware/target/esp-1.100` or `code/firmware/target/stable`.
A chapter's crate is `chNN-<slug>` and its programs are `chNN_<name>`; the names are in
each chapter's examples.

Every check at once: each program on its chips against its golden file, then the host
tests of the chip-independent crates and of `code/host` (Chapter 10):

```sh
python3 tools/run_examples.py --tests          # --only ch10, --chip s31, --bless
cd code/firmware && cargo +stable test -p ch10-testing-logic
cd code/host && cargo +stable test -p firmware-tests --test ch10_alarm
cd code/host && SIM_BLESS=1 cargo +stable test  # rewrite the tests' golden files
```

Two more actions of `fw.py` (Chapter 26 and Appendices E and I), and the board's
counterpart of `run_examples.py`:

```sh
tools/fw.py s3  flash -p ch01-hello --bin ch01_hello                  # to a board, then its monitor
tools/fw.py s31 flash -p lab-monitor --bin lab_monitor -- --port /dev/ttyACM0
tools/fw.py s3  flash -p lab-monitor --bin lab_monitor_ble --features ble
tools/fw.py s3  parts -p ch01-hello --bin ch01_hello                  # for esp32sim's browser page
tools/board_run.py s3 --port PORT --only ch21                        # on a board and in esp32sim, compared
```

`flash` builds the program as `run` does and runs `espflash flash --monitor` with the
crate's `partitions.csv`, so the board gets the layout the emulator booted; arguments
after `--` go to espflash. `parts` cuts the merged image into `bootloader.bin`,
`partition-table.bin` and `app.bin`, in a folder beside the image, the three files the
browser page's form takes. The same flash without `fw.py`, for a program already
built:

```sh
espflash flash --monitor --chip esp32s3 code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch01_hello
```

## Crate setup and the chip feature

The firmware workspace pins one tested set of versions:

```toml
# One tested combination (Trial T1, 7 December 2026). Every Espressif crate
# needs the chip as a feature, which each firmware crate sets through its
# `s3` and `s31` features.
[workspace.dependencies]
esp-hal = { version = "~1.3.0", features = ["unstable"] }
esp-rtos = { version = "0.5.0", features = ["embassy"] }
esp-bootloader-esp-idf = "0.7.0"
esp-println = "0.19.0"
esp-backtrace = { version = "0.21.0", features = ["panic-handler", "println"] }
esp-alloc = "0.12.0"
embassy-executor = "0.10.0"
embassy-time = "0.5.2"
embassy-sync = "0.8.0"
embassy-futures = "0.1.2"
embassy-embedded-hal = "0.6.0"
critical-section = "1.2.0"
static_cell = "2.1.1"
heapless = "0.9.4"
allocator-api2 = { version = "0.3.1", default-features = false, features = ["alloc"] }
embedded-hal-async = "1.0.0"
log = "0.4.35"
# Sensor drivers (Chapter 9), all async, all on stable Rust.
embedded-aht20 = { version = "0.3.1", features = ["async"] }
edrv-bme280 = "0.1.1"
ina226 = { version = "0.3.0", features = ["async"] }
bq27220-async = "0.1.0"
# `sqrtf` and the other math functions that `core` lacks.
libm = "0.2.16"
# Displays (Chapter 11): a panel driver, drawing, and an SPI device for one bus.
mipidsi = "0.10.0"
embedded-graphics = "0.8.2"
embedded-hal = "1.0.0"
embedded-hal-bus = "0.3.0"
# LVGL 9.5 (Chapters 16 and 17), pinned exactly: oxivgl is pre-1.0 and says it
# is not API-stable. `oxivgl-sys` compiles LVGL's C sources for the chip.
oxivgl = { version = "=0.9.2", default-features = false }
oxivgl-sys = { version = "=0.2.6", default-features = false }
# The network (Chapters 18 and 19). esp-radio wraps Espressif's closed Wi-Fi
# libraries; it is a release candidate, so 1.0.0-rc.0 is pinned exactly. embassy-net
# is the TCP/IP stack on smoltcp, with only the protocols the book uses.
esp-radio = { version = "=1.0.0-rc.0", features = ["wifi"] }
embassy-net = { version = "0.9.1", features = [
    "medium-ethernet",
    "proto-ipv4",
    "dhcpv4",
    "dns",
    "tcp",
    "udp",
] }
embedded-io-async = "0.7.0"
# A DHCP server for the setup access point (Chapter 18), which embassy-net does
# not have: edge-dhcp, on embassy-net through edge-nal-embassy.
edge-dhcp = "0.8.1"
edge-nal = "0.7.0"
edge-nal-embassy = { version = "0.9.1", default-features = false, features = [
    "proto-ipv4",
    "medium-ethernet",
    "udp",
] }
# Application protocols (Chapter 19). Serialization: serde without `std`, and
# three encoders to compare. Pre-1.0 protocol crates are pinned exactly.
serde = { version = "1.0.230", default-features = false, features = ["derive"] }
postcard = { version = "1.2.0", default-features = false }
serde-json-core = { version = "0.7.0", default-features = false, features = ["heapless"] }
serde_json = { version = "1.0.157", default-features = false, features = ["alloc"] }
# An HTTP server with WebSockets, an HTTP client, an MQTT 5 client, TLS 1.3.
picoserve = { version = "=0.21.0", default-features = false, features = ["embassy", "ws"] }
reqwless = { version = "=0.14.0", default-features = false }
# rust-mqtt's `alloc` gives each received packet its own buffer on the heap.
rust-mqtt = { version = "=0.6.0", default-features = false, features = ["v5", "alloc"] }
embedded-tls = { version = "=0.19.0", default-features = false }
# The random numbers embedded-tls asks for, in the trait version it uses.
rand_core = { version = "0.6.4", default-features = false }
# SHA-1 for the WebSocket handshake's accept key, written by hand in Chapter 19.
sha1_smol = "1.0.1"
# Bluetooth LE (Chapter 20). trouble-host is a BLE host in Rust: GAP, L2CAP, ATT
# and GATT over any controller that speaks HCI. 0.7.0 is the release on bt-hci
# 0.9, the HCI types esp-radio's controller uses. Without its central role.
trouble-host = { version = "0.7.0", default-features = false, features = [
    "peripheral",
    "gatt",
    "derive",
    "default-packet-pool",
] }
bt-hci = "0.9.0"
# Storage (Chapter 21). esp-hal's `flash` driver reads, writes and erases the
# flash chip.
# esp-bootloader-esp-idf reads the partition table on top of it (its
# `unstable-hal` feature), and its `embedded-storage` feature gives each
# partition embedded-storage's NOR flash traits. sequential-storage keeps a
# key-value map and a queue on any NOR flash, through the async traits of
# embedded-storage-async (embassy-embedded-hal's `BlockingAsync` adapts the
# blocking flash). The SD card: esp-hal's SDMMC host under the `sdio` crate's
# card, and embedded-sdmmc's FAT on top.
embedded-storage = "0.3.2"
embedded-storage-async = "0.4.2"
sequential-storage = "=8.0.2"
sdio = "0.5.4"
block-device-driver = "0.2.0"
aligned = "0.4.3"
embedded-sdmmc = { version = "0.10.0", default-features = false }
# Two cores and priorities (Chapter 22). p256 is the curve of Chapter 19's TLS
# handshakes, from the crate embedded-tls computes with: here it is the
# handshake's work without the network.
p256 = { version = "0.13.2", default-features = false, features = ["ecdh", "ecdsa"] }
# Power, watchdogs and updates (Chapter 23). SHA-256 in software, to check an
# update image as it arrives, on the host as on the chip.
sha2 = { version = "0.11.3", default-features = false }
# Atomics that esp-hal lets live in RTC memory that a reset keeps
# (`#[esp_hal::ram(unstable(rtc_fast, persistent))]`).
portable-atomic = { version = "1.15.0", default-features = false }
```

Every Espressif crate needs to know the chip, through a Cargo feature named after it
(`esp32s3` or `esp32s31`). Each of the book's crates turns that into one feature of its
own per chip, `s3` and `s31`, which forwards to all of them. This is
`code/firmware/trials/t1-embassy/Cargo.toml`:

```toml
[features]
s3 = [
    "esp-hal/esp32s3",
    "esp-rtos/esp32s3",
    "esp-bootloader-esp-idf/esp32s3",
    "esp-println/esp32s3",
    "esp-backtrace/esp32s3",
    "esp-alloc/esp32s3",
]
s31 = [
    "esp-hal/esp32s31",
    "esp-rtos/esp32s31",
    "esp-bootloader-esp-idf/esp32s31",
    "esp-println/esp32s31",
    "esp-backtrace/esp32s31",
    "esp-alloc/esp32s31",
]
```

A crate that does not use the scheduler or the heap leaves out the `esp-rtos` and
`esp-alloc` lines. The source file then refuses to build with no chip or with both:

```rust
#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");
```

Three more pieces complete a crate:

- **`build.rs`** passes the linker script `linkall.x`, which esp-bootloader-esp-idf
  writes for the chip: `println!("cargo::rustc-link-arg=-Tlinkall.x");`.
- **`code/firmware/.cargo/config.toml`**, shared by the workspace, holds per-target
  `rustflags`: `-nostartfiles` and `--no-warn-rwx-segments` for the S3,
  `force-frame-pointers` for the S31 (so that esp-backtrace can walk the stack), and
  `ESP_LOG = "info"` under `[env]`.
- **No `rust-toolchain.toml`.** It would pin one toolchain for both chips; `fw.py`
  chooses the toolchain instead.

| Crate | Features the book enables | Note |
| --- | --- | --- |
| `esp-hal` | `unstable`, chip | defaults: `rt`, `exception-handler`, `float-save-restore`; also `log-04`, `defmt` |
| `esp-rtos` | `embassy`, chip | add `esp-alloc` and `esp-radio` for Wi-Fi (Chapter 18) |
| `esp-backtrace` | `panic-handler`, `println`, chip | its old `exception-handler` feature is gone; esp-hal has one, on by default |
| `esp-alloc` | chip | the chip feature is mandatory since 0.11; `internal-heap-stats` adds counters |
| `esp-println` | chip (defaults: `auto`, `colors`, `critical-section`) | `log-04` for the `log` crate (`colors` only acts with it), `defmt-espflash` for defmt |
| `embassy-executor` | none | do not enable any `platform-*` feature (esp-rtos's docs say `arch-*`): esp-rtos provides the executor |

## Entry points

Every program starts the same way:

```rust
#![no_std]
#![no_main]

use esp_backtrace as _; // the panic handler
esp_bootloader_esp_idf::esp_app_desc!(); // the descriptor ESP-IDF's bootloader requires
```

A blocking program (Chapters 1–4) uses esp-hal's entry macro. The function never
returns:

```rust
#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    loop {}
}
```

An async program (Chapter 5 onward) uses esp-rtos's macro, which runs `main` as a task
on a thread-mode executor and hands it a `Spawner`:

```rust
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    // start esp-rtos (below) before awaiting any timer
}
```

Both macros come from the same procedural macro crate (`esp-hal-procmacros` 0.24.0);
esp-rtos re-exports it as `esp_rtos::main`.

## `esp_hal::init` and `Config`

```rust
use esp_hal::clock::CpuClock;

let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
let peripherals = esp_hal::init(config); // Peripherals: every peripheral, once
```

- `esp_hal::init(config: Config) -> Peripherals` sets up the clocks, turns off the
  watchdogs the ROM and bootloader left running, and returns the peripheral singletons.
  Call it once (Chapter 3).
- `Config` is `#[non_exhaustive]`: start from `Config::default()` and use `with_*`
  methods. With `unstable`, `with_cpu_clock` also accepts a `ClockConfig`.
- `CpuClock::max()` is 240 MHz on the S3 and **320 MHz on the S31**.
- `esp_hal::chip!()` expands to the chip's name as a string, `"esp32s3"` or
  `"esp32s31"`.
- Fields of `Peripherals` are named after the hardware: `GPIO0`…, `IO_MUX`, `TIMG0`,
  `TIMG1`, `SYSTIMER`, `I2C0`, `I2C1`, `SPI2`, `SPI3`, `DMA_CH0`, `FROM_CPU_INTR2` and
  `FROM_CPU_INTR3` (on the S31 also `FROM_CPU_INTR0` and `FROM_CPU_INTR1`), `CPU_CTRL`,
  `FLASH`, `PSRAM`, `LPWR`, `WIFI`. Each is a value with a lifetime,
  such as `GPIO2<'static>`; `reborrow()` lends one out for a shorter time and gives it
  back when the borrower is dropped.

> [!NOTE]
> **S31:** the peripheral set differs. esp-hal 1.3.0 has no LEDC or MCPWM driver for
> the S31; it drives the S31's I²S, PCNT, LCD_CAM (RGB panels and camera), PARL_IO,
> sleep, temperature sensor, flash and Bluetooth. Its DMA for SPI is the
> AXI GDMA (`DMA_AXI_CH0`) rather than `DMA_CH0`. Appendix D has the full table.

## GPIO (`esp_hal::gpio`)

| Item | Shape | Note |
| --- | --- | --- |
| `Output` | `Output::new(pin, Level::Low, OutputConfig::default())` | `set_high`, `set_low`, `toggle`, `set_level(Level)` |
| `Input` | `Input::new(pin, InputConfig::default().with_pull(Pull::Up))` | `is_high`, `is_low`, `level()` |
| `Flex` | `Flex::new(pin)` | input and output on one pin; **unstable** |
| `OutputConfig` | `with_drive_mode`, `with_drive_strength`, `with_pull` | defaults: `PushPull`, `_20mA`, `Pull::None` |
| `Level`, `Pull`, `DriveMode`, `DriveStrength` | `High`/`Low`; `None`/`Up`/`Down`; `PushPull`/`OpenDrain`; `_5mA` to `_40mA` | enums |

```rust
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};

let mut led = Output::new(peripherals.GPIO2, Level::Low, OutputConfig::default());
let button = Input::new(peripherals.GPIO0, InputConfig::default().with_pull(Pull::Up));
if button.is_low() {
    led.toggle();
}
```

Pin numbers in these fragments are illustrative; each board's pins are in Appendix D.

**Waiting for a pin** (async; Chapter 5). `Input` has `wait_for_high`, `wait_for_low`,
`wait_for_rising_edge`, `wait_for_falling_edge` and `wait_for_any_edge`, and
`wait_for(Event)` (**unstable**); `Flex` has all six (**unstable**):

```rust
button.wait_for_falling_edge().await;
```

**An edge interrupt by hand** (**unstable**; Chapter 4). `Io::new(peripherals.IO_MUX)`
gives you `set_interrupt_handler`, and the pin gets `listen(Event)`,
`is_interrupt_set()`, `clear_interrupt()` and `unlisten()`. `Event` is `RisingEdge`,
`FallingEdge`, `AnyEdge`, `LowLevel` or `HighLevel`:

```rust
#[esp_hal::handler]
fn on_gpio() {
    // borrow the pin from a critical_section::Mutex<RefCell<Option<Input>>>,
    // check is_interrupt_set(), then clear_interrupt()
}

let mut io = esp_hal::gpio::Io::new(peripherals.IO_MUX);
io.set_interrupt_handler(on_gpio);
```

## Delays and `esp_hal::time`

`esp_hal::delay` is **unstable**; `esp_hal::time` is stable.

```rust
use esp_hal::delay::Delay;
use esp_hal::time::{Duration, Instant, Rate};

let delay = Delay::new();
let start = Instant::now();
delay.delay_millis(500);                 // also delay_micros, delay_nanos (u32)
delay.delay(Duration::from_millis(500)); // or an esp_hal::time::Duration
let ms: u64 = start.elapsed().as_millis();
let i2c_speed = Rate::from_khz(400);     // also from_hz, from_mhz; as_hz, as_khz, as_mhz
```

- `Delay` busy-waits: the core does nothing else meanwhile (Chapter 3).
- `Instant::now()`, `elapsed()`, `duration_since_epoch()`; `Instant - Instant` gives a
  `Duration`.
- `Duration::from_micros`, `from_millis`, `from_secs`, `from_minutes`, `from_hours`
  (all `u64`); `as_micros`, `as_millis`, `as_secs`; `checked_add`, `saturating_sub`
  and the arithmetic operators.

> [!NOTE]
> esp-hal and embassy-time both define `Instant` and `Duration`, and they are
> different types. In async code, import them from `embassy_time`. Use
> `esp_hal::time` for `Delay`, hardware timers and driver configuration (`Rate`).

## Hardware timers (`esp_hal::timer`, **unstable**)

| Item | Shape | Note |
| --- | --- | --- |
| `timg::TimerGroup` | `TimerGroup::new(peripherals.TIMG0)` | fields `timer0`, `timer1` where the chip has one, and `wdt` |
| `systimer::SystemTimer` | `SystemTimer::new(peripherals.SYSTIMER)` | fields `alarm0`, `alarm1`, `alarm2` |
| `OneShotTimer` | `OneShotTimer::new(timer)` | `schedule(Duration)`, `delay_millis`; `into_async()` then `delay_millis_async` |
| `PeriodicTimer` | `PeriodicTimer::new(timer)` | `start(Duration) -> Result`, `wait()`; `into_async()` then `wait_async()` |

Both wrappers have `set_interrupt_handler`, `listen`, `unlisten` and `clear_interrupt`
for Chapter 4's timer interrupt. A handler can take a priority:

```rust
#[esp_hal::handler(priority = esp_hal::interrupt::Priority::Priority2)]
fn on_alarm() { /* clear_interrupt() on the timer, then report */ }
```

`esp_hal::interrupt::Priority` has `Priority1` to `Priority3` on the S3 (Xtensa) and
`Priority1` to `Priority8` on the S31 (RISC-V with the CLIC). Without a priority,
`#[handler]` uses `Priority::min()`.

## Starting esp-rtos

esp-rtos is the scheduler and Embassy's time driver. Start it once, before the first
`await` on a timer (Chapter 5):

```rust
use esp_hal::timer::timg::TimerGroup;

let timg0 = TimerGroup::new(peripherals.TIMG0);
esp_rtos::start(timg0.timer0);
```

- `start(timer: impl TimerSource)`. The timer source can be a TIMG `Timer`, a SYSTIMER
  `Alarm`, an `AnyTimer` or a `OneShotTimer`. It must be called from thread mode on the
  first core. It takes no software interrupt: esp-hal owns the context switch.
- `start_with_idle_hook(timer, hook)` replaces the default idle behavior (wait for
  an interrupt), for example with a light-sleep hook where esp-rtos supports one
  (Chapter 23).
- `start_second_core(peripherals.CPU_CTRL, stack, || {...})`
  runs the scheduler on the second core with a `&'static mut esp_hal::system::Stack<N>`
  (Chapter 22); `start_on_second_core_only` keeps the first core bare metal.
- **Interrupt executors** (Chapter 22) run tasks from a software interrupt, so they
  preempt the thread-mode executor:

```rust
use esp_rtos::embassy::InterruptExecutor;
use static_cell::StaticCell;

static HIGH: StaticCell<InterruptExecutor<2>> = StaticCell::new();
let executor = HIGH.init(InterruptExecutor::new(peripherals.FROM_CPU_INTR2));
let spawner = executor.start(esp_hal::interrupt::Priority::Priority2); // a SendSpawner
```

The second core (Chapter 22), with a stack of its own and an executor that runs there:

```rust
use esp_hal::system::{Cpu, Stack};

static STACK: StaticCell<Stack<8192>> = StaticCell::new();
esp_rtos::start_second_core(peripherals.CPU_CTRL, STACK.init(Stack::new()), || {
        static EXECUTOR: StaticCell<Executor> = StaticCell::new();  // esp_rtos::embassy
        EXECUTOR.init(Executor::new()).run(|spawner| spawner.spawn(ui().unwrap()))
    });
println!("on {:?}", Cpu::current());       // ProCpu or AppCpu
```

The closure must be `Send + 'static`. Data both cores touch needs a
`CriticalSectionRawMutex` (which takes a lock across cores) or an atomic: a load and a
store of a shared counter lose increments between cores, `fetch_add` does not
(Chapter 22).

On the S3, esp-hal keeps `FROM_CPU_INTR0` and `FROM_CPU_INTR1` for calls between the
cores, through which one core also asks the other to switch threads, so interrupt
executors use `FROM_CPU_INTR2` and `FROM_CPU_INTR3`; the S31 leaves all four free.
`InterruptExecutor::<N>` takes `FROM_CPU_INTR<N>`, and `start` binds it on the calling
core. Tasks spawned through a `SendSpawner` must have `Send` arguments, and esp-hal's
async drivers are not `Send`: hand such a task the driver in blocking mode and let it
call `into_async()` itself. `into_async()` binds the driver's interrupt at `Priority1`;
`esp_hal::interrupt::enable(Interrupt::UART0, Priority::Priority2)` (**unstable**)
raises it to its task's priority.

A thread-mode executor of your own, with callbacks that measure its load (Chapter 22):

```rust
static EXECUTOR: StaticCell<Executor> = StaticCell::new();   // esp_rtos::embassy
EXECUTOR.init(Executor::new()).run_with_callbacks(
    |spawner| spawner.spawn(ui().expect("one ui task")),
    Meter(&CORE1),                  // impl Callbacks { before_poll, on_idle }
)                                   // -> !
```

## Embassy tasks and the `Spawner`

```rust
use embassy_executor::Spawner;

#[embassy_executor::task(pool_size = 2)] // default pool_size is 1
async fn ticker(name: &'static str, period: Duration) {
    let mut ticker = Ticker::every(period);
    loop {
        ticker.next().await;
    }
}

// in main:
spawner.spawn(ticker("fast", Duration::from_millis(100)).unwrap());
spawner.spawn(ticker("slow", Duration::from_millis(250)).unwrap());
```

- A task function returns `Result<SpawnToken<_>, SpawnError>`. The error comes when you
  call the task function, if all `pool_size` instances are running
  (`SpawnError::Busy`); `Spawner::spawn(&self, token)` itself returns nothing. This
  changed in embassy-executor 0.10 (Appendix C).
- Task arguments must be `'static`: owned values, `&'static` references, or
  `&'static mut` from a `StaticCell`. Tasks cannot be generic.
- Task storage is static. There is no arena to size; `pool_size` sets how many copies
  of one task can run at once.
- `Spawner` is `Copy` but not `Send`; `make_send()` gives a `SendSpawner`.
  `unsafe { Spawner::for_current_executor() }.await` gets the spawner of the executor
  that runs the current task.

**Combining futures** (`embassy_futures`): `select(a, b).await` returns `Either::First`
or `Either::Second` and drops the loser; `select3` and `Either3` for three; `join(a, b)`
and `join3` wait for all.

## embassy-time

| Item | Calls | Note |
| --- | --- | --- |
| `Timer` | `Timer::after(Duration).await`, `after_millis(u64)`, `after_secs`, `at(Instant)` | a one-off wait |
| `Ticker` | `Ticker::every(Duration)`, `next().await`, `reset()` | fixed rate without drift |
| `Instant` | `Instant::now()`, `as_millis()`, `elapsed()`, `duration_since(earlier)` | ticks since boot |
| `Duration` | `from_millis`, `from_secs`, `from_micros`, `from_hz`; `as_millis` | `u64` arguments |
| timeouts | `with_timeout(Duration, fut).await -> Result<T, TimeoutError>`, `with_deadline(Instant, fut)` | the inner future is dropped on timeout |

```rust
use embassy_time::{Duration, Instant, Ticker, Timer, with_timeout};

Timer::after(Duration::from_millis(600)).await;
println!("at {} ms", Instant::now().as_millis());
match with_timeout(Duration::from_secs(1), button.wait_for_falling_edge()).await {
    Ok(()) => println!("pressed"),
    Err(_) => println!("timed out"),
}
```

From 0.5.2, `Timer::after`, `Ticker::every` and `with_timeout` take
`impl Into<Duration>`; passing an `embassy_time::Duration` works in every 0.5 release.
0.5.2 also adds `try_` variants that return `None` instead of panicking on overflow, and
`Ticker::now_and_every`.

## embassy-sync

All primitives take a raw mutex type `M` that says who may share them, and live in a
`static` so tasks can reach them without lifetimes.

| Primitive | Semantics | Calls |
| --- | --- | --- |
| `channel::Channel<M, T, N>` | a queue of `N`; senders wait when it is full | `send(v).await`, `receive().await`, `try_send`, `try_receive`, `sender()`, `receiver()` |
| `signal::Signal<M, T>` | the latest value, one waiter | `signal(v)`, `wait().await`, `try_take()`, `reset()`, `signaled()` |
| `watch::Watch<M, T, N>` | the latest value, up to `N` receivers | `sender().send(v)`, `receiver() -> Option<Receiver>`, `rx.changed().await`, `rx.get().await`, `try_get()` |
| `pubsub::PubSubChannel<M, T, CAP, SUBS, PUBS>` | every subscriber sees every message | `publisher()?`, `subscriber()?`, `publish(v).await`, `publish_immediate(v)`, `next_message_pure().await` |
| `mutex::Mutex<M, T>` | async lock, held across `await` | `lock().await`, `try_lock()` |
| `blocking_mutex::Mutex<M, T>` | lock for a closure, never across `await` | `lock(f)`, where `f` gets `&T` |

```rust
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::watch::Watch;

static SAMPLES: Channel<CriticalSectionRawMutex, Sample, 8> = Channel::new();
static LATEST: Watch<CriticalSectionRawMutex, Reading, 2> = Watch::new();

SAMPLES.send(sample).await;              // producer task
let sample = SAMPLES.receive().await;    // consumer task
LATEST.sender().send(reading);           // never waits
if let Some(mut rx) = LATEST.receiver() {
    let reading = rx.changed().await;
}
```

**Raw mutex kinds** (`embassy_sync::blocking_mutex::raw`), Chapter 6:

| Kind | Safe across | Use when |
| --- | --- | --- |
| `CriticalSectionRawMutex` | executors, interrupt handlers and both cores | in doubt; the book's default |
| `NoopRawMutex` | nothing: one executor only | every user is a task on the same executor |

`ThreadModeRawMutex` is compiled only for Cortex-M and with embassy-sync's `std`
feature; it does not exist on these chips.

**Sharing a bus** (Chapters 6 and 9):
`embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice::new(&BUS)` and
`...::spi::SpiDevice::new(&BUS, cs)` wrap a bus kept in an
`embassy_sync::mutex::Mutex<M, Bus>`, and each implements the device trait of
`embedded-hal-async`. The `WithConfig` variants apply a different bus configuration per
device.

## static_cell

```rust
use static_cell::{ConstStaticCell, StaticCell};

static BUS: StaticCell<Mutex<CriticalSectionRawMutex, I2c<'static, Async>>> = StaticCell::new();
let bus: &'static mut _ = BUS.init(Mutex::new(i2c)); // panics if called twice

static BUF: ConstStaticCell<[u8; 1024]> = ConstStaticCell::new([0; 1024]);
let buf: &'static mut [u8; 1024] = BUF.take();
```

- `StaticCell::new()`, `init(v)`, `init_with(|| v)`, `uninit()`; the `try_` versions
  return `None` instead of panicking on a second call.
- `ConstStaticCell::new` is a `const fn`, so the initial value is part of the static
  and `take()` only hands out the reference.
- `make_static!` needs static_cell's `nightly` feature; the book does not use it.

## esp-alloc

```rust
extern crate alloc;

esp_alloc::heap_allocator!(size: 64 * 1024);                            // internal DRAM
esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024); // bootloader's RAM
esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram);         // a PSRAM region
println!("{}", esp_alloc::HEAP.stats());
```

- Each macro adds a region to the global heap `esp_alloc::HEAP`. Call them early in
  `main`, before anything allocates (Chapter 8).
- `#[esp_hal::ram(reclaimed)]` places the heap in memory the ESP-IDF bootloader used and
  no longer needs. It requires the ESP-IDF bootloader, which the book uses.
- `HEAP.stats()` returns `HeapStats`, which implements `Display` (a table with a bar per
  region). `HEAP.used()`, `HEAP.free()` and `HEAP.free_caps(caps)` give numbers. The
  `internal-heap-stats` feature adds peak use and totals, at a cost on every allocation.
- `MemoryCapability::Internal` and `External` mark regions. With `allocator-api2` (or
  nightly's `allocator_api`), `Vec::new_in(esp_alloc::ExternalMemory)` allocates from
  PSRAM only and `InternalMemory` from internal RAM only.
  `DmaCompatibleInternalMemory` and `DmaCompatibleExternalMemory` also align for DMA.
- PSRAM is configured at run time through `esp_hal::psram::PsramConfig`
  (**unstable**); on the S3 its default mode tries octal PSRAM, then quad.
  `size: PsramSize::AutoDetect` reads the size from the PSRAM chip (MR2 in octal mode,
  the ID in quad mode); `PsramSize::Size(n)` names it. In the emulator the S3's PSRAM
  size comes from `--psram-mb`: pass 4, 8 or 16, since the default 2 MiB is detected as
  8 (Chapter 8).
- Regions are tried in the order they were added, so add the internal heap before
  PSRAM. `ESP_ALLOC_CONFIG_HEAP_ALGORITHM` chooses `LLFF` (default) or `TLSF`.

> [!IMPORTANT]
> On the S3, atomic instructions do not work correctly on PSRAM (esp-alloc's own
> warning). Never let an `Atomic*`, or anything containing one, be allocated from a
> PSRAM region.

> [!NOTE]
> **S31:** the Mosaico's 16 MiB of PSRAM are in the package, mapped at `0x5000_0000`.
> `psram_allocator!` runs on the emulated S31 with `--board mosaico`; name the size
> (`PsramSize::Size(16 * 1024 * 1024)`), since esp32sim's MR2 reads as 8 MiB there
> (Chapter 8).

## Console and logging

| Item | Shape | Note |
| --- | --- | --- |
| `esp_println::println!`, `print!`, `dbg!` | as in `std` | no allocation |
| `esp_println::logger::init_logger_from_env()` | then `log::info!` and friends | feature `log-04`; levels from `ESP_LOG` at build time |
| `esp_println::logger::init_logger(LevelFilter)` | a fixed level | ignores `ESP_LOG` |
| `defmt-espflash` feature | `defmt::info!` | decoded on the host (Chapter 7, Trial T13) |
| `use esp_backtrace as _;` | the panic handler | features `panic-handler` and `println` |

`ESP_LOG` takes a level and per-module filters in the style of `RUST_LOG`; the book sets
`ESP_LOG = "info"` in `.cargo/config.toml`. Changing it rebuilds esp-println.

defmt (Chapter 7): `defmt` 1.2.0 and esp-println's `defmt-espflash` feature; the build
script links defmt's table and sets a level, since defmt compiles out what `DEFMT_LOG`
does not allow (only errors without it). The host decodes the frames with the exact
ELF:

```rust
// build.rs
println!("cargo::rustc-link-arg=-Tlinkall.x");
println!("cargo::rustc-link-arg=-Tdefmt.x");          // keeps the format strings in the ELF
println!("cargo::rerun-if-env-changed=DEFMT_LOG");
println!("cargo::rustc-env=DEFMT_LOG=info");          // only when DEFMT_LOG is unset
```

```sh
tools/fw.py s3 build -p ch07-debugging --bin ch07_defmt   # first: defmt-print reads the ELF at start
tools/fw.py s3 run -p ch07-debugging --bin ch07_defmt -- --exit-on "ch07_defmt: done" 2>/dev/null \
  | defmt-print -e code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch07_defmt
```

On a board, `espflash monitor --elf ELF` (or `flash --monitor`) decodes them too, with
`-L defmt` if it does not pick defmt from the ELF by itself (Chapter 26).

> [!NOTE]
> **Emulator:** esp-println's default `auto` mode picks a console for each write:
> USB-Serial-JTAG once a USB host has polled the port, UART0 otherwise. In esp32sim a
> host polls from the start, so a program's lines appear on USB-Serial-JTAG only, on
> both chips. The ROM and bootloader print on both consoles, so `--console all` shows
> their lines twice (Chapter 1). `fw.py` passes `--console usb`, which suits both chips.

## I²C (`esp_hal::i2c::master`)

```rust
use esp_hal::i2c::master::{Config, I2c};
use esp_hal::time::Rate;

let mut i2c = I2c::new(peripherals.I2C0, Config::default().with_frequency(Rate::from_khz(400)))?
    .with_sda(peripherals.GPIO1)
    .with_scl(peripherals.GPIO2)
    .into_async();

let mut raw = [0u8; 2];
i2c.write_read_async(0x48, &[0x00], &mut raw).await?;
```

- `I2c::new(i2c, config) -> Result<I2c<'_, Blocking>, ConfigError>`; pins are added with
  `with_sda` and `with_scl`. The default frequency is 100 kHz.
- Blocking: `write`, `read`, `write_read`, `transaction`. Async (after `into_async()`):
  `write_async`, `read_async`, `write_read_async`, `transaction_async`. Addresses are a
  `u8` or an `I2cAddress`.
- `I2c` implements `embedded_hal::i2c::I2c` in both modes and
  `embedded_hal_async::i2c::I2c` in async mode, which is what driver crates take
  (Chapter 9).
- `apply_config(&Config)` changes the frequency later.
- A pin singleton gets the chip's weak internal pull-up; a configured `Flex` pin is left
  as it is.
- Errors: `AcknowledgeCheckFailed(Address)` when nobody answers (`Data` when a device
  refuses a byte), `Timeout`, `ArbitrationLost`. Through `embedded_hal::i2c::Error`,
  `error.kind()` gives an `ErrorKind` that implements `Display`.

**A driver's shape** (Chapter 9): generic over `I2C: embedded_hal_async::i2c::I2c`;
addresses and registers as enums with `From<_> for u8`; values in the datasheet's unit;
`enum Error<E> { Bus(E), ... }` with `impl<E> From<E> for Error<E>` so that `?` wraps
bus errors, and `Display` and `core::error::Error` for `E: i2c::Error`; `release(self)
-> I2C` to give the bus back.

## SPI (`esp_hal::spi::master`)

```rust
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config, Spi};

let spi = Spi::new(
    peripherals.SPI2,
    Config::default().with_frequency(Rate::from_mhz(40)).with_mode(Mode::_0),
)?
.with_sck(peripherals.GPIO12)
.with_mosi(peripherals.GPIO11)
.with_miso(peripherals.GPIO13);
```

- `Spi::new(spi, config) -> Result<Spi<'_, Blocking>, ConfigError>`; `with_sck`,
  `with_mosi`, `with_miso`, and `with_cs` (**unstable**). `Mode::_0` to `_3` set clock
  polarity and phase.
- Blocking `write(&[u8])` and `transfer(&mut [u8])`; after `into_async()`,
  `transfer_in_place_async` and `flush_async`. The driver implements `SpiBus` from
  `embedded-hal` and `embedded-hal-async`.
- A device with its own chip-select pin goes through `SpiDevice`: embassy-embedded-hal's
  shared-bus `SpiDevice`, or `ExclusiveDevice::new(bus, cs, delay)` from
  embedded-hal-bus 0.3 for a bus with one device. Give CS to the wrapper or to the
  controller (`with_cs`), not both.
- Quad SPI (Chapters 11 and 14, **unstable**): `with_sio0` to `with_sio3`, and
  `half_duplex_write(DataMode, Command, Address, dummy, &[u8])` with
  `DataMode::Single`, `Dual` or `Quad`, `Command::_8Bit(code, mode)` and
  `Address::_24Bit(value, mode)`.

## DMA (`esp_hal::dma`, **unstable**)

DMA moves a buffer between memory and a peripheral while the core does something else
(Chapter 11). With esp-hal you give the SPI driver a DMA channel, and the buffers come
from macros that place them in DMA-capable internal RAM:

```rust
use esp_hal::{dma_rx_buffer, dma_tx_buffer};

let rx = dma_rx_buffer!(4092)?;         // a DmaRxBuf: the buffer and its descriptors
let tx = dma_tx_buffer!(4092)?;         // a DmaTxBuf

let mut spi = spi
    .with_dma(peripherals.DMA_CH0)      // S31: peripherals.DMA_AXI_CH0
    .with_buffers(rx, tx)               // copy buffers, for data the DMA cannot read
    .into_async();
spi.write_async(&frame).await?;
```

| Item | Shape | Note |
| --- | --- | --- |
| `dma_buffers!(rx, tx)` or `dma_buffers!(n)` | `(rx_buf, rx_desc, tx_buf, tx_desc)` | static `&mut` slices; wrap each in `DmaAlignedMut::new(..)?` for `new` |
| `dma_rx_buffer!(n)`, `dma_tx_buffer!(n)` | `Result<DmaRxBuf>`, `Result<DmaTxBuf>` | buffer and descriptors in one step |
| `DmaTxBuf::new(descriptors, buffer)` | `Result<DmaTxBuf, DmaBufError>` | both `DmaAlignedMut`; `fill`, `as_mut_slice`, `set_length` |
| `Spi::with_dma(channel)` | `SpiDma` | `with_buffers(rx, tx)` for the slice API |
| `SpiDma` async | `write_async`, `read_async`, `transfer_async`, `half_duplex_write_async` | after `into_async()` |
| `spi.half_duplex_write_buffer(mode, cmd, addr, dummy, len, buf)` | `Result<SpiDmaTransfer, (Error, SpiDma, Buf)>` | takes the driver and the buffer by value |
| `transfer.wait()`, `transfer.wait_for_done().await` | `(SpiDma, Buf)`, `()` | the pair comes back; async waits for the interrupt |

- One descriptor covers at most 4,095 bytes, so a large buffer needs a chain; the macros
  compute how many.
- esp-hal notes that copy buffers (`with_buffers`) larger than 32,736 bytes are wasted,
  because no single DMA transfer of the SPI driver is longer.
- A slice in internal RAM or PSRAM goes to the DMA where it is (the driver writes
  PSRAM's cache back first); one elsewhere, such as a constant in flash, is copied
  through the copy buffers, and without them fails with `DmaError(BufferTooSmall)`. The
  slice `half_duplex_write` copies always, and fails with `Overflow` past its copy
  buffer. A `DmaTxBuffer` of your own over PSRAM needs alignment and a cache write-back
  (Chapter 14).

> [!NOTE]
> **S31:** SPI's DMA engine is the AXI GDMA, so the channel is `DMA_AXI_CH0`, not
> `DMA_CH0`. Keep the channel in the board-support code, next to the pins. SPI2 in
> quad mode with DMA runs on the emulated S31 (Trial T3, Chapter 11).

## Displays (Chapter 11)

```rust
use embedded_hal_bus::spi::ExclusiveDevice;
use mipidsi::{Builder, interface::SpiInterface, models::ILI9341Rgb565, options::ColorOrder};

let device = ExclusiveDevice::new(spi, cs, Delay::new())?;
let interface = SpiInterface::new(device, dc, &mut buffer); // buffer: &mut [u8]
let mut display = Builder::new(ILI9341Rgb565, interface)
    .color_order(ColorOrder::Bgr)
    .init(&mut Delay::new())?;
```

| Item | Crate | Note |
| --- | --- | --- |
| `Builder::new(model, interface)` | mipidsi 0.10.0 | `.orientation(Orientation::new().rotate(Rotation::Deg90))`, `.color_order`, `.init(&mut delay)`; blocking |
| `DrawTarget` | embedded-graphics 0.8.2 | `draw_iter`; override `fill_contiguous`, `fill_solid` |
| `Drawable` | embedded-graphics | `fn draw<D: DrawTarget<Color = Self::Color>>(&self, &mut D) -> Result<Self::Output, D::Error>` |
| `mono_font::iso_8859_1::FONT_10X20` | embedded-graphics | has `°`; the `ascii` fonts do not |
| `target.translated(offset)` | embedded-graphics (`DrawTargetExt`) | draw at (0, 0), land at `offset` |
| `Rgb565` | embedded-graphics | `into_storage().to_be_bytes()` for the wire |

- DCS: SLPOUT 0x11, DISPON 0x29, CASET 0x2A, RASET 0x2B, RAMWR 0x2C, MADCTL 0x36,
  COLMOD 0x3A (0x55 = 16 bits), RAMWRC 0x3C, WRDISBV 0x51 (brightness). The CO5300
  over QSPI: 0x02 then the command in the address's middle byte for registers, 0x32 for
  pixels on four lines; its brightness starts at 0, so send WRDISBV 0xFF after DISPON.
- `--tft-png F` saves what the panel shows, `--gram-png F` its memory; the harness's
  `sim.frame()` gives the pixels to a test.

## Large panels (Chapter 14)

```rust
use esp_hal::lcd_cam::{LcdCam, lcd::dpi::{Config, Dpi, Format, FrameTiming}};

let lcd_cam = LcdCam::new(peripherals.LCD_CAM);
let dpi = Dpi::new(lcd_cam.lcd, peripherals.DMA_CH0, config)? // S31: DMA_AXI_CH0
    .with_pclk(pclk).with_hsync(hsync).with_vsync(vsync).with_de(de)
    .with_data0(d0) /* … */ .with_data15(d15);
let running = dpi.send(true, ring).map_err(|(error, _, _)| error)?; // continuous
```

| Item | Shape | Note |
| --- | --- | --- |
| `Config::default().with_frequency(rate)` | DPI `Config` | the pixel clock; on the S3, esp-hal doubles it internally for the divider-of-2 erratum |
| `FrameTiming { horizontal_blank_front_porch, .. }` | struct | its "front porch" is sync plus back porch in datasheet terms |
| `Format { enable_2byte_mode: true, .. }` | struct | one 16-bit pixel on sixteen lines |
| `dpi.send(next_frame_en, buf)` | `Result<DpiTransfer, (DmaError, Dpi, Buf)>` | `true` with a descriptor ring; `false` never completes in esp32sim 0.5.0 |
| `unsafe impl DmaTxBuffer` | `prepare() -> Preparation` | `start`, `accesses_psram`, `burst_align`, `check_owner`, `auto_write_back` |
| `dpi.apply_dma_config(&DmaConfig::default().with_external_burst(DmaExternalBurst::Size64))` | `Result<(), DmaConfigError>` | `esp_hal::lcd_cam`; the PSRAM burst, set on the driver |
| `DmaAlignedMut::new(slice)?.writeback()` | `esp_hal::dma::aligned` | checks a PSRAM buffer for DMA and writes its cache lines back |
| `interrupt::bind_handler(Interrupt::DMA_OUT_CH0, h)` | `()` | after `Dpi::new`; enable `out_int().ena()`'s `out_eof` |
| `DMA::regs().ch(0).out_eof_des_addr()` | register | the descriptor that raised the last EOF |
| `Vec::with_capacity_in(n, ExternalMemory)` | allocator-api2 | a framebuffer in PSRAM; `DmaCompatibleExternalMemory` if the DMA reads it |

- An RGB frame of 480 × 480 in RGB565 is 460,800 bytes; one descriptor covers at most
  4,095, so 4,032-byte pieces (63 bursts of 64) take 115 descriptors.
- LCD_CAM takes pixels little-endian; SPI panels big-endian.
- The CO5300: TEON 0x35 with 0x00, then wait for TE's rising edge and send the window;
  a frame that misses a TE period halves the rate.
- `waveshare-lcd4b` and `waveshare-amoled18-v2` need `--flash-mb 16 --psram-mb 8`.
  esp32sim does not model the S31's LCD_CAM, so the DPI runs on the S3 only.

## Touch (Chapter 15)

The book's drivers, in `ch15-touch-logic`, over `embedded-hal-async`'s `I2c`:

```rust
let gt911 = Gt911::new(i2c, Address::IntHigh).await?;     // 0x14; IntLow: 0x5D
let cst820 = Cst820::new(i2c, (368, 448)).await?;          // 0x15, chip ID 0xB7 at 0xA7
let cst92xx = Cst92xx::new(i2c).await?;   // 0x5A; .chip(): Chip::Cst9220 or Cst9217
let ft5x06 = Ft5x06::new(i2c, ft5x06::ADDRESS, (320, 480)).await?; // 0x38, vendor 0x11
let touches = controller.read().await?;    // TouchController: heapless::Vec<TouchPoint, 5>
let transform = Transform::new(controller.resolution(), display_size);
// Transform::rotated(resolution, panel_size, Rotation::Deg90); Round::inscribed(size)
let point = transform.apply(touch);        // None outside the controller's range
```

Waiting for a touch, in `ch15-touch`'s `Sampler`:

```rust
let int = Input::new(pin, InputConfig::default().with_pull(Pull::Up)); // low while touched
let mut touch = Sampler::new(controller, Wake::Interrupt(int), transform);
// Wake::poll(): no line, read every SAMPLE_PERIOD (15 ms)
let mut recognizer = Recognizer::default();               // Thresholds::DEFAULT
let report = touch.next().await?;                         // wait(), then read()
if let Some(gesture) = recognizer.update(report.sample()) { /* Tap, LongPress, Swipe */ }
```

| Controller | Report | Note |
| --- | --- | --- |
| GT911 | status 0x814E (bit 7 ready, count), 8-byte points from 0x814F | write 0 to the status after reading |
| CST820 | 5 bytes from 0x02: count, then X and Y as a high nibble and a low byte | one finger; the ID in Y's high byte |
| CST9220, CST9217 | D000: record 0, count, 0xAB, more records | `D1 09` for normal mode; ack `D0 00 AB`; the CST9217 reports two |
| FT5x06 | TD_STATUS 0x02, 6-byte records from 0x03 | event 1 or 3 is not a finger |

- Thresholds: slop 12 px, long press 600 ms, swipe 80 px within 500 ms, along an axis
  at least twice the other.
- Emulator: scripts `<secs> touch x y 1|0 [contact]`; `--web PORT` turns page clicks
  into touches. The GT911, CST820 and CST92xx models keep a touch until it is read.
  `waveshare-amoled175`'s CST9217 takes contacts 0 and 1, `custom`'s FT5x06 contacts
  0 to 4, every other board contact 0. `waveshare-lcd4b`'s GT911 has no INT line.
- Tests: `TouchScript::new().stroke(at, &circle(c, r, n)).press(at, p, hold)
  .swipe(at, from, to, duration).text()` writes a script;
  `.stroke_with(Contact(1), at, &path)` moves a second finger.

## LVGL through oxivgl (Chapters 16 and 17)

oxivgl `=0.9.2` and `oxivgl-sys` `=0.2.6` (LVGL 9.5.0), both chips:

```toml
oxivgl = { workspace = true, features = ["esp-hal", "rtos-sem"] }  # no chip feature
esp-rtos = { workspace = true, features = ["esp-radio"] }         # its semaphores
```

```toml
# code/firmware/.cargo/config.toml: the folder with lv_conf.h, for oxivgl-sys
[env]
DEP_LV_CONFIG_PATH = { value = "lv-conf", relative = true }
```

The glue, once per board (`ch16-lvgl`): a `DisplayOutput` that puts each strip LVGL
rendered on the panel, run by oxivgl's flush task on an interrupt executor, and the
touch task feeding LVGL's pointer:

```rust
use oxivgl::display::{Buffers, COLOR_BUF_LINES, LvglBuffers};
use oxivgl::flush_pipeline::{DisplayOutput, SemaphoreFlushSync, UiError,
    flush_frame_buffer, set_flush_sync};

struct Panel(Screen);
impl DisplayOutput for Panel {
    async fn show_raw_data(&mut self, x: u16, y: u16, w: u16, h: u16, data: &[u8])
        -> Result<(), UiError> { /* RGB565, high byte first */ }
}

static BUFFERS: ConstStaticCell<LvglBuffers<{ 480 * COLOR_BUF_LINES * 2 }>> = ...; // 40 rows
static POINTER: PointerState = PointerState::new();          // oxivgl::indev

let executor = DEVICES.init(InterruptExecutor::new(peripherals.FROM_CPU_INTR2))
    .start(Priority::Priority2);
set_flush_sync(SemaphoreFlushSync::leak_isr());     // before the flush task starts
executor.spawn(devices(parts).unwrap());           // join(flush_frame_buffer(Panel(..)),
                                                   //      touch → POINTER.touch(x, y) / release())
let ui = Ui::init(480, 480, Buffers::partial(BUFFERS.take()));
let pointer = PointerIndev::new(&POINTER)?;        // keep it: dropped, touches are ignored
ui.run(view, RenderConfig::default()).await        // -> !, on the one UI task
```

A view (`oxivgl::view::View`) builds its widgets once and never waits:

| Method | Called | Note |
| --- | --- | --- |
| `create(&mut self, screen: &Obj<'static>) -> Result<(), WidgetError>` | once | keep every widget you change later in a field |
| `on_event(&mut self, event: &Event) -> NavAction` | per event that reaches the screen | `event.matches(&button, EventCode::CLICKED)` |
| `update(&mut self) -> Result<NavAction, WidgetError>` | every refresh period | `try_take` and `try_send` only |

```rust
let large = Style::new(|s| { s.text_font(MONTSERRAT_28); }); // a counted handle
let label = Label::new(screen)?;                      // add_style keeps a clone of it
label.text("Lab Monitor").add_style(&large, Selector::DEFAULT).align(Align::Center, 0, -120);
let button = Button::new(screen)?;
button.size(160, 70).center();
button.bubble_events();                               // its events reach the screen's handler
let caption = Child::new(Label::new(&button)?);       // owned by the button: never deleted twice
```

- Widgets the book uses: `Label`, `Button`, `Bar`, `Led`, `Slider`, `Switch`, `Arc`
  (`set_range_raw`), `Tabview` (`add_tab`, `set_tab_bar_position(DdDir::Bottom)`,
  `set_tab_bar_size`), `Chart` (`add_series`, `set_point_count`, `set_next_value`),
  `Scale` (`set_mode`, `set_range`), `List` (`add_button`), `Textarea`, `Keyboard`
  (`set_mode(KeyboardMode::Number)`, `set_textarea`), `Image` (`set_src` with a static
  `lv_image_dsc_t`) and `Line`.
- Layout: `set_grid_dsc_array(&COLUMNS, &ROWS)` with `grid_fr(n)` and
  `GRID_TEMPLATE_LAST`, then `set_grid_cell` per child. LVGL keeps pointers to the
  arrays: make them `static`.
- Styles: build them once in a theme and add them with a selector (`Part::Indicator`,
  `ObjState::CHECKED`); the inline setters on widgets are deprecated in 0.9.2. A font
  of your own is C (`tools/lv_font.py`), compiled by a build script with LVGL's headers
  (`DEP_LV_SRC_DIR`) and declared as an `extern` static wrapped in `Font::from_raw`.
- Memory: LVGL's pool is `LV_MEM_SIZE` in `lv_conf.h`, 64 KiB on the chips (512 KiB on
  the desktop); `lv_mem_monitor` reads it. Two 40-row draw buffers in internal RAM
  (37.5 KiB each on a 480-pixel-wide panel); a 32 KiB heap for oxivgl's own allocations.
- Building: `tools/fw.py` sets `CC_<target>` and `AR_<target>` to Espressif's GCC and
  archiver (and bindgen's sysroot on the S3); without them, LVGL fails to compile or
  links empty. `pip install pypng lz4` for oxivgl's build script.
- Desktop (`code/desktop`, nightly Rust, SDL2):
  `LvglDriver::sdl(480, 480).title(c"..").build()`, then `create` and
  `register_view_events` on the active screen, and a loop of `update` and
  `timer_handler()`. Its `.cargo/config.toml` points `DEP_LV_CONFIG_PATH` at the
  firmware's `lv-conf`.
- `lv_conf.h` makes LVGL use its own string functions: esp-rom-sys's `strnlen` takes a
  signed limit, which cut every text LVGL copies (scale labels) to one character, on
  the emulator as on a board (Chapter 17).
- Boards: `waveshare-lcd4b` on the S3 (strips copied into the RGB panel's framebuffer,
  bytes swapped) and `mosaico` on the S31 (strips straight to the CO5300). Chapter 17's
  dashboard is S3 only; its round instrument runs on `waveshare-amoled18-v2` and
  `mosaico`.

## LEDs, PWM and encoders (Chapter 12, S3)

LEDC, PWM in hardware (`esp_hal::ledc`, **unstable**; not on the S31 in 1.3.0):

```rust
let mut ledc = Ledc::new(peripherals.LEDC);
ledc.set_global_slow_clock(LSGlobalClkSource::APBClk);
let timer = TIMER.init(ledc.timer::<LowSpeed>(timer::Number::Timer0)); // StaticCell
timer.configure(timer::config::Config {
    duty: timer::config::Duty::Duty10Bit,         // frequency × 2^bits ≤ 80 MHz
    clock_source: timer::LSClockSource::APBClk,
    frequency: Rate::from_khz(1),
})?;
let mut channel = ledc.channel(channel::Number::Channel0, peripherals.GPIO14);
channel.configure(channel::config::Config { timer, duty_pct: 50, drive_mode: DriveMode::PushPull })?;
channel.set_duty(25)?;                              // percent
channel.start_duty_fade(25, 75, 500)?;              // from %, to %, ms: runs in hardware
```

RMT, timed pulse trains (`esp_hal::rmt`, **unstable**; the S31's has no esp32sim model):

```rust
let rmt = Rmt::new(peripherals.RMT, RmtConfig::default())?.into_async();
let channel = (peripherals.RMT_CH0, /* … */ peripherals.RMT_CH6); // 7 blocks of 48 codes
let mut tx = rmt                                    // S3: RMT_CH0–3 transmit
    .async_tx_channel(channel, TxConfig::default()
        .with_tick_rate(Rate::from_mhz(80)).with_idle_level(Level::Low))?
    .with_pin(peripherals.GPIO8);                   // borrows `rmt`
let code = PulseCode::new(Level::High, 32, Level::Low, 68); // a WS2812 zero at 80 MHz
tx.transmit_async(&codes).await?;                   // TxError; the driver adds the end marker
```

PCNT, a quadrature encoder (`esp_hal::pcnt`, **unstable**; the S31's has no esp32sim
model):

```rust
let unit = Unit::new(peripherals.PCNT0_UNIT0);     // i16 counter
unit.channel0.set_edge_signal(dt.peripheral_input());
unit.channel0.set_ctrl_signal(clk.peripheral_input());
unit.channel0.set_ctrl_mode(CtrlMode::Reverse, CtrlMode::Keep);       // (low, high)
unit.channel0.set_input_mode(EdgeMode::Decrement, EdgeMode::Increment); // (falling, rising)
// channel1: the signals swapped, input modes (Increment, Decrement)
unit.set_filter(Some(1023))?;                       // cycles of 80 MHz; not modeled
unit.clear(); unit.resume();
let now = unit.value();                             // diff with i16::wrapping_sub
```

- WS2812: GRB, most significant bit first; a zero is 400 ns high and 850 low, a one
  800 and 450 (±150 ns); then low for more than 280 µs. Over SPI at 3.2 MHz: `1000`
  for a zero, `1110` for a one, 12 bytes per LED.
- `--pwm PIN` prints a pin's frequency and duty at the end of a run; a script's
  `knob cw N` / `knob ccw N` turns the `atech14` encoder by N detents.

## Analog and sound (Chapter 13, S3)

ADC, one-shot (`esp_hal::analog::adc`, **unstable**; the S31's has no esp32sim model):

```rust
let mut config = AdcConfig::new();
let mut pad = config.enable_pin_with_cal::<_, AdcCalCurve<ADC1<'static>>>(
    peripherals.GPIO3, Attenuation::_11dB)?;        // ADC1: GPIO 1–10, ADC2: 11–20
let mut adc = Adc::new(peripherals.ADC1, config)?.into_async();
let millivolts = adc.read_oneshot(&mut pad).await?; // counts with enable_pin
// blocking: Adc::new(..)?.read_blocking(&mut pad)?
```

| Attenuation | `_0dB` | `_2p5dB` | `_6dB` | `_11dB` (12 dB) |
| --- | --- | --- | --- | --- |
| S3 range, about | 950 mV | 1,250 mV | 1,750 mV | 3,100 mV |

I²S with DMA streams (`esp_hal::i2s::master`, **unstable**; on the S31 since 1.3.0):

```rust
let config = TdmConfig::new_tdm_philips()
    .with_sample_rate(Rate::from_hz(16_000))
    .with_data_format(DataFormat::Data16Channel16) // Data32Channel32 for 32-bit slots
    .with_channels(Channels::STEREO);               // MONO: one of the two slots
let i2s = I2s::new(peripherals.I2S0, peripherals.DMA_CH0, config)?.into_async();
let tx = i2s.i2s_tx.with_bclk(bclk).with_ws(ws).with_dout(dout).build();
let mut buffer = dma_tx_stream_buffer!(8000, 1000); // at least four descriptors
buffer.push(&first_bytes);                          // prefill
let mut stream = tx.write(buffer).map_err(|(e, ..)| e)?;
stream.wait_for_available_async().await?;
stream.push_with(|free| fill(free));                // returns bytes written
// RX: i2s.i2s_rx.with_bclk(..).with_ws(..).with_din(..).build().read(dma_rx_stream_buffer!(..))
//     then wait_for_available_async, available_bytes, pop(&mut bytes)
// PDM in (I2S0): I2s::new_pdm(.., PdmConfig::rx_only(PdmRxConfig::new_pcm_default(rate, PdmSlotMode::Mono)))
```

- Bit clock = sample rate × slots × slot width: 16 kHz × 2 × 16 = 512 kHz.
- Emulator: scripts `adc <gpio> <volts>`, `adcwave <gpio> <file> <rate_hz>`; flags
  `--adc PIN`, `--adc-raw PIN=COUNT`, `--wav FILE`, `--i2s-tone PORT:HZ:AMPLITUDE`,
  `--mic-wav PORT:FILE`.

## Wi-Fi and embassy-net (Chapter 18)

esp-radio `=1.0.0-rc.0` (no init call: start esp-rtos and add a heap first) and
embassy-net 0.9.1 on smoltcp 0.13.1. esp-rtos needs its `esp-radio` and `esp-alloc`
features.

```rust
use esp_radio::wifi::{AuthenticationMethodConfig, Config, Interface, WifiController};
use esp_radio::wifi::sta::StationConfig;

esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024); // the radio's heap
esp_alloc::heap_allocator!(size: 32 * 1024);
let mut controller = WifiController::new(peripherals.WIFI, Default::default())?;
let station = StationConfig::default()
    .with_ssid("lab".try_into()?)                                     // at most 32 bytes
    .with_authentication(AuthenticationMethodConfig::Wpa2Personal(
        "lab-pass-2026".try_into()?));                               // 8 to 63 characters
controller.set_config(&Config::Station(station))?;
let info = controller.connect_async().await?;                        // ConnectionError::Failed(info)
let heard = controller.scan_async(&ScanConfig::default()).await?;    // a Vec: needs the heap
let lost = controller.wait_for_disconnect_async().await?;            // lost.reason: DisconnectReason

static RESOURCES: StaticCell<StackResources<4>> = StaticCell::new(); // a socket each, DHCP and DNS too
let rng = esp_hal::rng::Rng::new();
let seed = u64::from(rng.random()) << 32 | u64::from(rng.random());
let (stack, runner) = embassy_net::new(Interface::station(),
    embassy_net::Config::dhcpv4(Default::default()), RESOURCES.init(StackResources::new()), seed);
spawner.spawn(net_task(runner).unwrap());                           // runner.run().await, -> !
stack.wait_config_up().await;                                       // DHCP done
let address = stack.config_v4().map(|c| c.address.address());
```

| Item | Shape | Note |
| --- | --- | --- |
| `TcpSocket::new(stack, &mut rx, &mut tx)` | `connect(endpoint)`, `accept(port)`, `read`, `write_all`, `split()` | `set_timeout(Some(d))`; no deadline before the SYN: wrap `connect` in `with_timeout` |
| `UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx)` | `bind(0)`, `send_to`, `recv_from` | SNTP: one 48-byte exchange, by hand in `ch18-wifi-logic` |
| `stack.dns_query(name, DnsQueryType::A)` | `Result<Vec<IpAddress, _>, dns::Error>` | feature `dns` |
| `Watch<CriticalSectionRawMutex, LinkState, 4>` | the link's state for every task | the connection task owns the controller |

A setup access point (`ch18_setup_ap`) uses
`Config::AccessPoint(AccessPointConfig::default().with_ssid(..).with_channel(6)
.with_authentication(..))`, `Interface::access_point()`,
`embassy_net::Config::ipv4_static(StaticConfigV4 { address: Ipv4Cidr::new(ip, 24),
.. })`, and a DHCP server from edge-dhcp, since embassy-net has a client only:
`edge_dhcp::io::server::run(&mut Server::<_, 4>::new(now, ip), &ServerOptions::new(ip,
Some(&mut gateway)), &mut socket, &mut buffer)`, with a socket from
`edge_nal_embassy::Udp::new(stack, buffers).bind(..)`.
`wait_for_access_point_connected_event_async` reports stations that join and leave.

- Credentials at build time: `option_env!("LAB_SSID")` and friends (Chapter 21's
  Exercise 2 moves them to flash).
- Emulator: `--wifi ssid=lab,psk=...` (the station gets 10.0.2.15), `--net none,epoch=S`
  for reproducible runs, `--pcap F`.
- **S31** without a board: its eFuse holds no MAC address, so a firmware that serves
  ports sets one before the radio starts (Chapter 19):
  `esp_hal::efuse::override_mac_address(MacAddress::new_eui48(mac))` when
  `efuse::base_mac_address()` is all zeros. `--board mosaico` has one.
- Tests: `Air::new().access_point("ssid=lab,psk=lab-pass-2026")
  .network(Network::Collector(collector.clone()))` with `Sim::builder(&fw).air(air)`;
  `sim.clear_air()` and `sim.set_air(&air)` take the network away and back;
  `Collector::new(7878)` has `lines()`, `connections()`, `refused()`,
  `set_refusing(bool)` and `close_all()`. `Network::Offline`, `Host` (the real
  network) and `Lan` are the other choices.

## Protocols (Chapter 19)

serde in `no_std`: derive `Serialize` and `Deserialize`, choose the encoder at the call.

```rust
let bytes = postcard::to_slice(&report, &mut buffer)?;          // 21 bytes; from_bytes
let json: heapless::String<128> = serde_json_core::to_string(&report)?; // no heap
let (report, used) = serde_json_core::from_str::<Report>(&json)?;  // &str fields borrow,
                                                                  // escapes stay
let text: String = serde_json::to_string(&report)?;             // features ["alloc"]
```

HTTP client (reqwless 0.14, no default features) and TLS 1.3 (embedded-tls 0.19,
`rustpki`):

```rust
let tcp = TcpClient::new(stack, STATE.init(TcpClientState::<1, 1024, 1024>::new()));
let dns = DnsSocket::new(stack);
let mut client = HttpClient::new(&tcp, &dns);
let mut request = client.request(Method::GET, "http://localhost:8080/x.json").await?;
let response = request.send(&mut buffer).await?;    // the head into buffer
let body = response.body().read_to_end().await?;    // the body into the rest of it

let mut tls = TlsConnection::<_, Aes128GcmSha256>::new(&mut socket, read, write);
let config = TlsConfig::new().with_server_name("localhost");  // read: 16,640 bytes
tls.open(TlsContext::new(&config, provider)).await?;  // impl CryptoProvider: rng()
// verifier(): CertVerifier::new(Certificate::X509(CA_DER)), one anchor;
// the time from TlsClock::now() (None: no validity check)
```

HTTP server and WebSockets (picoserve 0.21, `embassy`, `ws`):

```rust
fn router() -> Router<impl PathRouter> {
    Router::new()
        .route("/", get_service(File::html(PAGE)))
        .route("/settings", post(save))                 // Form<T>: 400 if it fails
        .route("/live", get(|up: WebSocketUpgrade| async move { up.on_upgrade(Live) }))
}
#[embassy_executor::task(pool_size = 3)]               // one connection per task
async fn web(id: usize, stack: Stack<'static>) -> ! {
    let app = router();
    picoserve::Server::new(&app, &CONFIG, &mut http)
        .listen_and_serve(id, stack, 80, &mut rx, &mut tx).await.into_never()
}
```

MQTT 5 (rust-mqtt 0.6, `v5`, `alloc`):

```rust
let mut buffer = AllocBuffer;                          // a heap buffer per packet
let mut client: Client<'_, '_, _, AllocBuffer, 1, 1, 1, 0, 1, 0, 0> =
    Client::with_session(session, &mut buffer);        // Session<1, 1, 1, 0, 0>
let connected = client.connect(&mut socket, &options, Some(id)).await?;
let packet = client.publish(&options, payload).await?; // Some(id) at QoS 1
let header = client.poll_header().await?;              // cancel-safe: may go in select
match client.poll_body(header).await? {                // not cancel-safe
    Event::PublishAcknowledged(ack) => {}              // ack.packet_identifier
    Event::Publish(message) => {}                      // message.topic, .message
    _ => {}
}
// After a reconnection with session_present: republish(packet, &options, payload)
```

- `ConnectOptions::new().keep_alive(..).session_expiry_interval(..).will(..)`, and
  `.clean_start()` only the first time. Ping at half the keep-alive; a socket timeout
  of one and a half.
- Drop no `TcpSocket` without `close()` or `abort()` and a `flush()`: a dropped one
  sends nothing.
- Tests: `Lan::new().serve(port, move || files.peer())`, `lan.dial(80,
  HttpRequest::get("/"))`, `TlsServer::new(cert, key)?.wrap(peer)`, `Broker::new()`
  with `publish`, `drop_next_publish`, `messages`, `retained` and `log`;
  `Air::new().access_point(..).network(Network::Lan(lan.clone())).epoch(secs)`.

## Bluetooth LE (Chapter 20, S3 on a board)

esp-radio's controller (`ble`, `unstable`) under trouble-host 0.7.0 (`peripheral`,
`gatt`, `derive`, `default-packet-pool`) on bt-hci 0.9:

```rust
let connector = BleConnector::new(peripherals.BT, Default::default())?; // needs a heap
let controller: ExternalController<_, 20> = ExternalController::new(connector);
let mut resources: HostResources<_, DefaultPacketPool, 1, 1> = HostResources::new();
let stack = trouble_host::new(controller, &mut resources)
    .set_random_address(Address::random(address))   // LSB first, top two bits set
    .build();
let (mut runner, mut peripheral) = (stack.runner(), stack.peripheral());
// runner.run() must run all the time: select it with the application

#[gatt_server]
struct Server { env: Env }
#[gatt_service(uuid = service::ENVIRONMENTAL_SENSING)]
struct Env {
    #[characteristic(uuid = characteristic::TEMPERATURE, read, notify)]
    temperature: i16,                                 // 0.01 °C; i16::MIN unknown
}
let server = Server::new_with_config(GapConfig::Peripheral(PeripheralConfig {
    name: &name, appearance: &appearance::sensor::GENERIC_SENSOR }))?; // once!

let advertiser = peripheral.advertise(&AdvertisementParameters::default(),
    Advertisement::ConnectableScannableUndirected { adv_data, scan_data }).await?;
let conn = advertiser.accept().await?.with_attribute_server(&server)?;
match conn.next().await {
    GattConnectionEvent::Disconnected { reason } => {}
    GattConnectionEvent::Gatt { event: GattEvent::Write(w) } => {
        let ok = w.with_data(|_offset, bytes| check(bytes)); // before it is stored
        w.reject(AttErrorCode::VALUE_NOT_ALLOWED)?.send().await;  // or accept()?
    }
    GattConnectionEvent::Gatt { event } => event.accept()?.send().await,
    _ => {}
}
server.env.temperature.notify(&conn, &value, true).await?; // only if subscribed
```

- AD structures: `AdStructure::encode_slice(&[Flags(LE_GENERAL_DISCOVERABLE |
  BR_EDR_NOT_SUPPORTED), CompleteServiceUuids16(..)], &mut [0; 31])`; the name in the
  scan response.
- `accept` can wait forever if the link ends before it sees it (0.7.0): wrap it in
  `with_timeout` and advertise in rounds.
- ATT errors: `0x03` Write Not Permitted, `0x0A` Attribute Not Found (the end of a
  discovery), `0x0D` Invalid Attribute Value Length, `0x13` Value Not Allowed. HCI
  reasons: `0x13` the central left, `0x3E` Connection Failed to be Established.
- Tests on the host: `lab_central::link(mac)` gives a `VirtualController` (wrap it in
  `ExternalController`) and a `Central`: `advertisement()`, `connect()`,
  `disconnect()`, `commands()`, `note()`, `trace()`; `Client::new(&central)` with
  `services`, `characteristics`, `descriptors`, `find`, `read`, `write`, `subscribe`,
  `notification`, `exchange_mtu`. One server per test program: one file per scenario.
  Dev-dependencies: embassy-time `std` and `generic-queue-16`, critical-section `std`,
  futures-executor.

## Storage (Chapter 21)

Flash (esp-hal's `flash`, **unstable**), partitions found by label
(esp-bootloader-esp-idf 0.7, features `unstable-hal` and `embedded-storage`), and
`sequential-storage` =8.0.2 on top:

```rust
let mut flash = Flash::new(peripherals.FLASH, Config::default())?; // esp_hal::flash
let mut buf = [0; PARTITION_TABLE_MAX_LEN];
let table = partitions::read_partition_table(&mut flash, &mut buf)?;
let entry = table.iter().find(|e| e.label_as_str() == "settings").ok_or(..)?;
let region = entry.as_flash_region(&mut flash)?;       // addresses from 0; NorFlash
let nor = BlockingAsync::new(region);                  // async traits, blocking inside

let config = MapConfig::try_new(0..size)?;             // whole pages, at least two
let mut map = MapStorage::new(nor, config, Cache::new_uncached());
map.store_item(&mut buf, &KEY, &value).await?;         // Key, Value traits
let value: Option<T> = map.fetch_item(&mut buf, &KEY).await?;

let mut log = QueueStorage::new(nor, QueueConfig::try_new(0..size)?, Cache::new_uncached());
log.push(bytes, true).await?;                          // true: drop the oldest when full
let mut entries = log.iter().await?;                   // next(&mut buf), oldest first
```

- `Config::default()` parks the second core for each operation
  (`MultiCoreStrategy::AutoPark`); `MultiCoreStrategy::Error` returns `OtherCoreRunning`
  instead (Chapter 22). `Flash::write` and `erase` are `unsafe` and reach the whole
  chip; a region keeps to its partition. Neither erases before it programs.
- esp-hal 1.3 must be built at `opt-level` 2 or 3: `[profile.release.package.esp-hal]
  opt-level = 2`, and the same for `dev`.
- espflash takes the table as `--partition-table partitions.csv`; `tools/fw.py` passes
  a crate's own.
- SD cards (S3 in esp32sim): esp-hal's
  `SdHostController::new(SDHOST, ..)?.slot::<0>(..)`, the pins, `into_async()`;
  `sdio::BlockDevice::new_sd_card(slot, hz, Delay).await`; then embedded-sdmmc's
  `VolumeManager::new(Card::new(card), clock)`, `open_volume(VolumeIdx(0))`,
  `open_root_dir()`, `open_file_in_dir(name, Mode::ReadWriteCreateOrAppend)`. `Card`
  (`ch21-storage`) makes the async card the blocking `BlockDevice` embedded-sdmmc takes.
- Emulator: `--flash-file F` keeps the flash in a file from one run to the next
  (exactly `--flash-mb` in size; written back at exit); `--flash-out F` only dumps it.
  `tools/fw.py ... run -- --flash-file F` writes the new program on top and keeps
  the data partitions.
- Tests: `sim.power_off()` returns a `FlashImage`, `Sim::builder(&fw).flash(image)`
  boots with it, `SdCard::new(lab_card::format(32)?)` and `.sd_card(&card)` put a card
  in the slot, `lab_card::read(&card.image(), name)` reads a file back.

## Watchdogs, kept memory and updates (Chapter 23)

```rust
let mut rwdt = Rtc::new(peripherals.RTC_TIMER).rwdt;   // esp_hal::rtc_cntl
rwdt.set_timeout(RwdtStage::Stage0, esp_hal::time::Duration::from_millis(2000));
rwdt.enable();                                         // stage 0 ResetSystem, others Off
rwdt.set_stage_action(RwdtStage::Stage1, RwdtStageAction::ResetCpu); // after enable
rwdt.feed();
let reason: Option<SocResetReason> = esp_hal::system::reset_reason();
let cause = esp_hal::system::wakeup_cause();          // after a sleep (S3)
let by_timer = cause.contains(WakeupSource::Timer);   // the RTC timer woke it

#[esp_hal::ram(unstable(rtc_fast, persistent))]       // zeroed after a power-on only
static KEPT: [portable_atomic::AtomicU32; 7] = [const { AtomicU32::new(0) }; 7];

#[unsafe(no_mangle)] pub fn custom_pre_backtrace() { /* write a record */ }
#[unsafe(no_mangle)] pub fn custom_halt() -> ! { esp_hal::system::software_reset() }

let mut buf = [0; PARTITION_TABLE_MAX_LEN];
let mut ota = OtaUpdater::new(&mut flash, &mut buf)?;  // esp_bootloader_esp_idf::ota_updater
let (mut slot, which) = ota.next_partition()?;        // AutoFlashRegion of the other slot
slot.erase(offset, offset + 4096)?;                   // a write does not erase first
slot.write(offset, &sector)?;                         // 4-byte aligned, or Error::NotAligned
ota.activate_next_partition()?;                       // otadata selects it
ota.set_current_ota_state(OtaImageState::New)?;       // then a reset
ota.selected_partition()?; ota.current_ota_state()?;  // the selected slot, not the running one
table.booted_partition()?;                            // the running slot
```

- `RwdtStageAction`: `Off`, `Interrupt`, `ResetCpu`, `ResetCore`, `ResetSystem`; reset
  reasons on the S3 `CpuRtcWdt`, `CoreRtcWdt`, `SysRtcWdt`; `software_reset` gives
  `CoreSw` on the S3 and `CpuSw` on the S31.
- The timer groups' watchdogs: `TimerGroup::new(TIMG1).wdt`, with `MwdtStage`.
- esp-backtrace features `custom-pre-backtrace` and `custom-halt` call the two functions
  by name; link the crate that defines them (`use that_crate as _;`).
- `OtaImageState`: `New`, `PendingVerify`, `Valid`, `Invalid`, `Aborted`, `Undefined`;
  `#[non_exhaustive]`, so a `match` needs a `_` arm.
  espflash 4.7.0's bootloader skips `Invalid` slots but does not roll back by itself.
- Sleep (S3, esp-hal 1.3.0): `LowPower::new(peripherals.LPWR)`,
  `set_wakeup_deadline(Instant)`, `sleep_light(RtcSleepConfig::default())`,
  `sleep_deep(RtcSleepConfig::deep()) -> !`; automatic light sleep through
  `esp_rtos::sleep::configure(LPWR)` and `esp_rtos::start_with_idle_hook`, held off by a
  `WakeLock`.

## Boards of your own (Chapter 24)

A board model is a type that implements esp32sim's `esp_soc::BoardModel` (in
`esp-soc/src/board.rs`). Every method but `name` has a default, so a board writes only
what it uses:

```rust
impl BoardModel for LabBoard {
    fn name(&self) -> &'static str { "lab-board" }
    fn i2c_devices(&mut self) -> Vec<(u8, u8, Box<dyn I2cDevice>)> { /* (bus, address, model) */ }
    fn uses_gpio_edges(&self) -> bool { true }      // the default; false: no advance_to on the S3
    fn advance_to(&mut self, cycle: VirtualCycle) { /* the chip's time, in the board's clock */ }
    fn report(&self) -> String { /* lines for the end of the run */ }
    // gpio_changes, gpio_output_at, take_edges, input_levels, rmt_frame, uart_tx,
    // uart_rx, touch_at, touch_contact, lcd_frame, leds, display, guest_reset, …
}
```

A part on SPI answers each transaction itself; the bytes reach memory by DMA on both
chips. `ThermocoupleBoard` (`lab-board`) follows chip select and answers with a
MAX31855's frame:

```rust
fn gpio_changes(&mut self, changes: &[(u8, bool)]) { /* chip select: before the transfer */ }
fn spi_transfer(&mut self, host: u8, tx: &[u8], rx_len: usize) -> Vec<u8> {
    /* host 2 or 3; return rx_len bytes for MISO; the default is all 0xFF */
}
// uses_spi_pins() + spi_transfer_pins(host, pins, tx, rx_len): the routes, S3 only
```

| Item | What it is | Note |
| --- | --- | --- |
| `VirtualCycle` | a `u64` count of the board's clock | `Chip::board_clock_hz()`: 240 MHz on the S3, nanoseconds (1 GHz) on the S31 |
| `SimBuilder::board_model(model)` | boots the chip on your model | `.board(..)` still names the carrier, which sets flash, PSRAM and the S31's flash part |
| `SharedDevice<D>` | a device model a test holds | is itself an `I2cDevice`, so a board can put it on the bus |
| `esp32sim_s3::board::make_board(name)` | `Option<esp_soc::Board>`, a `Box<dyn BoardModel>` of esp32sim's | wrap it and forward every call to keep the carrier's parts; `esp32sim_s31::board` on the S31 |
| `Chip::soc_name()` | `"esp32s3"`, `"esp32s31"` | what a socket peer is told |

`lab-board` (`code/host`) is the Lab Monitor's: the carrier as esp32sim models it, with
the sensor board's AHT20, BMP280, INA226 (0x41), TCS34725 and AMG8833 (0x68) added:

```rust
let board = LabBoard::new(Chip::S3)?                     // waveshare-lcd4b; S31: mosaico
    .with_environment(Environment::steady(Conditions::default())
        .then(Duration::from_secs(6), |lab| Conditions { air: 30.0, ..lab }))
    .with_extras(Extras::LCD4B)?;                        // Chapter 25: the ring, an MPU-6500
let sensors = board.sensors();                           // SharedDevice handles to the five
let mut sim = Sim::builder(&firmware).board(board.base()).board_model(board).boot()?;
```

A board in another process: `--board socket:PATH` (or `tcp:HOST:PORT`), one JSON
object per line in each direction (`docs/socket-board.md`). The peer says in its
`hello` which pins and UARTs it wants, and promises `quiet_until` and `latency`; the
emulator sends `sync` and waits for `done`. GPIOs and UARTs cross, I²C and SPI do not.
The book's peer is `lab-heater`; a harness line's `peer=lab-heater` makes
`run_examples.py` start it on a socket and pass `--board socket:...`.

- **S31:** its bus calls `advance_to` (in nanoseconds), `i2c_devices`, `gpio_changes`,
  `spi_transfer` and the input hooks, but not `gpio_output_at`, `uart_tx`, `uart_rx`,
  `released_inputs`, `touch_at` or `lcd_frame`; the CLI refuses `socket:` on it.
- esp-hal's `Uart::new` returns on the S3 since esp32sim's #478, and the heater rig
  answers a bench computer on UART1; on the S31's UART1 it still never returns (Trial
  T14).
- The CLI cannot load a board of your own: `--board` takes esp32sim's boards and
  `socket:`. A model called at every tick wants `opt-level = 3` in the host's dev
  profile (Chapter 25).

## One firmware, two boards (Chapter 25)

```toml
[dependencies]
bsp-lcd4b = { path = "../bsp-lcd4b", optional = true }
bsp-mosaico = { path = "../bsp-mosaico", optional = true }

[features]
s3 = ["dep:bsp-lcd4b", "bsp-lcd4b/s3", "esp-hal/esp32s3", ...]
s31 = ["dep:bsp-mosaico", "bsp-mosaico/s31", "esp-hal/esp32s31", ...]
ble = ["bsp-lcd4b?/ble", "esp-radio/ble", ...]   # `?`: only if the crate is on
```

```rust
#[cfg(feature = "s3")] pub use bsp_lcd4b as bsp;   // the only chip cfg: the board is `bsp`
#[cfg(feature = "s31")] pub use bsp_mosaico as bsp;

// The board crate says how much internal RAM the heap takes: the bootloader's
// 64 KiB on both chips, and 16 KiB of main RAM as well on the S31.
esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: bsp::RECLAIMED_HEAP);
if bsp::DRAM_HEAP != 0 {
    esp_alloc::heap_allocator!(size: bsp::DRAM_HEAP);
}
// In a host test, the product's board: the ring and the tilt sensor on the S3 only.
let board = LabBoard::new(Chip::S3)?.with_extras(Extras::LCD4B)?; // S31: no extras
```

- The S3's main stack is whatever main RAM leaves after the statics: read `_stack_end`
  and `_stack_start` with `nm`. esp32sim does not fire esp-hal's stack guard (Chapter
  25).
- Host tests of a board model called every tick: `[profile.dev.package.NAME]
  opt-level = 3` in the host workspace.
- A partition table past 4 MiB: espflash's `--flash-size` (`fw.py` passes it to
  `save-image`; `fw.py flash` leaves the size to espflash, which reads the board's). The
  capstone's has two 3 MiB slots, `settings`, `log` and a one-sector `marker`.
- The update marker (`lab_core::update`): the updater writes `Marker::new(slot)` to its
  own sector before `activate_next_partition`, and the boot decides with
  `AtBoot::decide(running_is_selected, selected_state, marked)`: `Trial`, `RollBack`,
  `RolledBack`, `Settled` or `NeverStarted`. A selected, marked slot that was never
  claimed (the power went off between the activation's two `otadata` writes) counts as
  `Trial`; `NeverStarted` is a marked slot the bootloader skipped, whose activation the
  firmware finishes.

## The application descriptor

```rust
esp_bootloader_esp_idf::esp_app_desc!();
```

ESP-IDF's second-stage bootloader, which both chips boot through, looks for an
application descriptor in every image. The macro without arguments fills it from the
crate's `CARGO_PKG_NAME` and `CARGO_PKG_VERSION`, the build time and a few constants,
and places it in a static named `ESP_APP_DESC`. The nine-argument form takes every
field as an argument, among them `secure_version`, except the magic word and the ELF's
hash. espflash 4 checks for the descriptor when it writes an image and stops with
an error if it is missing, unless you pass `--ignore-app-descriptor`.

The same crate reads the partition table and handles OTA updates (Chapters 21 and 23).
`PartitionEntry::as_flash_region` returns a `Result`, and the partition table, flash and
OTA APIs need the crate's `unstable-hal` feature.

Reading it back, as `ch26_version` does (Chapter 26):

```rust
let desc = &ESP_APP_DESC;                               // in flash, as espflash left it
println!("{} {}", desc.project_name(), desc.version()); // Cargo.toml's name and version
println!("built {} {}", desc.date(), desc.time());      // when esp-bootloader-esp-idf was built
let digest: &[u8; 32] = desc.app_elf_sha256();          // written by espflash after the link
let secure = desc.secure_version();                     // ESP_BOOTLOADER_ESP_IDF_CONFIG_SECURE_VERSION
let counter: u16 = esp_hal::efuse::read_field_le(esp_hal::efuse::SECURE_VERSION);
let secure_boot = esp_hal::efuse::read_bit(esp_hal::efuse::SECURE_BOOT_EN);
```

- The date is that of the crate's last build in the target directory, not the
  program's; `SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)` makes it the commit's, and
  the build reproducible byte for byte.
- A commit from `build.rs`: run `git rev-parse --short=12 HEAD`, pass it with
  `cargo::rustc-env=NAME=...`, and `cargo::rerun-if-changed` on `.git/HEAD` and the
  branch's ref.
- Keep every ELF you ship under its SHA-256: only the matching ELF turns a device's
  backtrace into names (`espflash monitor --elf`).

## On a board (Chapter 26)

espflash 4.7.0 (S31 from 4.5.0). `tools/fw.py s3|s31 flash` runs the first line with
the crate's partition table; every chapter's checklist starts from it.

```sh
espflash flash --monitor --chip esp32s3 --partition-table partitions.csv ELF
espflash monitor --elf ELF                 # Ctrl-R resets, Ctrl-C leaves; -L defmt
espflash board-info --chip esp32s3         # chip, revision, flash size, MAC, security eFuses
```

| Flag | Effect |
| --- | --- |
| `--port /dev/ttyACM0` | the port (also `ESPFLASH_PORT`, or `espflash_ports.toml`) |
| `--before no-reset` | after a manual reset into download mode: hold BOOT, press RESET, release BOOT |
| `--erase-parts LABELS`, `--erase-data-parts` | erase named partitions, or partitions by subtype, on the way; `flash` never touches `otadata` or the data partitions by itself |
| `--no-skip`, `--no-verify` | write unchanged regions too; skip the check after writing |
| `--bootloader FILE` | another second-stage bootloader (one built with rollback, Chapter 23) |
| `--ignore-app-descriptor` | accept an image without `esp_app_desc!` |
| `--non-interactive` | for scripts: no questions |

- After an update has selected `ota_1`, a fresh flash writes `ota_0` and the
  bootloader still starts `ota_1`: `tools/fw.py s3 flash -p lab-monitor --bin
  lab_monitor -- --erase-parts otadata,marker` (the marker is Chapter 25's).
- Size: espflash's `App/part. size` line for the image against its slot;
  `xtensa-esp32s3-elf-size -A ELF` (or `riscv32-esp-elf-size`) for the sections;
  `cargo bloat --crates` (cargo-bloat 0.12.1, with fw.py's target directory and C
  variables) or `xtensa-esp32s3-elf-nm --size-sort -S -C` for what is large.
- A debugger on the S3's built-in USB-JTAG: `openocd -f board/esp32s3-builtin.cfg`
  (Espressif's fork), then `xtensa-esp32s3-elf-gdb -ex "target extended-remote :3333"
  ELF`; probe-rs 0.29.1 supports the S3 too.

> [!NOTE]
> **S31:** espflash 4.7.0 flashes it with a stub and a bundled bootloader built as an
> ESP-IDF preview target; the book has not tried it on an ESP-Mosaico. No OpenOCD
> configuration and no probe-rs target for the S31 yet.

## Tests (Chapter 10)

A driver against `embedded-hal-mock` 0.11.1 (features `eh1`, `embedded-hal-async`),
run with `embassy_futures::block_on`:

```rust
let expected = [Transaction::write_read(0x48, vec![0x00], vec![0x19, 0x00])];
let mut tmp102 = Tmp102::new(Mock::new(&expected), Address::Ground);
assert_eq!(block_on(tmp102.temperature()), Ok(Temperature::from_celsius(25)));
tmp102.release().done();                           // every expectation used
// Transaction::write(addr, bytes), ::read(addr, answer), .with_error(ErrorKind::...)
// CheckedDelay::new(&[delay::Transaction::async_delay_ms(35)])
```

Firmware in esp32sim, through `sim-harness`:

```rust
let firmware = Firmware::build(Chip::S3, "ch10-testing", "ch10_alarm")?;
let tmp102 = SharedDevice::new(PointerThermometer::tmp102());
let mut sim = Sim::builder(&firmware)               // .board(Board::WaveshareLcd4b), .script(..)
    .i2c_device(0, 0x48, &tmp102)
    .boot()?;
sim.run_until_console("(sampled at 2000 ms)", Duration::from_secs(5))?;
tmp102.borrow_mut().set_temperature(30.0);
let at = sim.run_until_console("alarm raised", Duration::from_secs(2))?;
sim.disconnect_i2c(0, 0x48)?;                       // connect_i2c(0, 0x48, &tmp102)
sim.run_for(Duration::from_secs(1))?;               // press("btn1", hold), frame(), report()
sim.turn_knob(-2)?;                                 // leds(): the board's LEDs, [[r, g, b]; n]
sim.set_voltage(3, 1.8)?;                           // push_microphone(1, &frames), audio()
golden::check(&path, &sim.program_lines())?;        // SIM_BLESS=1 rewrites
```

What later chapters added to `sim-harness`, beside the sections above that use them:

| Item | Chapter | What it does |
| --- | --- | --- |
| `Firmware::esp32sim_demo(chip, name)` | 17 | a demo image from esp32sim's browser page |
| `SimBuilder::board(Board::WaveshareLcd4b)`, `.script(text)`, `.imu_motion(1)` | 10, 14, 17 | the board, a script and the motion script, as the CLI's flags |
| `sim.frame()?` | 11, 14, 17 | `Frame`: `pixel(x, y)`, `rows()`, `save_png(path)` |
| `sim.turn_knob(n)`, `sim.leds()?` | 12 | the encoder, the board's LEDs as `[r, g, b]` |
| `sim.set_voltage(pin, v)`, `sim.push_microphone(port, &frames)`, `sim.audio()` | 13, 25 | ADC input, I²S input, captured audio (`Audio::between`) |
| `TouchScript`, `touch::{circle, line, polyline}` | 15 | touch strokes as script text |
| `.air(Air)`, `sim.set_air`, `sim.clear_air`, `Collector`, `Lan`, `TlsServer`, `Broker` | 18, 19 | the network around the chip |
| `sim.power_off()`, `.flash(image)`, `.sd_card(&card)` | 21 | power cuts and SD cards |
| `sim.now()`, `sim.reboots()` | 10, 23 | emulated time; resets since power-on |
| `.board_model(model)`, `Chip::board_clock_hz`, `Chip::soc_name` | 24 | boards of your own |

`firmware-tests` holds every chapter's emulated tests, in files named after their
chapter (`tests/chNN_*.rs`); `cargo +stable test -p firmware-tests --test
ch24_board_models` runs one.

## Where the two chips differ

| Topic | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| target and toolchain | `xtensa-esp32s3-none-elf`, `+esp-1.100`, `-Zbuild-std=core,alloc` | `riscv32imafc-unknown-none-elf`, `+stable` |
| chip feature | `esp32s3` (book: `s3`) | `esp32s31` (book: `s31`) |
| `CpuClock::max()` | 240 MHz | 320 MHz |
| interrupt priorities | `Priority1`–`Priority3` | `Priority1`–`Priority8` |
| SPI DMA channel | `DMA_CH0` (AHB GDMA) | `DMA_AXI_CH0` (AXI GDMA) |
| missing in esp-hal 1.3.0 | — | LEDC, MCPWM |
| radio (esp-radio 1.0.0-rc.0) | Wi-Fi and BLE; esp32sim runs the Wi-Fi only (Chapter 20) | Wi-Fi and BLE; esp32sim has no S31 Bluetooth |
| sleep (esp-hal 1.3.0) | `LowPower`: light and deep sleep | `LowPower` as well; not tried in esp32sim (Chapter 23) |
| in esp32sim (Chapter 23) | RTC watchdog at half time; deep sleep ends at the RTC timer only, light sleep never | watchdogs do not count; a reset clears LP memory |
| MAC address in esp32sim (Chapter 19) | in the eFuse | none on a bare chip: set one before the radio starts; `--board mosaico` has one |
| a board of your own (Chapter 24) | the hooks Chapter 24 uses; `socket:` boards | fewer hooks (no UART, no `gpio_output_at`); no `socket:` |
| the Lab Monitor (Chapter 25) | chime on the ES8311, WS2812 ring on the RMT, tilt sensor, BLE build | on-screen ring and alarm only |
| flashing (espflash 4.7.0, Chapter 26) | supported; every emulated program run on a board (Appendix I) | supported, with a preview bootloader; not tried on a board |
| debugger (Chapter 26) | OpenOCD on the built-in USB-JTAG; probe-rs 0.29.1 | none yet in either |

Appendix D compares the chips themselves; Appendix E lists what esp32sim models on each.
