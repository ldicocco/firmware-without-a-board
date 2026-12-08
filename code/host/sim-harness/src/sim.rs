//! An emulated chip running a firmware image, driven from a test.

use std::borrow::Cow;
use std::fmt;
use std::fs;
use std::path::Path;
use std::time::Duration;

use esp_periph::AnalogSource;
use esp_periph::sdmmc::{SdCardConfig, SdStore};
use esp_soc::board::{ConfigurableBoard, DeviceSpec};
use esp_soc::wifi::StationLink;
use esp_soc::{Machine, Soc, SocBus, Stop};

use esp32sim_s3::i2c::{I2c, I2cDevice};
use esp32sim_s31::soc::BoardInputs;

use crate::air::{Air, AirParts};
use crate::device::{Connected, OnBus};
use crate::error::tail;
use crate::storage::{FlashImage, SdCard};
use crate::{Board, Chip, Firmware, Memory, SharedDevice, SimError, golden, paths};

/// The MAC addresses esp32sim's CLI gives each chip, so a run here and a run of
/// `tools/fw.py` see the same device.
const MAC_S3: [u8; 6] = [0x44, 0x1b, 0xf6, 0x75, 0xdc, 0xe0];
const MAC_S31: [u8; 6] = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];

/// The strapping pins of a normal boot from SPI flash (SPI_FAST_FLASH_BOOT), which the
/// S31 is given as its CLI gives them.
const STRAP_FLASH_BOOT: u32 = 0x10;

/// How a stretch of running ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// The time ran out.
    Reached,
    /// The console printed the text the run waited for.
    Printed,
    /// A script's `stop` ended the run.
    ScriptStop,
    /// The chip was reset and rebooted through the mask ROM; the run is not over.
    Reset,
}

/// The chip's I²C controllers, its Wi-Fi MAC's air and its flash, which the two
/// chips' buses keep in different places.
trait ChipParts {
    fn i2c(&mut self, bus: u8) -> Option<&mut I2c>;
    fn station_link(&mut self) -> &mut StationLink;
    /// The flash's bytes, as the last reset left them on the S31: its model keeps
    /// what the firmware writes in the cache's copy until a reset.
    fn flash(&self) -> &[u8];
}

impl ChipParts for esp32sim_s3::bus::SocBus {
    fn i2c(&mut self, bus: u8) -> Option<&mut I2c> {
        self.periph.i2c.get_mut(usize::from(bus))
    }

    fn station_link(&mut self) -> &mut StationLink {
        &mut self.periph.wifi.link
    }

    fn flash(&self) -> &[u8] {
        &self.flash
    }
}

impl ChipParts for esp32sim_s31::soc::SocBus {
    fn i2c(&mut self, bus: u8) -> Option<&mut I2c> {
        self.inner.i2c.get_mut(usize::from(bus))
    }

    fn station_link(&mut self) -> &mut StationLink {
        &mut self.inner.wifi_mac.link
    }

    fn flash(&self) -> &[u8] {
        &self.flash
    }
}

/// What [`Sim`] needs of esp32sim's machine, the same for both chips: `Machine<S3>` and
/// `Machine<S31>` are different types, and a test should not care which it holds.
trait Emulated {
    fn cycles(&self) -> u64;
    fn cpu_hz(&self) -> u64;
    /// Runs until cycle `target`, or until the console prints `stop_on`. A chip reset
    /// reboots through the mask ROM, as on silicon, and ends the call with
    /// [`Ended::Reset`], so the caller can reconnect its devices and go on.
    fn run_to(&mut self, target: u64, stop_on: Option<&[u8]>) -> Result<Ended, Stop>;
    /// Connects `device` to I2C controller `bus` at `address`, replacing a device of
    /// the board's there. `false` if the chip has no such controller.
    fn connect_i2c(&mut self, bus: u8, address: u8, device: Box<dyn I2cDevice>)
    -> bool;
    /// Removes the device at `address` from controller `bus`, if there is one.
    fn disconnect_i2c(&mut self, bus: u8, address: u8) -> bool;
    /// What USB-Serial-JTAG printed since the last call.
    fn take_console(&mut self) -> Vec<u8>;
    fn load_script(&mut self, text: &str) -> Result<(), String>;
    /// What the board's display shows, if it has one.
    fn display(&self) -> Option<Frame>;
    /// The colors of the board's LED ring or strip, if it has one.
    fn leds(&self) -> Option<Vec<[u8; 3]>>;
    /// Puts `volts` on ADC pad `pin`. `false` if the chip has no ADC model there.
    fn set_voltage(&mut self, pin: u8, volts: f32) -> bool;
    /// Queues stereo frames for I2S controller `port` to receive; how many it took.
    fn push_microphone(&mut self, port: usize, frames: &[[i16; 2]]) -> Option<usize>;
    /// Keeps every sample the I2S transmitters send from now on.
    fn keep_audio(&mut self);
    /// The samples an I2S transmitter sent (the left slot) and their rate.
    fn audio(&self) -> Audio;
    fn reboots(&self) -> u64;
    /// esp32sim's end-of-run report on the board and the chip's model.
    fn report(&self) -> String;
    /// Puts `air` on the radio's air in place of what was there, or empties it.
    fn set_air(&mut self, air: Option<AirParts>) -> Result<(), String>;
    /// Puts `card` in the SD slot. An error on a chip without an SD host.
    fn insert_sd_card(&mut self, card: Box<dyn SdStore>) -> Result<(), String>;
    /// The flash's bytes after the power went off. A reset first, which brings
    /// the S31's writes from its cache to its flash and changes nothing else.
    fn power_off(&mut self) -> Vec<u8>;
}

impl<S: Soc> Emulated for Machine<S>
where
    S::Bus: ChipParts,
{
    fn cycles(&self) -> u64 {
        self.bus.cycles()
    }

    fn cpu_hz(&self) -> u64 {
        S::CPU_HZ
    }

    fn run_to(&mut self, target: u64, stop_on: Option<&[u8]>) -> Result<Ended, Stop> {
        self.host.exit_on = stop_on.map(<[u8]>::to_vec);
        self.host.ended = None;
        self.max_cycles = target;
        match self.run(u64::MAX) {
            Stop::SwReset => {
                self.reboot();
                Ok(Ended::Reset)
            }
            Stop::Halted if self.host.ended.is_some() => Ok(Ended::Printed),
            Stop::Halted if self.bus.cycles() >= target => Ok(Ended::Reached),
            Stop::Halted => Ok(Ended::ScriptStop),
            other => Err(other),
        }
    }

    fn connect_i2c(
        &mut self,
        bus: u8,
        address: u8,
        device: Box<dyn I2cDevice>,
    ) -> bool {
        self.bus
            .i2c(bus)
            .map(|controller| controller.attach(address, device))
            .is_some()
    }

    fn disconnect_i2c(&mut self, bus: u8, address: u8) -> bool {
        self.bus
            .i2c(bus)
            .and_then(|controller| controller.detach(address))
            .is_some()
    }

    fn take_console(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.console.usb)
    }

    fn load_script(&mut self, text: &str) -> Result<(), String> {
        Machine::load_script(self, text)
    }

    fn display(&self) -> Option<Frame> {
        let (width, height, pixels, _) = self.bus.board_ref().display()?;
        Some(Frame {
            width: usize::try_from(width).ok()?,
            height: usize::try_from(height).ok()?,
            pixels,
        })
    }

    fn leds(&self) -> Option<Vec<[u8; 3]>> {
        let (colors, _updates) = self.bus.board_ref().leds()?;
        Some(colors.to_vec())
    }

    fn set_voltage(&mut self, pin: u8, volts: f32) -> bool {
        if self.bus.adc_observation(pin).is_none() {
            return false;
        }
        self.bus.analog_set(pin, AnalogSource::Const(volts));
        true
    }

    fn push_microphone(&mut self, port: usize, frames: &[[i16; 2]]) -> Option<usize> {
        self.bus.i2s_input(port).map(|input| input.push(frames))
    }

    fn keep_audio(&mut self) {
        self.bus.keep_audio();
    }

    fn audio(&self) -> Audio {
        let (samples, rate_hz) = self.bus.audio();
        Audio {
            rate_hz,
            samples: samples.to_vec(),
        }
    }

    fn reboots(&self) -> u64 {
        self.reboots
    }

    fn report(&self) -> String {
        self.bus.report()
    }

    fn set_air(&mut self, air: Option<AirParts>) -> Result<(), String> {
        let Some(air) = air else {
            // A station that was on the air loses its access point and its lease.
            self.bus.station_link().attach(None, None);
            return Ok(());
        };
        let mut access_points = air.access_points.into_iter();
        let first = access_points.next().ok_or("no access point")?;
        self.bus.attach_wifi(first, None)?;
        access_points.try_for_each(|ap| self.bus.add_wifi_ap(ap))?;
        if !air.nearby.is_empty() {
            self.bus.wifi_nearby(air.nearby)?;
        }
        match air.nat {
            Some((nat, local_ntp)) => self.bus.attach_nat(Some(nat), local_ntp),
            None => Ok(()),
        }
    }

    fn insert_sd_card(&mut self, card: Box<dyn SdStore>) -> Result<(), String> {
        self.bus
            .attach_sd_card(card, SdCardConfig::default())
            .map(drop)
    }

    fn power_off(&mut self) -> Vec<u8> {
        self.reboot();
        self.bus.flash().to_vec()
    }
}

/// Sound an I2S transmitter sent: one sample per frame, from the left slot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Audio {
    pub rate_hz: u32,
    pub samples: Vec<i16>,
}

impl Audio {
    /// The samples from `start` for `length`, as far as the capture reaches.
    pub fn between(&self, start: Duration, length: Duration) -> &[i16] {
        let index = |at: Duration| {
            let samples = at.as_micros() * u128::from(self.rate_hz) / 1_000_000;
            usize::try_from(samples)
                .unwrap_or(usize::MAX)
                .min(self.samples.len())
        };
        let from = index(start);
        &self.samples[from..index(start + length).max(from)]
    }
}

/// A display's contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// RGB565 pixels, row by row from the top left.
    pub pixels: Vec<u16>,
}

impl Frame {
    /// The RGB565 pixel at (`x`, `y`), if it is on the display.
    pub fn pixel(&self, x: usize, y: usize) -> Option<u16> {
        (x < self.width && y < self.height)
            .then(|| self.pixels.get(y * self.width + x).copied())
            .flatten()
    }

    /// The rows of pixels, from the top.
    pub fn rows(&self) -> impl Iterator<Item = &[u16]> {
        self.pixels.chunks_exact(self.width.max(1))
    }

    /// Saves the frame as a PNG at its own size.
    pub fn save_png(&self, path: impl AsRef<Path>) -> Result<(), SimError> {
        let path = path.as_ref();
        esp_soc::png::write_png_rgb565(
            &path.to_string_lossy(),
            &self.pixels,
            self.width,
            self.height,
            1,
        )
        .map_err(SimError::io(path))
    }
}

/// A board model of the test's own, which replaces the one esp32sim would build.
struct Model(esp_soc::Board);

impl fmt::Debug for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.name())
    }
}

/// How to boot a [`Sim`]; [`Sim::builder`] makes one.
#[derive(Debug)]
pub struct SimBuilder<'a> {
    firmware: &'a Firmware,
    board: Board,
    model: Option<Model>,
    flash_mb: Option<usize>,
    script: Option<String>,
    imu_motion: Option<u32>,
    devices: Vec<Connected>,
    air: Option<Air>,
    flash: Option<FlashImage>,
    sd_card: Option<SdCard>,
}

impl SimBuilder<'_> {
    /// The board around the chip ([`Board::None`] unless set).
    #[must_use]
    pub fn board(mut self, board: Board) -> Self {
        self.board = board;
        self
    }

    // ANCHOR: builder_model
    /// A board model of your own around the chip, in place of the one esp32sim
    /// builds for [`SimBuilder::board`] (Chapter 24). That board still sets the
    /// memory and, on the S31, the flash part; the model decides everything
    /// that is wired to the pins.
    #[must_use]
    pub fn board_model(mut self, model: impl esp_soc::BoardModel + 'static) -> Self {
        self.model = Some(Model(Box::new(model)));
        self
    }
    // ANCHOR_END: builder_model

    /// Flash size in MiB, instead of the board's ([`Board::memory`]).
    #[must_use]
    pub fn flash_mb(mut self, mb: usize) -> Self {
        self.flash_mb = Some(mb);
        self
    }

    /// A script in esp32sim's `--script` format: one action per line at an emulated
    /// time since the reset, such as `1.5 press btn1 200` or `3 knob cw 2` (Appendix
    /// E).
    #[must_use]
    pub fn script(mut self, text: impl Into<String>) -> Self {
        self.script = Some(text.into());
        self
    }

    /// esp32sim's scripted motion for the board's motion sensors, as `--imu-motion`
    /// selects it: 0 holds the board still, 1 replays the 30-second handling script
    /// (Appendix E). Only boards with motion sensors take it.
    #[must_use]
    pub fn imu_motion(mut self, mode: u32) -> Self {
        self.imu_motion = Some(mode);
        self
    }

    /// Connects a device model the test keeps a handle to: to I2C controller `bus`
    /// (0 or 1) at the 7-bit `address`, as `--device BUS:ADDR:MODEL` does, but with a
    /// model the test can change while the chip runs. It replaces a device of the
    /// board's at that address.
    #[must_use]
    pub fn i2c_device<D: I2cDevice + 'static>(
        mut self,
        bus: u8,
        address: u8,
        device: &SharedDevice<D>,
    ) -> Self {
        self.devices.push(Connected {
            bus,
            address,
            device: device.on_bus(),
        });
        self
    }

    // ANCHOR: builder_air
    /// Access points around the chip and the network behind them, as `--wifi`,
    /// `--wifi-nearby` and `--net` give them (Chapter 18).
    #[must_use]
    pub fn air(mut self, air: Air) -> Self {
        self.air = Some(air);
        self
    }
    // ANCHOR_END: builder_air

    // ANCHOR: builder_storage
    /// Boots from `flash`, which [`Sim::power_off`] returned, in place of the
    /// firmware's image: what the firmware stored is still there. The flash size
    /// must be the same as the run that made it.
    #[must_use]
    pub fn flash(mut self, flash: FlashImage) -> Self {
        self.flash = Some(flash);
        self
    }

    /// Puts `card` in the S3's SD slot, on the pins the firmware routes the slot's
    /// clock to, as `--sd-rw` does (Chapter 21).
    #[must_use]
    pub fn sd_card(mut self, card: &SdCard) -> Self {
        self.sd_card = Some(card.clone());
        self
    }
    // ANCHOR_END: builder_storage

    /// Powers the chip on: mask ROM, image in flash, board attached, reset to the ROM's
    /// reset vector. Nothing runs until [`Sim::run_for`] or [`Sim::run_until_console`].
    pub fn boot(mut self) -> Result<Sim, SimError> {
        let chip = self.firmware.chip;
        if !self.board.fits(chip) {
            return Err(SimError::Setup(format!(
                "esp32sim has no board {} for the {chip} (Appendix E lists them)",
                self.board
            )));
        }
        let memory = Memory {
            flash_mb: self.flash_mb.unwrap_or(self.board.memory().flash_mb),
            ..self.board.memory()
        };
        let model = self.model.take().map(|Model(model)| model);
        let mut machine: Box<dyn Emulated> = match chip {
            Chip::S3 => Box::new(self.machine_s3(memory, model)?),
            Chip::S31 => Box::new(self.machine_s31(memory, model)?),
        };
        // Whatever the ROM printed before the first instruction (nothing, normally).
        let console = machine.take_console();
        // Keep the whole run's sound for `Sim::audio`, not only its last seconds.
        machine.keep_audio();
        if let Some(air) = &self.air {
            machine
                .set_air(Some(air.parts()?))
                .map_err(SimError::Setup)?;
        }
        if let Some(card) = &self.sd_card {
            machine
                .insert_sd_card(card.in_slot())
                .map_err(SimError::Setup)?;
        }
        let mut sim = Sim {
            chip,
            machine,
            console,
            cursor: 0,
            devices: Vec::new(),
        };
        for Connected {
            bus,
            address,
            device,
        } in self.devices
        {
            sim.connect(bus, address, device)?;
        }
        Ok(sim)
    }

    /// Selects the board's motion script, or says the board has none.
    fn set_imu_motion(
        &self,
        board: &mut dyn esp_soc::BoardModel,
    ) -> Result<(), SimError> {
        match self.imu_motion {
            Some(mode) if !board.set_imu_motion(mode) => Err(SimError::Setup(format!(
                "the board {} takes no motion {mode} (Appendix E lists the boards with \
                 motion sensors)",
                self.board
            ))),
            _ => Ok(()),
        }
    }

    fn machine_s3(
        &self,
        memory: Memory,
        model: Option<esp_soc::Board>,
    ) -> Result<esp32sim_s3::Machine, SimError> {
        let mut m = esp32sim_s3::machine(MAC_S3);
        m.bus.board = match model {
            Some(model) => model,
            None => board_model::<esp32sim_s3::S3>(
                &self.board,
                esp32sim_s3::board::make_board,
            )?,
        };
        m.bus.attach_board_devices();
        self.set_imu_motion(m.bus.board.as_mut())?;
        m.bus.set_flash_size(memory.flash_mb << 20);
        if let Some(mb) = memory.psram_mb {
            m.bus.set_psram_size(mb << 20).map_err(SimError::Setup)?;
        }
        load(&mut m, self)?;
        Ok(m)
    }

    fn machine_s31(
        &self,
        memory: Memory,
        model: Option<esp_soc::Board>,
    ) -> Result<esp32sim_s31::Machine, SimError> {
        let flash_bytes = memory.flash_mb << 20;
        let mut m = esp32sim_s31::machine(MAC_S31, flash_bytes);
        m.bus.set_flash_size(flash_bytes);
        // Without board inputs the flash clock has no source, and the bootloader stops
        // at once: the Mosaico's own flash part, else a devkit's.
        let inputs = match self.board {
            Board::Mosaico => BoardInputs::mosaico_gd25q128(),
            _ => BoardInputs::devkit_sized(flash_bytes).ok_or_else(|| {
                SimError::Setup(format!(
                    "{} MiB of flash: the S31 takes 1, 2, 4, 8 or 16",
                    memory.flash_mb
                ))
            })?,
        };
        m.bus.set_board_inputs(inputs).map_err(SimError::Setup)?;
        m.bus.board = match model {
            Some(model) => model,
            None => board_model::<esp32sim_s31::S31>(
                &self.board,
                esp32sim_s31::board::make_board,
            )?,
        };
        m.bus.attach_board_devices();
        self.set_imu_motion(m.bus.board.as_mut())?;
        m.bus.set_strap(STRAP_FLASH_BOOT);
        load(&mut m, self)?;
        Ok(m)
    }
}

/// esp32sim's model of `board` for the chip `S`: the `custom` board from its devices,
/// the others from the chip's own `make_board`.
fn board_model<S: Soc>(
    board: &Board,
    make_board: fn(&str) -> Option<esp_soc::Board>,
) -> Result<esp_soc::Board, SimError> {
    match board {
        Board::Custom(specs) => custom_board(specs, S::CPU_HZ),
        board => make_board(board.name()).ok_or_else(|| {
            SimError::Setup(format!("esp32sim has no board {board} for this chip"))
        }),
    }
}

fn custom_board(specs: &[String], clock_hz: u64) -> Result<esp_soc::Board, SimError> {
    let specs = specs
        .iter()
        .map(|spec| DeviceSpec::parse(spec))
        .collect::<Result<Vec<_>, _>>()
        .map_err(SimError::Setup)?;
    esp_soc::board::validate_specs(&specs).map_err(SimError::Setup)?;
    Ok(Box::new(ConfigurableBoard::new(specs, clock_hz)))
}

/// The part of booting that is the same on both chips: ROM, image (or the flash of
/// an earlier run), symbols, script, reset.
fn load<S: Soc>(m: &mut Machine<S>, builder: &SimBuilder<'_>) -> Result<(), SimError> {
    let firmware = builder.firmware;
    let script = builder.script.as_deref();
    let rom_path = paths::rom(firmware.chip)?;
    let rom = fs::read(&rom_path).map_err(SimError::io(&rom_path))?;
    m.load_rom(&rom).map_err(SimError::Setup)?;
    match &builder.flash {
        Some(flash) => m.write_flash(0, flash.bytes()).map_err(SimError::Setup)?,
        None => {
            let image =
                fs::read(&firmware.image).map_err(SimError::io(&firmware.image))?;
            esp_soc::load::check_flash_image::<S>(&image).map_err(|e| {
                SimError::Setup(format!("{}: {e}", firmware.image.display()))
            })?;
            m.write_flash(0, &image).map_err(SimError::Setup)?;
        }
    }
    if let Some(path) = &firmware.elf {
        let elf = fs::read(path).map_err(SimError::io(path))?;
        m.add_symbols(&elf).map_err(SimError::Setup)?;
    }
    if let Some(text) = script {
        m.load_script(text)
            .map_err(|e| SimError::Setup(format!("script: {e}")))?;
    }
    m.boot_rom();
    // Keep the console for the test instead of printing it.
    m.console.capture = true;
    Ok(())
}

/// A chip running a firmware image in esp32sim. Time is the chip's: it moves only while
/// a test runs the chip, and a run repeats exactly (Chapter 10).
pub struct Sim {
    chip: Chip,
    machine: Box<dyn Emulated>,
    /// Everything USB-Serial-JTAG printed since power-on.
    console: Vec<u8>,
    /// Where [`Sim::run_until_console`] looks from: just past its last match.
    cursor: usize,
    /// The test's own device models on the I²C buses, connected again after a reset.
    devices: Vec<Connected>,
}

impl fmt::Debug for Sim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sim")
            .field("chip", &self.chip)
            .field("now", &self.now())
            .field("reboots", &self.reboots())
            .field("console_bytes", &self.console.len())
            .field("devices", &self.devices)
            .finish_non_exhaustive()
    }
}

impl Sim {
    /// Boots `firmware` with `board` around the chip.
    pub fn boot(firmware: &Firmware, board: Board) -> Result<Self, SimError> {
        Self::builder(firmware).board(board).boot()
    }

    /// Boots `firmware` with more choices than [`Sim::boot`] offers.
    #[must_use]
    pub fn builder(firmware: &Firmware) -> SimBuilder<'_> {
        SimBuilder {
            firmware,
            board: Board::None,
            model: None,
            flash_mb: None,
            script: None,
            imu_motion: None,
            devices: Vec::new(),
            air: None,
            flash: None,
            sd_card: None,
        }
    }

    pub fn chip(&self) -> Chip {
        self.chip
    }

    /// Emulated time since power-on.
    pub fn now(&self) -> Duration {
        let nanos = u128::from(self.machine.cycles()) * 1_000_000_000
            / u128::from(self.machine.cpu_hz());
        Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
    }

    /// How many times the chip was reset after power-on (a panic, a watchdog, a
    /// software reset).
    pub fn reboots(&self) -> u64 {
        self.machine.reboots()
    }

    // ANCHOR: power_off
    /// Cuts the power, wherever the firmware is: in the middle of a flash write,
    /// if the run stopped there. What the flash holds afterwards is what a board
    /// would keep; boot from it with [`SimBuilder::flash`].
    #[must_use]
    pub fn power_off(mut self) -> FlashImage {
        FlashImage::new(self.machine.power_off())
    }
    // ANCHOR_END: power_off

    /// Runs the chip for `duration` of emulated time.
    pub fn run_for(&mut self, duration: Duration) -> Result<(), SimError> {
        let target = self.machine.cycles().saturating_add(self.cycles(duration));
        self.run_to(target, None).map(drop)
    }

    /// Runs until the console prints `text`, for at most `timeout` of emulated time,
    /// and returns the time at which it did. Each call looks only at what came after
    /// the last call's match, so a test can wait for one line after another.
    pub fn run_until_console(
        &mut self,
        text: &str,
        timeout: Duration,
    ) -> Result<Duration, SimError> {
        if text.is_empty() {
            return Ok(self.now());
        }
        let target = self.machine.cycles().saturating_add(self.cycles(timeout));
        let mut out_of_time = false;
        loop {
            if let Some(end) = self.find(text.as_bytes()) {
                self.cursor = end;
                return Ok(self.now());
            }
            if out_of_time {
                return Err(SimError::NotPrinted {
                    chip: self.chip,
                    text: text.to_owned(),
                    at: self.now(),
                    console: self.last_lines(),
                });
            }
            // A match on UART0 also stops the run; the loop then looks again on USB.
            out_of_time = self.run_to(target, Some(text.as_bytes()))? != Ended::Printed;
        }
    }

    /// Replaces the script's remaining actions with `text`, in esp32sim's `--script`
    /// format. Times count from power-on, as in [`SimBuilder::script`]; an action whose
    /// time has passed happens at once.
    pub fn script(&mut self, text: &str) -> Result<(), SimError> {
        self.machine
            .load_script(text)
            .map_err(|e| SimError::Setup(format!("script: {e}")))
    }

    /// Presses the button on `pin` (a GPIO number or the board's name for it, such as
    /// `btn1`) now, and releases it after `hold`. Replaces the script's remaining
    /// actions.
    pub fn press(&mut self, pin: &str, hold: Duration) -> Result<(), SimError> {
        let line = format!(
            "{:.9} press {pin} {}",
            self.now().as_secs_f64(),
            hold.as_millis()
        );
        self.script(&line)
    }

    /// Turns the board's rotary encoder by `detents` clicks now: clockwise when
    /// positive, counter-clockwise when negative. Replaces the script's remaining
    /// actions.
    pub fn turn_knob(&mut self, detents: i32) -> Result<(), SimError> {
        let direction = if detents < 0 { "ccw" } else { "cw" };
        let line = format!(
            "{:.9} knob {direction} {}",
            self.now().as_secs_f64(),
            detents.unsigned_abs()
        );
        self.script(&line)
    }

    // ANCHOR: connect
    /// Connects a shared device model to I2C controller `bus` at `address` now, as if
    /// a part were plugged in while the chip runs (Chapter 10).
    pub fn connect_i2c<D: I2cDevice + 'static>(
        &mut self,
        bus: u8,
        address: u8,
        device: &SharedDevice<D>,
    ) -> Result<(), SimError> {
        self.connect(bus, address, device.on_bus())
    }

    /// Removes the device at `address` from controller `bus` now, as if it were
    /// unplugged: from then on, nothing answers there.
    pub fn disconnect_i2c(&mut self, bus: u8, address: u8) -> Result<(), SimError> {
        self.devices
            .retain(|connected| (connected.bus, connected.address) != (bus, address));
        if self.machine.disconnect_i2c(bus, address) {
            Ok(())
        } else {
            Err(SimError::Setup(format!(
                "no device at {address:#04x} on I2C{bus} of the {}",
                self.chip
            )))
        }
    }
    // ANCHOR_END: connect

    fn connect(&mut self, bus: u8, address: u8, device: OnBus) -> Result<(), SimError> {
        if !self
            .machine
            .connect_i2c(bus, address, Box::new(device.clone()))
        {
            return Err(SimError::Setup(format!(
                "the {} has no I2C{bus}",
                self.chip
            )));
        }
        self.devices
            .retain(|c| (c.bus, c.address) != (bus, address));
        self.devices.push(Connected {
            bus,
            address,
            device,
        });
        Ok(())
    }

    /// Everything USB-Serial-JTAG printed since power-on: the ROM's and the
    /// bootloader's lines, then the program's.
    pub fn console(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.console)
    }

    /// The program's own console lines, without those of the ROM and the bootloader:
    /// what the golden files hold.
    pub fn program_lines(&self) -> Vec<String> {
        golden::program_lines(&self.console())
            .map(str::to_owned)
            .collect()
    }

    /// What the board's display shows now.
    pub fn frame(&self) -> Result<Frame, SimError> {
        self.machine.display().ok_or(SimError::NoDisplay)
    }

    // ANCHOR: leds
    /// The colors the board's LED ring or strip shows now, red, green and blue, in
    /// the board's physical order: on `atech14` the knob's ring, counter-clockwise
    /// from 12 o'clock; on `mosaico` the motor's indicator, lit while it runs.
    pub fn leds(&self) -> Result<Vec<[u8; 3]>, SimError> {
        self.machine.leds().ok_or(SimError::NoLeds)
    }
    // ANCHOR_END: leds

    // ANCHOR: analog
    /// Puts `volts` on the ADC pad on GPIO `pin` from now on, until a script or the
    /// next call changes it. On the S3, GPIO 1 to 10 are ADC1's pads, 11 to 20 ADC2's.
    pub fn set_voltage(&mut self, pin: u8, volts: f32) -> Result<(), SimError> {
        if self.machine.set_voltage(pin, volts) {
            Ok(())
        } else {
            Err(SimError::Setup(format!(
                "GPIO {pin} is no ADC pad the {}'s model has",
                self.chip
            )))
        }
    }

    /// Queues stereo frames, at the rate the firmware set, for I2S controller `port`
    /// to receive, as a microphone would send them. Each sample becomes the top 16
    /// bits of the firmware's word. Returns how many the queue took (it holds 65,536).
    pub fn push_microphone(
        &mut self,
        port: usize,
        frames: &[[i16; 2]],
    ) -> Result<usize, SimError> {
        self.machine.push_microphone(port, frames).ok_or_else(|| {
            SimError::Setup(format!("the {} has no I2S{port}", self.chip))
        })
    }

    /// Everything an I2S transmitter sent since power-on, as `--wav` saves it.
    pub fn audio(&self) -> Audio {
        self.machine.audio()
    }
    // ANCHOR_END: analog

    // ANCHOR: set_air
    /// Puts `air` around the chip now, in place of what was there: a fresh network
    /// behind fresh access points, as a router that was switched back on.
    pub fn set_air(&mut self, air: &Air) -> Result<(), SimError> {
        self.machine
            .set_air(Some(air.parts()?))
            .map_err(SimError::Setup)
    }

    /// Takes every access point off the air now, as a router that loses power:
    /// what a joined station sends goes nowhere, and nothing comes back.
    pub fn clear_air(&mut self) -> Result<(), SimError> {
        self.machine.set_air(None).map_err(SimError::Setup)
    }
    // ANCHOR_END: set_air

    /// esp32sim's report on the run so far: among other things the registers the chip's
    /// model refused, where a gap in the model shows first.
    pub fn report(&self) -> String {
        self.machine.report()
    }

    /// The end of the console for an error: the program's last lines, or the ROM's
    /// and the bootloader's while the program has printed nothing.
    fn last_lines(&self) -> String {
        let lines = self.program_lines();
        if lines.is_empty() {
            tail(&self.console())
        } else {
            tail(&lines.join("\n"))
        }
    }

    fn cycles(&self, duration: Duration) -> u64 {
        let cycles =
            duration.as_nanos() * u128::from(self.machine.cpu_hz()) / 1_000_000_000;
        u64::try_from(cycles).unwrap_or(u64::MAX)
    }

    /// Where `text` ends in the console after the cursor.
    fn find(&self, text: &[u8]) -> Option<usize> {
        let rest = self.console.get(self.cursor..)?;
        rest.windows(text.len())
            .position(|window| window == text)
            .map(|at| self.cursor + at + text.len())
    }

    fn run_to(
        &mut self,
        target: u64,
        stop_on: Option<&[u8]>,
    ) -> Result<Ended, SimError> {
        loop {
            let ended = self.machine.run_to(target, stop_on);
            self.console.extend(self.machine.take_console());
            match ended {
                // A reset gives the chip new controllers, and the board its own
                // devices again: put the test's models back where they were.
                Ok(Ended::Reset) => {
                    for Connected {
                        bus,
                        address,
                        device,
                    } in &self.devices
                    {
                        self.machine.connect_i2c(
                            *bus,
                            *address,
                            Box::new(device.clone()),
                        );
                    }
                    // The text may have come just before the reset, too late for
                    // the emulator to stop on it: the run ends here, at the reset.
                    if stop_on.is_some_and(|text| self.find(text).is_some()) {
                        return Ok(Ended::Printed);
                    }
                }
                Ok(ended) => return Ok(ended),
                Err(stop) => {
                    return Err(SimError::Stopped {
                        chip: self.chip,
                        at: self.now(),
                        reason: format!("{stop:?}"),
                        console: self.last_lines(),
                    });
                }
            }
        }
    }
}
