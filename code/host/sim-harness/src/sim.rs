//! An emulated chip running a firmware image, driven from a test.

use std::fs;
use std::path::Path;
use std::time::Duration;

use esp_soc::board::{ConfigurableBoard, DeviceSpec};
use esp_soc::{Machine, Soc, SocBus, Stop};

use crate::error::tail;
use crate::{Board, Chip, Firmware, SimError, golden, paths};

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
}

/// What [`Sim`] needs of esp32sim's machine, the same for both chips: `Machine<S3>` and
/// `Machine<S31>` are different types, and a test should not care which it holds.
trait Emulated {
    fn cycles(&self) -> u64;
    fn cpu_hz(&self) -> u64;
    /// Runs until cycle `target`, or until the console prints `stop_on`. A chip reset
    /// reboots through the mask ROM, as on silicon, and the run goes on.
    fn run_to(&mut self, target: u64, stop_on: Option<&[u8]>) -> Result<Ended, Stop>;
    /// What USB-Serial-JTAG printed since the last call.
    fn take_console(&mut self) -> Vec<u8>;
    fn load_script(&mut self, text: &str) -> Result<(), String>;
    /// The display's pixels: width, height and RGB565 pixels, row by row.
    fn display(&self) -> Option<(u32, u32, Vec<u16>)>;
    fn reboots(&self) -> u64;
    /// esp32sim's end-of-run report on the board and the chip's model.
    fn report(&self) -> String;
}

impl<S: Soc> Emulated for Machine<S> {
    fn cycles(&self) -> u64 {
        self.bus.cycles()
    }

    fn cpu_hz(&self) -> u64 {
        S::CPU_HZ
    }

    fn run_to(&mut self, target: u64, stop_on: Option<&[u8]>) -> Result<Ended, Stop> {
        self.host.exit_on = stop_on.map(<[u8]>::to_vec);
        self.host.ended = None;
        loop {
            self.max_cycles = target;
            match self.run(u64::MAX) {
                Stop::SwReset => {
                    self.reboot();
                }
                Stop::Halted if self.host.ended.is_some() => return Ok(Ended::Printed),
                Stop::Halted if self.bus.cycles() >= target => {
                    return Ok(Ended::Reached);
                }
                Stop::Halted => return Ok(Ended::ScriptStop),
                other => return Err(other),
            }
        }
    }

    fn take_console(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.console.usb)
    }

    fn load_script(&mut self, text: &str) -> Result<(), String> {
        Machine::load_script(self, text)
    }

    fn display(&self) -> Option<(u32, u32, Vec<u16>)> {
        let (width, height, pixels, _) = self.bus.board_ref().display()?;
        Some((width, height, pixels))
    }

    fn reboots(&self) -> u64 {
        self.reboots
    }

    fn report(&self) -> String {
        self.bus.report()
    }
}

/// A display's contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// RGB565 pixels, row by row from the top left.
    pub pixels: Vec<u16>,
}

impl Frame {
    /// The RGB565 pixel at (`x`, `y`), if it is on the display.
    pub fn pixel(&self, x: u32, y: u32) -> Option<u16> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index =
            usize::try_from(u64::from(y) * u64::from(self.width) + u64::from(x))
                .ok()?;
        self.pixels.get(index).copied()
    }

    /// Saves the frame as a PNG at its own size.
    pub fn save_png(&self, path: impl AsRef<Path>) -> Result<(), SimError> {
        let path = path.as_ref();
        let [width, height] =
            [self.width, self.height].map(|n| usize::try_from(n).unwrap_or(0));
        esp_soc::png::write_png_rgb565(
            &path.to_string_lossy(),
            &self.pixels,
            width,
            height,
            1,
        )
        .map_err(SimError::io(path))
    }
}

/// How to boot a [`Sim`]; [`Sim::builder`] makes one.
#[derive(Clone, Debug)]
pub struct SimBuilder<'a> {
    firmware: &'a Firmware,
    board: Board,
    flash_mb: Option<usize>,
    script: Option<String>,
}

impl SimBuilder<'_> {
    /// The board around the chip ([`Board::None`] unless set).
    #[must_use]
    pub fn board(mut self, board: Board) -> Self {
        self.board = board;
        self
    }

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

    /// Powers the chip on: mask ROM, image in flash, board attached, reset to the ROM's
    /// reset vector. Nothing runs until [`Sim::run_for`] or [`Sim::run_until_console`].
    pub fn boot(self) -> Result<Sim, SimError> {
        let chip = self.firmware.chip;
        let mut memory = self.board.memory();
        if let Some(mb) = self.flash_mb {
            memory.flash_mb = mb;
        }
        let flash_bytes = memory.flash_mb << 20;
        let mut machine: Box<dyn Emulated> = match chip {
            Chip::S3 => {
                let mut m = esp32sim_s3::machine(MAC_S3);
                m.bus.board = match &self.board {
                    Board::Custom(specs) => {
                        custom_board(specs, esp32sim_s3::S3::CPU_HZ)?
                    }
                    board => esp32sim_s3::board::make_board(board.name())
                        .ok_or_else(|| unknown_board(chip, board))?,
                };
                m.bus.attach_board_devices();
                m.bus.set_flash_size(flash_bytes);
                if let Some(mb) = memory.psram_mb {
                    m.bus.set_psram_size(mb << 20).map_err(SimError::Setup)?;
                }
                load(&mut m, self.firmware, self.script.as_deref())?;
                Box::new(m)
            }
            Chip::S31 => {
                let mut m = esp32sim_s31::machine(MAC_S31, flash_bytes);
                m.bus.set_flash_size(flash_bytes);
                // Without board inputs the flash clock has no source, and the
                // bootloader stops at once: the Mosaico's own flash part, else a
                // devkit's.
                let inputs = if self.board.is_mosaico() {
                    esp32sim_s31::soc::BoardInputs::mosaico_gd25q128()
                } else {
                    esp32sim_s31::soc::BoardInputs::devkit_sized(flash_bytes)
                        .ok_or_else(|| {
                            SimError::Setup(format!(
                                "{} MiB of flash: the S31 takes 1, 2, 4, 8 or 16",
                                memory.flash_mb
                            ))
                        })?
                };
                m.bus.set_board_inputs(inputs).map_err(SimError::Setup)?;
                m.bus.board = match &self.board {
                    Board::Custom(specs) => custom_board(specs, esp32sim_s31::CPU_HZ)?,
                    board => esp32sim_s31::board::make_board(board.name())
                        .ok_or_else(|| unknown_board(chip, board))?,
                };
                m.bus.attach_board_devices();
                m.bus.set_strap(STRAP_FLASH_BOOT);
                load(&mut m, self.firmware, self.script.as_deref())?;
                Box::new(m)
            }
        };
        // Whatever the ROM printed before the first instruction (nothing, normally).
        let console = machine.take_console();
        Ok(Sim {
            chip,
            machine,
            console,
            cursor: 0,
        })
    }
}

fn unknown_board(chip: Chip, board: &Board) -> SimError {
    SimError::Setup(format!(
        "the {chip} has no board {:?} (Appendix E lists them)",
        board.name()
    ))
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

/// The part of booting that is the same on both chips: ROM, image, symbols, script,
/// reset.
fn load<S: Soc>(
    m: &mut Machine<S>,
    firmware: &Firmware,
    script: Option<&str>,
) -> Result<(), SimError> {
    let rom_path = paths::rom(firmware.chip)?;
    let rom = fs::read(&rom_path).map_err(SimError::io(&rom_path))?;
    m.load_rom(&rom).map_err(SimError::Setup)?;
    let image = fs::read(&firmware.image).map_err(SimError::io(&firmware.image))?;
    esp_soc::load::check_flash_image::<S>(&image)
        .map_err(|e| SimError::Setup(format!("{}: {e}", firmware.image.display())))?;
    m.write_flash(0, &image).map_err(SimError::Setup)?;
    let elf = fs::read(&firmware.elf).map_err(SimError::io(&firmware.elf))?;
    m.add_symbols(&elf).map_err(SimError::Setup)?;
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
}

impl Sim {
    /// Boots `firmware` with `board` around the chip.
    pub fn boot(firmware: &Firmware, board: Board) -> Result<Self, SimError> {
        Self::builder(firmware).board(board).boot()
    }

    /// Boots `firmware` with more choices than [`Sim::boot`] offers.
    pub fn builder(firmware: &Firmware) -> SimBuilder<'_> {
        SimBuilder {
            firmware,
            board: Board::None,
            flash_mb: None,
            script: None,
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
        loop {
            if let Some(end) = self.find(text.as_bytes()) {
                self.cursor = end;
                return Ok(self.now());
            }
            if self.run_to(target, Some(text.as_bytes()))? != Ended::Printed {
                // Once more: the text may have come with the last bytes of the run.
                if let Some(end) = self.find(text.as_bytes()) {
                    self.cursor = end;
                    return Ok(self.now());
                }
                return Err(SimError::NotPrinted {
                    chip: self.chip,
                    text: text.to_owned(),
                    at: self.now(),
                    console: tail(&self.console()),
                });
            }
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

    /// Everything USB-Serial-JTAG printed since power-on: the ROM's and the
    /// bootloader's lines, then the program's.
    pub fn console(&self) -> String {
        String::from_utf8_lossy(&self.console).into_owned()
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
        let (width, height, pixels) =
            self.machine.display().ok_or(SimError::NoDisplay)?;
        Ok(Frame {
            width,
            height,
            pixels,
        })
    }

    /// esp32sim's report on the run so far: among other things the registers the chip's
    /// model refused, where a gap in the model shows first.
    pub fn report(&self) -> String {
        self.machine.report()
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
        let ended = self.machine.run_to(target, stop_on);
        self.console.extend(self.machine.take_console());
        ended.map_err(|stop| SimError::Stopped {
            chip: self.chip,
            at: self.now(),
            reason: format!("{stop:?}"),
            console: tail(&self.console()),
        })
    }
}
