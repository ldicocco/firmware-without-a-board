//! The board: esp32sim's model of the carrier, with the sensor board on its
//! I²C bus.

use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ch24_board_models_logic::wiring::{Carrier, Device, LCD4B, MOSAICO, SENSORS};
use esp_periph::i2c::I2cDevice;
use esp_soc::BoardModel;
use esp_soc::board::{BoardEdge, PowerInput, SpiPins, VirtualCycle};
use esp_soc::devices::imu_motion::ImuMotion;
use esp_soc::devices::mpu6500::{Mpu6500, MpuVariant};
use esp_soc::devices::ws2812::Ws2812Chain;
use esp_soc::picture::{Jpeg, JpegError, Picture};
use esp_soc::pins::PinRoutes;
use esp_soc::uart::{UartInput, UartRoute};
use sim_harness::Chip;

use lab_core::{Extras, StatusLeds};

use crate::sensors::Traffic;
use crate::{Conditions, Environment, Sensors};

/// How often the board brings the sensors up to date with the environment:
/// a hundred times a second of emulated time, at the start of each period, so
/// the values a sensor reports do not depend on how often the chip's model
/// calls the board.
const UPDATES_PER_SECOND: u64 = 100;

// ANCHOR: error
/// Why there is no lab board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabBoardError {
    /// esp32sim has no board of this name for the chip.
    NoCarrier { chip: Chip, carrier: &'static str },
    /// A part of the carrier's already answers at a sensor's address.
    AddressTaken {
        carrier: &'static str,
        address: u8,
        sensor: &'static str,
    },
    /// The product adds this part to the other carrier only.
    NotOnCarrier {
        carrier: &'static str,
        part: &'static str,
    },
}

impl fmt::Display for LabBoardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCarrier { chip, carrier } => {
                write!(f, "esp32sim has no board {carrier} for the {chip}")
            }
            Self::AddressTaken {
                carrier,
                address,
                sensor,
            } => write!(
                f,
                "{carrier}: the {sensor}'s address, {address:#04x}, \
                 is taken by one of the board's own parts"
            ),
            Self::NotOnCarrier { carrier, part } => {
                write!(f, "the product has no {part} on {carrier}")
            }
        }
    }
}

impl Error for LabBoardError {}
// ANCHOR_END: error

// ANCHOR: lab_board
/// The Lab Monitor's board: the carrier as esp32sim models it, every part of
/// it kept, with the sensor board's five parts added to its I²C bus.
pub struct LabBoard {
    chip: Chip,
    carrier: Carrier,
    /// esp32sim's model of the carrier, to which every call goes as well.
    inner: esp_soc::Board,
    sensors: Sensors,
    traffic: Traffic,
    /// The chip's time, in the board's clock, for the models that read it.
    clock: Arc<ImuMotion>,
    clock_hz: u64,
    environment: Environment,
    /// The last update period the sensors were brought up to date in.
    period: Option<u64>,
    /// The product's own parts, if a test asked for them.
    extras: Parts,
}
// ANCHOR_END: lab_board

// ANCHOR: parts
/// The parts the product adds to the carrier (Chapter 25), none until
/// [`LabBoard::with_extras`] adds them.
#[derive(Default)]
struct Parts {
    /// The status ring: the pin it is on, and its LEDs as they shine.
    ring: Option<(u8, Ws2812Chain)>,
    /// The tilt sensor's address, and its own clock and motion: the handling
    /// script (`--imu-motion 1`) moves it alone.
    tilt: Option<(Device, Arc<ImuMotion>)>,
}
// ANCHOR_END: parts

impl fmt::Debug for LabBoard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LabBoard")
            .field("chip", &self.chip)
            .field("carrier", &self.carrier.name)
            .field("environment", &self.environment)
            .finish_non_exhaustive()
    }
}

impl LabBoard {
    // ANCHOR: new
    /// The lab board for `chip`: the Waveshare board for the S3, the Mosaico
    /// for the S31, in a steady, quiet lab ([`Conditions::default`]).
    pub fn new(chip: Chip) -> Result<Self, LabBoardError> {
        let (carrier, inner) = match chip {
            Chip::S3 => (LCD4B, esp32sim_s3::board::make_board(LCD4B.name)),
            Chip::S31 => (MOSAICO, esp32sim_s31::board::make_board(MOSAICO.name)),
        };
        let mut inner = inner.ok_or(LabBoardError::NoCarrier {
            chip,
            carrier: carrier.name,
        })?;
        // The carrier's own parts, as esp32sim wires them: a sensor must not
        // answer where one of them does.
        let taken: Vec<(u8, u8)> = inner
            .i2c_devices()
            .into_iter()
            .map(|(bus, address, _)| (bus, address))
            .collect();
        if let Some(sensor) = SENSORS
            .into_iter()
            .find(|sensor| taken.contains(&(carrier.bus, sensor.address)))
        {
            return Err(LabBoardError::AddressTaken {
                carrier: carrier.name,
                address: sensor.address,
                sensor: sensor.name,
            });
        }
        let clock = Arc::new(ImuMotion::default());
        let clock_hz = chip.board_clock_hz();
        let mut board = Self {
            chip,
            carrier,
            inner,
            sensors: Sensors::new(&clock, clock_hz),
            traffic: Traffic::new(),
            clock,
            clock_hz,
            environment: Environment::steady(Conditions::default()),
            period: None,
            extras: Parts::default(),
        };
        board.update(0);
        Ok(board)
    }
    // ANCHOR_END: new

    /// The same board in `environment` instead.
    #[must_use]
    pub fn with_environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self.period = None;
        self.update(self.clock.cycle.load(Ordering::Relaxed));
        self
    }

    // ANCHOR: with_extras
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
    // ANCHOR_END: with_extras

    /// Handles to the sensor models, to look at them or change them.
    pub fn sensors(&self) -> Sensors {
        self.sensors.clone()
    }

    /// The board the sensors are plugged into.
    pub fn carrier(&self) -> Carrier {
        self.carrier
    }

    /// The harness's name for the carrier, which sets the flash, the PSRAM and
    /// (on the S31) the flash part to boot with: pass it to
    /// [`SimBuilder::board`](sim_harness::SimBuilder::board) along with the
    /// board model itself.
    pub fn base(&self) -> sim_harness::Board {
        match self.chip {
            Chip::S3 => sim_harness::Board::WaveshareLcd4b,
            Chip::S31 => sim_harness::Board::Mosaico,
        }
    }

    // ANCHOR: update
    /// Brings the sensors up to date with the environment at `now`, once per
    /// update period, with the conditions at the period's start.
    fn update(&mut self, now: VirtualCycle) {
        let step = self.clock_hz / UPDATES_PER_SECOND;
        let period = now / step;
        if self.period.replace(period) == Some(period) {
            return;
        }
        let nanos =
            u128::from(period * step) * 1_000_000_000 / u128::from(self.clock_hz);
        let since_power_on =
            Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX));
        self.sensors.apply(&self.environment.at(since_power_on));
    }

    /// The chip's time has reached `now`: the models read it from the clock,
    /// and the sensors follow the environment.
    fn advance(&mut self, now: VirtualCycle) {
        self.clock.cycle.store(now, Ordering::Relaxed);
        if let Some((_, motion)) = &self.extras.tilt {
            motion.cycle.store(now, Ordering::Relaxed);
        }
        self.update(now);
    }
    // ANCHOR_END: update
}

// ANCHOR: board_model
/// Every call goes to the carrier's model, so the panel, the touch screen and
/// the rest work as they do on the carrier alone. The board adds to three:
/// its I²C devices, its clock, and its report. (The product's extras, which
/// Chapter 25 adds with [`LabBoard::with_extras`], take a few calls first.)
impl BoardModel for LabBoard {
    fn name(&self) -> &'static str {
        "lab-board"
    }

    fn i2c_devices(&mut self) -> Vec<(u8, u8, Box<dyn I2cDevice>)> {
        let bus = self.carrier.bus;
        let sensors = self
            .sensors
            .on_bus(&self.traffic)
            .into_iter()
            .map(|(device, model)| (bus, device.address, model));
        let tilt = self.extras.tilt.as_ref().map(|(device, motion)| {
            let model: Box<dyn I2cDevice> = Box::new(Mpu6500::new(
                MpuVariant::Mpu6500,
                Arc::clone(motion),
                self.clock_hz,
            ));
            (bus, device.address, model)
        });
        self.inner
            .i2c_devices()
            .into_iter()
            .chain(sensors)
            .chain(tilt)
            .collect()
    }

    /// The S3's model calls a board's `advance_to` only if it says it uses
    /// GPIO edges; the lab board needs the calls for its clock, whatever its
    /// carrier's model says, so this one method is not forwarded.
    fn uses_gpio_edges(&self) -> bool {
        true
    }

    fn advance_to(&mut self, cycle: VirtualCycle) {
        self.advance(cycle);
        self.inner.advance_to(cycle);
    }

    fn advance_inputs_with_clock(
        &mut self,
        cycle: VirtualCycle,
        clock: &dyn Fn(u8) -> Option<(f64, u32)>,
    ) {
        self.advance(cycle);
        self.inner.advance_inputs_with_clock(cycle, clock);
    }

    fn report(&self) -> String {
        let inner = self.inner.report();
        let lab = self.traffic.report(self.carrier.name);
        if inner.is_empty() {
            lab
        } else {
            format!("{inner}\n{lab}")
        }
    }

    // Every other method goes to the carrier's model, as the last one,
    // `guest_reset`, does; the ring's and the tilt sensor's look at the
    // product's extras first.
    // ANCHOR_END: board_model

    fn gpio_changes(&mut self, changes: &[(u8, bool)]) {
        self.inner.gpio_changes(changes);
    }

    fn gpio_output_at(
        &mut self,
        cycle: VirtualCycle,
        changes: &[(u8, bool)],
        enabled: u64,
        output: u64,
    ) {
        self.inner.gpio_output_at(cycle, changes, enabled, output);
    }

    // ANCHOR: ring
    /// The RMT's frames on the ring's pin light the ring; any other pin's go
    /// to the carrier.
    fn rmt_frame(&mut self, pin: u8, bits: &[bool]) {
        match &mut self.extras.ring {
            Some((ring_pin, ring)) if *ring_pin == pin => ring.from_bits(bits),
            _ => self.inner.rmt_frame(pin, bits),
        }
    }

    fn leds(&self) -> Option<(&[[u8; 3]], u64)> {
        match &self.extras.ring {
            Some((_, ring)) => Some((&ring.leds, ring.updates)),
            None => self.inner.leds(),
        }
    }
    // ANCHOR_END: ring

    fn spi_tx(&mut self, host: u8, data: &[u8]) {
        self.inner.spi_tx(host, data);
    }

    fn spi_transfer(&mut self, host: u8, tx: &[u8], rx_len: usize) -> Vec<u8> {
        self.inner.spi_transfer(host, tx, rx_len)
    }

    fn uses_spi_pins(&self) -> bool {
        self.inner.uses_spi_pins()
    }

    fn spi_transfer_pins(
        &mut self,
        host: u8,
        pins: SpiPins,
        tx: &[u8],
        rx_len: usize,
    ) -> Vec<u8> {
        self.inner.spi_transfer_pins(host, pins, tx, rx_len)
    }

    fn uses_uart_pins(&self) -> bool {
        self.inner.uses_uart_pins()
    }

    fn uart_tx(&mut self, cycle: VirtualCycle, route: UartRoute, byte: u8) {
        self.inner.uart_tx(cycle, route, byte);
    }

    fn uart_rx(&mut self, cycle: VirtualCycle) -> Vec<UartInput> {
        self.inner.uart_rx(cycle)
    }

    fn gpio_events(&self) -> u64 {
        self.inner.gpio_events()
    }

    fn set_camera_picture(&mut self, picture: Picture) -> Result<(), &'static str> {
        self.inner.set_camera_picture(picture)
    }

    fn camera_frame(&mut self) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        self.inner.camera_frame()
    }

    fn camera_preview(&self, w: u32, h: u32) -> Option<Vec<u8>> {
        self.inner.camera_preview(w, h)
    }

    fn lcd_frame(&mut self, w: u32, h: u32, rgb565: &[u8]) {
        self.inner.lcd_frame(w, h, rgb565);
    }

    fn display(&self) -> Option<(u32, u32, Vec<u16>, u64)> {
        self.inner.display()
    }

    fn extra_displays(&self) -> usize {
        self.inner.extra_displays()
    }

    fn extra_display(&self, i: usize, since: u64) -> Option<(u32, u32, Vec<u16>, u64)> {
        self.inner.extra_display(i, since)
    }

    fn display_label(&self, i: usize) -> &'static str {
        self.inner.display_label(i)
    }

    fn display_frames(&self) -> u64 {
        self.inner.display_frames()
    }

    fn display_version(&self) -> u64 {
        self.inner.display_version()
    }

    fn display_quiet_push(&self) -> bool {
        self.inner.display_quiet_push()
    }

    fn display_push_hz(&self) -> u64 {
        self.inner.display_push_hz()
    }

    fn display_state(&self) -> Option<(bool, bool, u8)> {
        self.inner.display_state()
    }

    fn set_smooth_display(&mut self, on: bool) -> bool {
        self.inner.set_smooth_display(on)
    }

    /// The handling script moves the carrier's IMU, if it has one, and the
    /// product's tilt sensor.
    fn set_imu_motion(&mut self, mode: u32) -> bool {
        let tilt = match &self.extras.tilt {
            Some((_, motion)) => {
                motion.mode.store(mode, Ordering::Relaxed);
                true
            }
            None => false,
        };
        let inner = self.inner.set_imu_motion(mode);
        inner || tilt
    }

    fn imu_motion(&self) -> u32 {
        match &self.extras.tilt {
            Some((_, motion)) => motion.mode.load(Ordering::Relaxed),
            None => self.inner.imu_motion(),
        }
    }

    fn set_rtc_epoch(&mut self, seconds: u64) -> bool {
        self.inner.set_rtc_epoch(seconds)
    }

    fn gram(&self) -> Option<(Vec<u16>, usize, usize)> {
        self.inner.gram()
    }

    fn led_grids(&self) -> Vec<(&'static str, &[[u8; 3]], u64)> {
        self.inner.led_grids()
    }

    fn touch(&mut self, x: u16, y: u16, down: bool) {
        self.inner.touch(x, y, down);
    }

    fn touch_at(&mut self, cycle: VirtualCycle, x: u16, y: u16, down: bool) {
        self.inner.touch_at(cycle, x, y, down);
    }

    fn touch_contact(
        &mut self,
        cycle: VirtualCycle,
        id: u8,
        x: u16,
        y: u16,
        down: bool,
    ) {
        self.inner.touch_contact(cycle, id, x, y, down);
    }

    fn touch_irq(&self) -> Option<(u8, bool)> {
        self.inner.touch_irq()
    }

    fn input_levels(&self) -> Vec<(u8, bool)> {
        self.inner.input_levels()
    }

    fn pull_downs(&self) -> u64 {
        self.inner.pull_downs()
    }

    fn uses_gpio_waveform(&self) -> bool {
        self.inner.uses_gpio_waveform()
    }

    fn next_deadline(&self) -> Option<VirtualCycle> {
        self.inner.next_deadline()
    }

    fn released_inputs(&mut self) -> Vec<u8> {
        self.inner.released_inputs()
    }

    fn take_edges(&mut self) -> Vec<BoardEdge> {
        self.inner.take_edges()
    }

    fn named_pin(&self, name: &str) -> Option<u8> {
        self.inner.named_pin(name)
    }

    fn encoder(&self) -> Option<(u8, u8)> {
        self.inner.encoder()
    }

    fn keypad_key(&self, name: &str) -> Option<u8> {
        self.inner.keypad_key(name)
    }

    fn keypad_at(&mut self, cycle: VirtualCycle, key: u8, down: bool) {
        self.inner.keypad_at(cycle, key, down);
    }

    fn power_input(&mut self, cycle: VirtualCycle, input: PowerInput) -> bool {
        self.inner.power_input(cycle, input)
    }

    fn gpio_waveform_at(&mut self, cycle: VirtualCycle, routes: PinRoutes<'_>) {
        self.inner.gpio_waveform_at(cycle, routes);
    }

    fn camera_frame_with_clock(
        &mut self,
        clock: &dyn Fn(u8) -> Option<(f64, u32)>,
    ) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        self.inner.camera_frame_with_clock(clock)
    }

    fn camera_dvp_pins(&self) -> Option<[u8; 11]> {
        self.inner.camera_dvp_pins()
    }

    fn camera_frame_start(&mut self, claim: bool) -> Option<VirtualCycle> {
        self.inner.camera_frame_start(claim)
    }

    fn invalidate_camera_frame_start(&mut self) {
        self.inner.invalidate_camera_frame_start();
    }

    fn set_camera_jpeg(&mut self, jpeg: Jpeg) -> Result<(), JpegError> {
        self.inner.set_camera_jpeg(jpeg)
    }

    fn camera_frame_is_jpeg(&self) -> bool {
        self.inner.camera_frame_is_jpeg()
    }

    // ANCHOR: board_model
    fn guest_reset(&mut self, cycle: VirtualCycle, cause: u32) {
        self.inner.guest_reset(cycle, cause);
    }
}
// ANCHOR_END: board_model

#[cfg(test)]
mod tests {
    use super::*;

    /// The wiring's list of each carrier's parts is what esp32sim's model of
    /// the carrier puts on the bus: the firmware names what it finds by it.
    #[test]
    fn the_wiring_matches_esp32sims_carriers() {
        for chip in Chip::ALL {
            let mut board = LabBoard::new(chip).expect("the sensors fit");
            let carrier = board.carrier();
            let mut own: Vec<u8> = board
                .inner
                .i2c_devices()
                .into_iter()
                .filter(|&(bus, ..)| bus == carrier.bus)
                .map(|(_, address, _)| address)
                .collect();
            own.sort_unstable();
            let wired: Vec<u8> =
                carrier.own.iter().map(|device| device.address).collect();
            assert_eq!(own, wired, "{}", carrier.name);
        }
    }

    #[test]
    fn the_bus_has_the_carriers_parts_and_the_sensors() {
        for chip in Chip::ALL {
            let mut board = LabBoard::new(chip).expect("the sensors fit");
            let carrier = board.carrier();
            let mut on_bus: Vec<u8> = board
                .i2c_devices()
                .into_iter()
                .map(|(_, address, _)| address)
                .collect();
            on_bus.sort_unstable();
            let mut wired: Vec<u8> =
                carrier.devices().map(|device| device.address).collect();
            wired.sort_unstable();
            assert_eq!(on_bus, wired, "{}", carrier.name);
        }
    }

    #[test]
    fn the_products_extras_go_on_the_waveshare_board_only() {
        let mut board = LabBoard::new(Chip::S3)
            .and_then(|board| board.with_extras(Extras::LCD4B))
            .expect("room for the extras");
        let on_bus: Vec<u8> = board
            .i2c_devices()
            .into_iter()
            .map(|(_, address, _)| address)
            .collect();
        assert!(on_bus.contains(&0x69));
        assert_eq!(board.leds().map(|(leds, _)| leds.len()), Some(12));
        let mosaico = LabBoard::new(Chip::S31).expect("the sensors fit");
        assert_eq!(
            mosaico.with_extras(Extras::LCD4B).err(),
            Some(LabBoardError::NotOnCarrier {
                carrier: "mosaico",
                part: "status ring"
            })
        );
    }

    #[test]
    fn the_ring_takes_the_rmts_frames_on_its_pin() {
        let mut board = LabBoard::new(Chip::S3)
            .and_then(|board| board.with_extras(Extras::LCD4B))
            .expect("room for the extras");
        // Green 0x10, red 0x28, blue 0x11 on the first LED, most significant
        // bit first.
        let bits: Vec<bool> = [0x10_u8, 0x28, 0x11]
            .into_iter()
            .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1 == 1))
            .collect();
        board.rmt_frame(8, &bits);
        assert_eq!(board.leds().map(|(_, updates)| updates), Some(0));
        board.rmt_frame(15, &bits);
        let (leds, updates) = board.leds().expect("a ring");
        assert_eq!((leds[0], updates), ([0x28, 0x10, 0x11], 1));
    }

    #[test]
    fn the_sensors_follow_the_environment_at_whole_periods() {
        let lab = Environment::steady(Conditions::default())
            .then(Duration::from_secs(1), |c| Conditions { air: 31.5, ..c });
        let mut board = LabBoard::new(Chip::S31)
            .expect("the sensors fit")
            .with_environment(lab);
        let sensors = board.sensors();
        let air = || {
            let mut bmp280 = sensors.bmp280.borrow_mut();
            // A forced measurement, as the firmware asks for one.
            bmp280.start(false);
            bmp280.write(0xf4);
            bmp280.write(0x25);
            bmp280.compensate().0
        };
        assert_eq!(air(), 2150);
        // Half a second, and 7 ms into the period: the values at its start.
        board.advance_to(507_000_000);
        assert_eq!(air(), 2650);
        board.advance_to(2_000_000_000);
        assert_eq!(air(), 3150);
    }
}
