# Reading Older esp-rs Code

Most Rust code for Espressif chips that you find online was written for releases that
no longer exist in the same shape. esp-hal reached 1.0 with a smaller stable API,
crates were merged and renamed, Embassy changed how tasks are spawned, embedded-hal
went from 0.2 to 1.0, and the tools moved too. A blog post from two years ago, an
answer on a forum, or an example in a crate's repository may each use a different
generation of these crates, and the compiler errors you get from mixing them rarely
point at the real cause.

This appendix helps you read that code and carry its ideas over to the stack the book
uses: esp-hal 1.3.0, esp-rtos 0.5.0, esp-radio 1.0.0-rc.0, embassy-executor 0.10.0,
embedded-hal 1.0 and espflash 4.7.0 (Chapter 1 and Appendix A have the full list). Each
section explains what changed and why, then gives a table of old and new names. Code
written for esp-hal 1.2, the release the book used before it moved to 1.3, is older
code too: "esp-hal 1.2 to 1.3" below lists what changed between the two.

The version facts here come from the changelogs and migration guides inside the crates'
published sources (esp-rtos, esp-radio, esp-alloc, esp-println, esp-backtrace,
esp-bootloader-esp-idf, embassy-executor, embassy-time, embassy-sync and embedded-hal),
and from the book's plan. esp-hal's own changelog and migration guides are not in the
published crate; they live in its repository (`esp-hal/CHANGELOG.md` and
`esp-hal/MIGRATING-*.md`), where the guides from 0.20 to 1.2 were read for this
appendix; the changes of 1.3 were read from the published 1.3.0 sources and the book's
own move to that release. Since 1.0, the repository's `main` keeps only the 1.x guides;
the older ones are at the release tags, such as `v0.23.1` and `esp-hal-v1.0.0`.

## Dating a piece of code

Before you port anything, find out which generation it belongs to. Five places tell you:

- **`Cargo.toml`.** An `esp-hal` version below 1.0, or crates named `esp-hal-embassy`,
  `esp-wifi` or `esp32s3-hal`, mark older code. So does an
  `embedded-hal = "0.2"` dependency in a driver crate.
- **Imports.** `use esp_hal::prelude::*`, `esp_hal::clock::ClockControl`,
  `esp_hal::peripheral::Peripheral` and `esp_hal::entry` do not exist in esp-hal 1.3.0.
- **The entry point.** `#[entry]` is older; `#[esp_hal::main]` and
  `#[esp_rtos::main]` are current.
- **The app descriptor.** Code without `esp_bootloader_esp_idf::esp_app_desc!()`
  predates esp-bootloader-esp-idf 0.1.0 (3 June 2025), and espflash 4 will not write
  its image without `--ignore-app-descriptor` (Appendix B).
- **Toolchain files.** A `rust-toolchain.toml` with `channel = "esp"` for an Xtensa
  chip, or a nightly channel for a RISC-V chip, comes from an older template.

The crates that were renamed or merged:

| Old crate | Today | Since | Note |
| --- | --- | --- | --- |
| `esp32s3-hal` and the other per-chip HALs | `esp-hal` with a chip feature (`esp32s3`, `esp32s31`) | — | embassy-executor 0.4.0's changelog (December 2023) names `esp-hal` and `esp32s3-hal` side by side |
| `esp-hal-embassy` | `esp-rtos` with the `embassy` feature | esp-rtos 0.1.0, 13 October 2025 | "merged into `esp-rtos`" (#4172) |
| `esp-wifi` | `esp-radio` | esp-radio 0.16.0, 13 October 2025 | renamed (#3858) |
| `esp-ieee802154` | part of `esp-radio` | esp-radio 0.16.0 | folded in (#3861) |
| `esp-storage` (`FlashStorage`) | esp-hal's `flash` module (`esp_hal::flash::Flash`) | esp-storage 0.11.0, esp-hal 1.3.0 | "deprecated in favor of `esp_hal::flash`" (#6314) |
| `esp-hal-smartled` | still a companion crate, now in `esp-hal-community`; 0.18.0, the latest, requires esp-hal ~1.2 | — | the book writes its own encoder; see "WS2812 LEDs" below |

## esp-hal before 1.0

Older esp-hal code threads two things through every call: a `clocks` value that tells
each driver how fast the bus runs, and peripherals passed as `impl Peripheral<P = ...>`
and turned into references with `into_ref()`. Pins came out of an `Io` struct
(`io.pins.gpio2`). Drivers took their pins and settings as constructor arguments, and
rates were written with the `fugit` crate's extension methods, such as `100.kHz()`.

esp-hal 1.x removes both threads. `esp_hal::init` configures the clocks once and returns
`Peripherals`, whose fields are the peripherals themselves, each a value with a
lifetime (`GPIO2<'static>`); a driver that needs one takes it by value, or a shorter
loan of it through `reborrow()`. Drivers are built with a `Config` value and builder
methods, and their constructors return `Result` because a configuration can be
impossible. Most drivers start blocking and become async with `into_async()`. And the
API is split into a stable part and an `unstable` part that may still change between
minor releases; the book enables `unstable` (Chapter 1).

| Typical older code | esp-hal 1.3.0 | Changed in | Note |
| --- | --- | --- | --- |
| `Peripherals::take()`, `SystemControl::new(...)`, `ClockControl::max(...).freeze()` | `esp_hal::init(Config::default().with_cpu_clock(CpuClock::max()))` | 0.21.0 | returns `Peripherals`; no `clocks` value anywhere |
| `#[entry] fn main() -> !` | `#[esp_hal::main] fn main() -> !` | 0.23.0 | async programs use `#[esp_rtos::main]` |
| `use esp_hal::prelude::*;` | explicit imports | 0.23.0 | there is no prelude |
| `Io::new(peripherals.GPIO, peripherals.IO_MUX)`, then `io.pins.gpio2` | `peripherals.GPIO2` | 0.22.0 | `Io::new(peripherals.IO_MUX)` remains, for a GPIO interrupt handler (**unstable**) |
| `Output::new(pin, Level::Low)` | `Output::new(pin, Level::Low, OutputConfig::default())` | 1.0.0-beta.0 | drive mode, strength and pull are in `OutputConfig` |
| `Input::new(pin, Pull::Up)` | `Input::new(pin, InputConfig::default().with_pull(Pull::Up))` | 1.0.0-beta.0 | |
| `impl Peripheral<P = T> + 'd`, `into_ref()`, `PeripheralRef` | the peripheral type with a lifetime, `reborrow()` | 1.0.0-beta.1 | no `Peripheral` trait in 1.x |
| `I2C::new(i2c, sda, scl, 100.kHz(), &clocks)` | `I2c::new(i2c, Config::default())?.with_sda(sda).with_scl(scl)` | 0.21.0 to 0.23.0 | renamed `I2c` in 0.21.0; a `Config` and `with_sda`/`with_scl` in 0.22.0; a `Result` in 0.23.0 |
| `Spi::new(spi, 100.kHz(), SpiMode::Mode0, &clocks)` and pin arguments | `Spi::new(spi, Config::default().with_frequency(..).with_mode(Mode::_0))?.with_sck(..)` | 0.22.0 to 0.23.0 | pins through `with_*` |
| `fugit` rates (`100.kHz()`, `HertzU32`) | `esp_hal::time::Rate::from_khz(100)` | 1.0.0-beta.0 | esp-hal has its own `Rate`, `Instant` and `Duration` |
| `Delay::new(&clocks)` | `Delay::new()` | | no `clocks` value to pass |
| a DMA channel obtained from a `Dma` driver and configured first | `.with_dma(peripherals.DMA_CH0)` (S31: `DMA_AXI_CH0`) | 0.23.0 | buffers through `dma_buffers!` and `with_buffers` |
| `Rtc::new(peripherals.LPWR)`, then `rtc.rwdt` | `Rtc::new(peripherals.RTC_TIMER)`, then `rtc.rwdt` | 1.2.0 | sleep has its own driver on `LPWR` (Chapter 23) |
| `sleep_deep(&[&timer_wakeup])` with a `TimerWakeupSource` of a duration | `LowPower::new(peripherals.LPWR)`, `set_wakeup_deadline(instant)`, `sleep_deep(RtcSleepConfig::deep())` | 1.2.0 | each driver arms its own wake source; the timer's is an absolute deadline (**unstable**) |
| `#[ram(rtc_fast, persistent)]` | `#[esp_hal::ram(unstable(rtc_fast, persistent))]` | 1.0.0-rc.1 | only for `esp_hal::Persistable` types (Chapter 23) |

"Changed in" names the esp-hal release whose migration guide records the change; a
blank means the guides do not mention it. A short example of the difference. The first
fragment shows the older shape, as esp-hal 0.20's guide and the tutorials of that time
wrote it; it does not compile against any release in this book:

```rust,ignore
// Older shape, illustrative.
let peripherals = Peripherals::take();
let system = SystemControl::new(peripherals.SYSTEM);
let clocks = ClockControl::max(system.clock_control).freeze();
let io = Io::new(peripherals.GPIO, peripherals.IO_MUX);
let mut led = Output::new(io.pins.gpio2, Level::Low);
let delay = Delay::new(&clocks);
```

```rust,ignore
// esp-hal 1.3.0.
let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
let mut led = Output::new(peripherals.GPIO2, Level::Low, OutputConfig::default());
let delay = Delay::new();
```

> [!NOTE]
> **Changed in esp-hal 1.x:** what is stable is what esp-hal promises not to break
> within 1.x. In 1.3.0 the stable modules are `clock`, `gpio`, `i2c`, `spi`, `uart`,
> `time`, `rng`, `system`, `interrupt`, `efuse` and `peripherals`, and even in those
> some items are marked unstable. `delay`, `timer`, `dma`, `psram`, `rmt`, `ledc` and
> the other drivers exist only with the `unstable` feature. Older code used everything
> without a feature flag, so when you port it you need `features = ["unstable"]` for
> much of it, even for `Delay`.

## esp-hal 1.2 to 1.3

esp-hal 1.3.0 and the crates released with it (esp-rtos 0.5.0, esp-bootloader-esp-idf
0.7.0, esp-println 0.19.0, esp-backtrace 0.21.0, esp-alloc 0.12.0, esp-radio
1.0.0-rc.0 and xtensa-lx-rt 0.24.0) need Rust 1.100: `esp-1.100` for the S3 and stable
1.100 for the S31. Most of the changes are in unstable drivers. Code written for
esp-hal 1.2, including this book's earlier code, meets these differences:

| esp-hal 1.2.3 | esp-hal 1.3.0 | Note |
| --- | --- | --- |
| `Rmt::new(peripherals.RMT, Rate::from_mhz(80))?` | `Rmt::new(peripherals.RMT, RmtConfig::default())?` | the tick rate moved to each channel |
| `rmt.channel0.configure_tx(&TxChannelConfig::default())?` | `rmt.tx_channel(peripherals.RMT_CH0, TxConfig::default())?`, or `async_tx_channel` | channels are singletons in `Peripherals` |
| `with_clk_divider(n)`, `with_idle_output(true)`, `with_idle_output_level(l)` | `TxConfig::with_tick_rate(Rate)`, `with_idle_level(Level)` | |
| `with_memsize(n)` | a tuple of adjacent channels, such as `(RMT_CH0, RMT_CH1)` | the first channel gets the RAM blocks of the others |
| `transmit(&codes)` with an end marker at the end | `transmit(&mut self, ..)`, `transmit_async`; the driver adds the end marker | `rmt::Error` split into `TxError` and `RxError`; `PulseCode::try_new` returns a `Result` |
| `Pcnt::new(peripherals.PCNT).unit0` | `Unit::new(peripherals.PCNT0_UNIT0)` | `Unit` has no index parameter |
| `Adc::new(..)`, `enable_pin_with_cal(..)` and their reads return values | the same names return `Result`; reads fail with `adc::Error` | add `?` |
| a burst configuration on the DMA buffer (`BurstConfig`, `ExternalBurstConfig`) | `driver.apply_dma_config(&DmaConfig::default().with_external_burst(DmaExternalBurst::Size64))` | `Preparation::burst_transfer` became `burst_align: Option<BurstSize>` |
| esp-storage's `FlashStorage::new(FLASH)`, `.multicore_auto_park()` | `esp_hal::flash::Flash::new(peripherals.FLASH, Config::default())?` | parks the other core by default (`MultiCoreStrategy::AutoPark`); `MultiCoreStrategy::Error` returns `OtherCoreRunning`; `Flash::write` and `erase` are `unsafe` |
| any `opt-level` for esp-hal | `opt-level` 2 or 3 for esp-hal | `[profile.release.package.esp-hal] opt-level = 2`, and the same for `dev` |
| S3: `FROM_CPU_INTR0` and `FROM_CPU_INTR1` in `Peripherals` | S3: only `FROM_CPU_INTR2` and `FROM_CPU_INTR3` | esp-hal keeps the first two for calls between the cores, through which one core also asks the other to switch threads; the S31 leaves all four free |

On the S31, esp-hal 1.3.0 adds the drivers 1.2.3 lacked for I²S, PCNT, LCD_CAM's RGB
display and camera, PARL_IO, sleep, the temperature sensor, flash and Bluetooth; LEDC
and MCPWM are still missing (Appendix D). The partition and OTA changes of
esp-bootloader-esp-idf 0.7.0 are under "Small renames in the support crates" below.

## esp-hal-embassy to esp-rtos

Older async code used `esp-hal-embassy`, which provided Embassy's executor and time
driver for esp-hal. In October 2025 that crate was merged into esp-rtos, which also
became the preemptive scheduler that esp-radio needs: esp-radio 0.16.0, the first
release under the new name, removed esp-wifi's built-in scheduler, so a project has to
bring one. One crate now owns time, tasks and threads, so
Wi-Fi and Embassy no longer compete for timers.

| Old | New | Note |
| --- | --- | --- |
| `esp-hal-embassy` dependency with a chip feature | `esp-rtos` with `embassy` and the chip feature | esp-rtos 0.1.0 |
| `#[esp_hal_embassy::main]` | `#[esp_rtos::main]` | same shape: `async fn main(spawner: Spawner)` |
| `esp_hal_embassy::init(timg0.timer0)` | `esp_rtos::start(timg0.timer0)` | the timer can also be a SYSTIMER alarm |
| esp-rtos 0.3: `start(timer, sw_ints.software_interrupt0)`, with a `SoftwareInterruptControl` | esp-rtos 0.5: `start(timer)` | 0.3 took a `SoftwareInterrupt<'static, 0>`, 0.4 the `FROM_CPU_INTRn` singleton (#6142) |
| esp-rtos 0.4: `start(timer, peripherals.FROM_CPU_INTR0)`, `start_with_idle_hook(timer, int0, hook)`, `start_second_core(cpu_ctrl, peripherals.FROM_CPU_INTR1, stack, f)` | esp-rtos 0.5: `start(timer)`, `start_with_idle_hook(timer, hook)`, `start_second_core(cpu_ctrl, stack, f)` | the start functions take no software interrupt (#6221); `start_on_second_core_only` remains |
| an interrupt executor built from a `SoftwareInterrupt` | `esp_rtos::embassy::InterruptExecutor::new(peripherals.FROM_CPU_INTR2)` | the singleton since esp-rtos 0.4; on the S3, only `FROM_CPU_INTR2` and `FROM_CPU_INTR3` since esp-hal 1.3 |
| embassy-executor features `arch-xtensa`, `arch-riscv32`, `integrated-timers`, `task-arena-size-*` | no features | esp-rtos supplies the executor; its docs say not to enable `arch-*`, which embassy-executor 0.10 calls `platform-*` |

> [!NOTE]
> Documentation can lag behind code. The crate-level docs of esp-radio 1.0.0-beta.1
> showed `esp_rtos::start(timg0.timer0)` with one argument while esp-rtos 0.4.0 needed
> two; with esp-rtos 0.5.0 one is right again. When an example and the source disagree,
> the source in `~/.cargo/registry/src/` is right.

## esp-wifi to esp-radio

The radio crate changed more than any other on the way to the book's version, because
its authors reshaped it into a stable API: no global init, a controller per radio,
interfaces as singletons, async methods only, and configuration types that cannot hold
an invalid SSID or password. The book pins `=1.0.0-rc.0`, the release that requires
esp-hal ~1.3.0; before that it pinned `=1.0.0-beta.1`, because beta.2 was yanked (plan,
Section 6).

| Old | New | Since |
| --- | --- | --- |
| crate `esp-wifi` | crate `esp-radio` | 0.16.0 |
| `esp_wifi::init(timer, rng, radio_clk)` returning an `EspWifiController` | no init call: start esp-rtos and add an esp-alloc heap first | RNG dropped in 0.16.0, `RADIO_CLK` in 0.15.0, `esp_radio::init()` made private in 0.18.0 |
| `esp_radio::wifi::new(&controller, wifi, config)` returning `(controller, interfaces)` | `WifiController::new(peripherals.WIFI, ControllerConfig)` and `Interface::station()` | 1.0.0-beta series |
| `WifiDevice`, `WifiDeviceMode` | `Interface`, chosen with `Interface::station()` or `Interface::access_point()` | 0.18.0 (as `Interface` and `InterfaceType`; the type is private in 1.0.0-beta.1) |
| `Configuration`, `ClientConfiguration` | `ModeConfig`, `ClientConfig` (0.16.0), then `wifi::Config` and `sta::StationConfig` | `Client` and `Sta` became `Station` in 0.18.0 |
| SSID as a `String`, password as a field | `Ssid` (built with `TryFrom`), `Password`, `AuthenticationMethodConfig` | `Ssid` in 0.18.0; `TryFrom`, `Password` and `AuthenticationMethodConfig` in 1.0.0-beta.1, which rejects oversized values instead of truncating them |
| blocking `start`, `connect`, `scan`; `start_async` | `set_config` starts the controller; `connect_async`, `scan_async`, `wait_for_disconnect_async` | 0.18.0 |
| the `smoltcp` feature | embassy-net (Chapter 18) | removed in 0.18.0 |
| `BleConnector::new(&init, bluetooth)` | `BleConnector::new(peripherals.BT, Default::default())` | 0.18.0 |
| `esp_radio::wifi::ap::AccessPointInfo` | `esp_radio::wifi::scan::AccessPointInfo` | 1.0.0-rc.0 |
| the default country `"CN"`, channels 1 to 13 | `"01"` (world safe mode) with IEEE 802.11d; set a country with `ControllerConfig::with_country_info` (**unstable**) | 1.0.0-rc.0 |

The migration guides inside the esp-radio 1.0.0-rc.0 sources, `MIGRATING-0.17.0.md`,
`MIGRATING-0.18.0.md`, `MIGRATING-1.0.0-beta.0.md` and `MIGRATING-1.0.0-beta.2.md` (from
beta.2 to rc.0), show each change as a diff, and are worth reading before you port any
Wi-Fi code.

> [!NOTE]
> **S31:** esp-radio supports Wi-Fi on the S31 from 1.0.0-beta.1 ("ESP32-S31 Wi-Fi and
> 802.15.4", #6296), and BLE from 1.0.0-rc.0 ("BLE support for the ESP32-S31, including
> BLE and Wi-Fi coexistence", #6332). esp32sim has no BLE on the S31, so the book's S31
> programs leave it out. Older esp-wifi code never targeted the S31 at all.

## WS2812 LEDs and esp-hal-smartled

Older examples drive WS2812 ("NeoPixel") LEDs with a small companion crate,
`esp-hal-smartled`, which encodes the LEDs' timing with the RMT peripheral and
implements the `smart-leds` traits. Such code ties itself to the esp-hal release the
companion crate was built against, so it is the first thing to break when esp-hal moves.

The crate still exists: `esp-hal-smartled` 0.18.0, now published from the
`esp-hal-community` repository, requires esp-hal `~1.2` with its unstable API and wraps
an RMT channel behind the `smart-leds` traits; that requirement keeps it from the
book's esp-hal 1.3.0. The book does not use it, for the reasons Chapter 12 gives. On
the S3, Chapter 12 drives the `atech14` board's ring with esp-hal 1.3.0's RMT driver
(**unstable**) and an encoder of thirty lines in a logic crate, which tests on the
host. On the S31, esp-hal does have an RMT driver, but esp32sim models no RMT on that
chip, so the same colors go out as an SPI bit stream, four SPI bits per LED bit at
3.2 MHz. When you meet
`esp-hal-smartled` in older code, check its `Cargo.toml` for the esp-hal it requires:
each release follows one esp-hal minor version.

## embedded-hal 0.2 to 1.0, and embedded-hal-async

embedded-hal is the set of traits that lets one driver crate run on any HAL (Chapter 9).
Version 1.0 (28 December 2023) cut the 0.2 traits down to those that every HAL could
implement the same way, merged the many small I²C and SPI traits into one each, and
moved non-blocking (`nb`) and serial traits out. Async versions of the same traits live
in `embedded-hal-async` 1.0. A driver written for 0.2 does not accept an esp-hal 1.x
driver, and the compiler error names a missing trait rather than a version mismatch.

| embedded-hal 0.2 | embedded-hal 1.0 | Note |
| --- | --- | --- |
| `digital::v2::OutputPin`, `InputPin` | `digital::OutputPin`, `InputPin` | errors through `ErrorType`; `InputPin::is_high` takes `&mut self` |
| `digital::v2::ToggleableOutputPin` | `digital::StatefulOutputPin::toggle` | |
| `blocking::delay::DelayMs<u32>`, `DelayUs<u32>` | `delay::DelayNs` | `delay_ns`, `delay_us`, `delay_ms`; renamed from `DelayUs` before 1.0 |
| `blocking::i2c::Read`, `Write`, `WriteRead`, `Transactional` | `i2c::I2c` | one trait; `read`, `write`, `write_read` default to `transaction` |
| `blocking::spi::Transfer`, `Write` and a chip-select pin you toggle | `spi::SpiBus` for the bus, `spi::SpiDevice` for one device with its CS | a shared bus needs `SpiDevice` (embassy-embedded-hal, embedded-hal-bus) |
| `serial::Read`, `serial::Write` (`nb`) | `embedded-io` and `embedded-io-async` | the book's stack uses `embedded-io-async` 0.7 |
| `spi::FullDuplex` and other `nb` traits | `embedded-hal-nb` | not used in the book |
| `timer::CountDown`, `adc::OneShot`, `can::*` | removed; HAL-specific APIs, `embedded-can` for CAN | |
| (none) | `embedded_hal_async::{i2c::I2c, spi::SpiBus, spi::SpiDevice, delay::DelayNs, digital::Wait}` | what the book's async drivers take |

Both versions can sit in one dependency graph: the firmware's `Cargo.lock` has
embedded-hal 0.2.7 next to 1.0.0, pulled in by embassy-embedded-hal and embassy-time,
which implement the old traits too for compatibility.
That is harmless as long as the drivers you write and choose use 1.0.

## Embassy before embassy-executor 0.10

Embassy's crates release independently, so older code can be one version behind in
some and three in others. The changes that matter for reading it:

| Old | Today | Since |
| --- | --- | --- |
| `spawner.spawn(blink(led)).unwrap()` | `spawner.spawn(blink(led).unwrap())` | embassy-executor 0.10.0: the error comes from creating the `SpawnToken`, not from spawning |
| feature `task-arena-size-N` to size an arena | none: task pools are static | embassy-executor 0.8.0 |
| `Spawner::for_current_executor().await` | `unsafe { Spawner::for_current_executor() }.await` | embassy-executor 0.8.0 |
| feature `integrated-timers` | none: the timer queue belongs to the time driver | embassy-executor 0.7.0 and embassy-time 0.4.0 |
| feature `arch-xtensa` | the HAL's executor (today esp-rtos) | embassy-executor 0.4.0 |
| `Timer::after(Duration::from_millis(500))` | the same, or `Timer::after_millis(500)` | from embassy-time 0.5.2 `after` takes `impl Into<Duration>` |
| embassy-sync 0.6 or 0.7 | embassy-sync 0.8.0 | 0.8.0 moved to `embedded-io-async` 0.7 |

The book's `Cargo.lock` holds two versions of embassy-sync: 0.8.0, which the book's
crates use, and 0.9.0, which esp-hal 1.3.0 and esp-radio 1.0.0-rc.0 use inside (with
esp-hal 1.2.3 it held three, 0.6.2, 0.7.2 and 0.8.0). A `Channel` or `Mutex` from one
version is a different type from the same name in another, so when a crate's API takes
an embassy-sync type, a type mismatch between two names that look identical usually
means two versions. `cargo tree -i` with the package and its version, such as
`embassy-sync@0.9.0`, shows which crate brings it in.

## `std` on ESP-IDF: esp-idf-hal and esp-idf-svc

A large share of Rust code for Espressif chips is not `no_std` at all. It runs on
ESP-IDF, Espressif's C framework, with FreeRTOS underneath, through the crates
`esp-idf-sys` (bindings), `esp-idf-hal` (drivers) and `esp-idf-svc` (Wi-Fi, HTTP,
MQTT, NVS storage, OTA and the like). ESP-IDF provides enough of an operating system
that Rust's `std` works: `std::thread`, `std::net`, `std::time`, a heap and `String`
without `extern crate alloc`.

You recognize such code by:

- a Rust target ending in `-espidf`, such as `xtensa-esp32s3-espidf` or
  `riscv32imafc-esp-espidf`, instead of `-none-elf`;
- a plain `fn main()` without `#![no_std]`, `#![no_main]` or an entry macro;
- `use esp_idf_svc::...` and `use esp_idf_hal::...`, and an `sdkconfig.defaults` file
  that configures ESP-IDF;
- a build that downloads and compiles ESP-IDF itself, which takes much longer the first
  time than a `no_std` build.

It is a different world, not an older version of this one. The bootloader, the
partition table, the scheduler, the network stack and most drivers are ESP-IDF's C code;
the Rust program calls into them. Little transfers directly to esp-hal: the types,
`Peripherals` and driver constructors are different crates with different APIs. What
does transfer is everything written against traits: drivers that take `embedded-hal`
1.0 traits, logic crates, protocol code, and your understanding of the hardware.

The book takes the `no_std` path for the reasons Chapter 1 gives: you see what an
operating system would otherwise hide (boot, memory, interrupts, scheduling), Embassy's
model fits bare metal, and one Cargo build replaces a C framework. ESP-IDF remains a
good choice for teams that already use it, and esp32sim runs ESP-IDF firmware too: its
`mosaico-demo`, for example, is an ESP-IDF v6.1 program in C that runs LVGL on the
emulated S31 (plan, Section 8.3).

## espflash 2 and 3 to 4

espflash writes images and flashes boards. Older instructions differ from today's in
three ways that cause trouble:

| Older instructions | espflash 4.7.0 | Note |
| --- | --- | --- |
| an image without an app descriptor | `esp_app_desc!()` in the firmware, or `--ignore-app-descriptor` | espflash 4 checks for the descriptor when it flashes or saves an image |
| `--chip` values without `esp32s31` | `--chip esp32s31` | needs espflash 4.5.0 or newer (plan, Section 5.2) |
| `--format direct-boot` | `--format esp-idf`, the default and the only format in 4.7.0 | direct boot was removed in espflash 3.0; older scripts that name it fail |

Older tutorials often run the flasher through Cargo, as `cargo espflash flash --monitor`
(a separate crate from the same project), or set `espflash flash --monitor` as the
`runner` in `.cargo/config.toml` so that `cargo run` flashes the board. The book does
neither, because the firmware runs in the emulator first: `tools/fw.py` calls
`espflash save-image --merge` and hands the image to esp32sim (Appendix A), and for a
board, `fw.py flash` calls `espflash flash --monitor` with the same partition table
(Chapter 26).

Check which espflash runs before you trust an error message. The machine the book was
produced on had espflash 4.1.0 installed globally, which does not know the S31; the book
installs 4.7.0 into `.tools/`, where `fw.py` looks first (plan, Appendix B).

## Toolchains: `esp`, espup and stable RISC-V

The Xtensa cores of the S3 need Espressif's fork of the Rust compiler, installed by
espup. Older instructions say `espup install`, then `cargo +esp build`, or put
`channel = "esp"` in a `rust-toolchain.toml`. That works, but `esp` names whichever
version espup installed last, so the same project can build with different compilers on
two machines, or on one machine a month apart.

| Older instructions | The book | Why |
| --- | --- | --- |
| `espup install` and `+esp` | `espup install --name esp-1.100 --toolchain-version 1.100.0.0` and `+esp-1.100` | a named, pinned version (plan, decision 12) |
| `. ~/export-esp.sh` | `--export-file ~/export-esp-1.100.sh`, then `. ~/export-esp-1.100.sh` | one export file per toolchain |
| `rust-toolchain.toml` in the project | none; `tools/fw.py` chooses `+esp-1.100` or `+stable` per chip | one workspace builds both chips |
| the book's earlier `+esp-1.98` (1.98.1.0) | `+esp-1.100` | esp-hal 1.3.0 and the crates released with it need Rust 1.100 |
| a nightly toolchain and `-Zbuild-std` for RISC-V chips | `+stable`, target `riscv32imafc-unknown-none-elf`, no `build-std` | the S31's target ships a prebuilt `core` and `alloc` (Trial T1) |

A fork and an esp-hal release go together. With esp-hal 1.2.3, the S3 images built by
`esp-1.99` and `esp-1.100` fault at start-up, in esp32sim and on a real S3 board alike,
which is why the book stayed on `esp-1.98` until it moved to esp-hal 1.3.0. It is a
known bug of xtensa-lx-rt 0.23.0, fixed in xtensa-lx-rt 0.24.0 and esp-hal 1.3.0 by
esp-hal's pull request #6497 (Chapter 26 and Appendix A). Code that stays on esp-hal
1.2 should stay on `esp-1.98`; code on esp-hal 1.3 needs Rust 1.100, so `esp-1.100`.

## LVGL bindings: oxivgl versions and the `lvgl` crate

LVGL is a C library, so Rust reaches it through bindings, and the bindings you find
online belong to two families.

**The `lvgl` crate** (0.6.2 at the time of writing) binds LVGL 8 and is not maintained
at the pace of LVGL itself (plan, Section 8.2). LVGL 9 reworked the display and input
driver API and renamed many functions, so LVGL 8 code, in C or through this crate, does
not port line by line to LVGL 9.

**oxivgl** binds LVGL 9, has an esp-hal flush pipeline and an SDL2 backend for the
desktop, and is what Chapters 16 and 17 use. It is pre-1.0 and says it is not
API-stable, so code written for one release may not compile with the next. The book pins
it exactly, `=0.9.2` (plan, Section 6), and the author's earlier S3 project pins
`=0.7.0` with LVGL 9.5. When you read oxivgl code, look at its `Cargo.toml` first: a
requirement such as `oxivgl = "0.7"` lets Cargo pick any 0.7.x release, and a crate
that is not API-stable may break its users even there; `=0.7.0` does not move. Code
for 0.7 and code for 0.9 are different APIs, not a version bump away.

| Older code | The book | Note |
| --- | --- | --- |
| `lvgl` crate, LVGL 8 | oxivgl, LVGL 9 | different API generation |
| oxivgl `=0.7.0` | oxivgl `=0.9.2` with `oxivgl-sys` `=0.2.6` (LVGL 9.5.0) | pinned after Trial T4 |
| oxivgl's chip feature `esp32s3`, which turns on its `esp-hal` | feature `esp-hal` without a chip, plus `rtos-sem` | the chip comes from the firmware's own esp-hal feature, so the same features work on the S31 (Chapter 16) |
| no flush wait registered: `WaitiFlushSync`, which parks the core | `set_flush_sync(SemaphoreFlushSync::leak_isr())` | `WaitiFlushSync` is deprecated since 0.9.1 |
| style setters on a widget, such as `bg_color` and `bg_opa` | a `Style` from `StyleBuilder`, added with `add_style` | the inline setters on widgets are deprecated since 0.4.0 |

These are the differences the book's code met. Read the release notes in oxivgl's
`CHANGELOG.md` before you move code between other versions.

## Small renames in the support crates

| Crate | Old | New | Since |
| --- | --- | --- | --- |
| esp-println | feature `log` | feature `log-04` | 0.14.0 |
| esp-println | `ESP_LOGLEVEL`, `ESP_LOGFILTER` | `ESP_LOG` | the build script rejects the old names |
| esp-backtrace | feature `exception-handler` | removed; esp-hal's `exception-handler` feature, on by default | 0.18.0 |
| esp-bootloader-esp-idf | feature `log`; no chip feature | `log-04`; a chip feature is required | 0.2.0 |
| esp-bootloader-esp-idf | `PartitionEntry::as_embedded_storage` | `as_flash_region` | 0.6.0 |
| esp-bootloader-esp-idf | the crate enables `esp-hal/unstable` | the partition table, flash and OTA APIs need its `unstable-hal` feature | 0.7.0 |
| esp-bootloader-esp-idf | flash through esp-storage's `FlashStorage`; `as_flash_region(&mut flash)`, then `region.as_nor_flash()?` | `esp_hal::flash::Flash`; `as_flash_region(&mut flash)?` is itself the `NorFlash` (feature `embedded-storage`) | 0.7.0 |
| esp-bootloader-esp-idf | a region's `write` reads, merges and erases the sector | a region's `write` only programs: erase first; writes 4-byte aligned, erases 4096-byte aligned | 0.7.0 |
| esp-bootloader-esp-idf | `OtaUpdater::next_partition` returns a `FlashRegion` | it returns an `AutoFlashRegion` (encrypted when flash encryption is on) | 0.7.0 |
| esp-bootloader-esp-idf | an exhaustive `match` on `OtaImageState` | add a `_` arm: the enum is `#[non_exhaustive]` | 0.7.0 |
| esp-alloc | chip feature optional | chip feature required | 0.11.0 |
| esp-println | the crate | deprecated in favor of `esp-log`; the book still uses esp-println 0.19.0 | 0.19.0 |
| esp-backtrace | feature `println` | deprecated; the new `log-04` feature prints the panic report through `log` | 0.21.0 |
| esp-println and the other esp crates | defmt 0.3 | defmt 1.x | esp-println 0.14.0 moved to 1.0; the August–September 2026 releases use 1.1 |

## Porting a piece of older code

1. **Date it** with the five clues at the top of this appendix, and decide whether it is
   `no_std` esp-hal code or `std` ESP-IDF code. Only the first ports directly.
2. **Separate logic from hardware.** Pure computation, protocol parsing and state
   machines move unchanged into a logic crate (Chapter 10). Port only the edge.
3. **Replace the setup** with `esp_hal::init`, the entry macro and, for async code,
   `esp_rtos::start`. Delete every `clocks` argument.
4. **Rebuild each driver** from its `Config` and builder methods, using Appendix B for
   the shapes. Expect constructors to return `Result`.
5. **Swap driver crates** for ones written against embedded-hal 1.0 or
   embedded-hal-async 1.0, or update the traits in your own (Chapter 9).
6. **Fix the spawns** for embassy-executor 0.10 and remove old executor features.
7. **Port radio code last**, with esp-radio's migration guides open.
8. **Build for both chips** with `tools/fw.py s3 build` and `tools/fw.py s31 build`, and
   check Appendix B's table of chip differences for anything the S31 lacks.

> [!NOTE]
> Three descriptions in this appendix come from how older tutorials and templates look
> rather than from a source the book could check line by line: the `cargo espflash`
> subcommand, the nightly-and-`build-std` setup of older RISC-V templates, and the
> esp-idf-* crates' names and build behavior. When you port such code, the release notes
> of the crate it names are the authority.
