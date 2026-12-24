//! The heater block: an aluminum block with a heater, a probe in a hole, and
//! a thermal cutout on its side, as a model that runs in emulated time.

use std::ops::Range;
use std::time::Duration;

// ANCHOR: constants
/// The room, in °C.
pub const AMBIENT: f64 = 22.0;
/// The block's heat capacity, in joules per kelvin: about 11 g of aluminum.
pub const HEAT_CAPACITY: f64 = 10.0;
/// The heater's power while it is on, in watts.
pub const HEATER_WATTS: f64 = 30.0;
/// What the block loses to the room, in watts per kelvin above it.
pub const LOSS: f64 = 0.15;
/// How slowly the probe follows the block: the time constant of its lag.
pub const PROBE_LAG: Duration = Duration::from_millis(500);
/// The cutout opens when the block reaches this, in °C, and stays open.
pub const CUTOUT: f64 = 60.0;
/// The model's time step: 1 ms.
pub const STEP: Duration = Duration::from_millis(1);
// ANCHOR_END: constants

/// What can go wrong with the rig, for a test to choose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fault {
    /// Nothing: the heater does what the chip says.
    #[default]
    None,
    /// The heater's MOSFET has failed short: the heater is on whatever the chip
    /// says, until the cutout opens.
    StuckOn,
    /// The probe stops for [`SILENCE`], as a loose connector would stop it: its
    /// line stays low, then it reads again.
    ProbeSilent,
}

/// When a [`Fault::ProbeSilent`] probe sends nothing: a second, while the
/// block is still heating up.
pub const SILENCE: Range<Duration> = Duration::from_secs(3)..Duration::from_secs(4);

// ANCHOR: block
/// The block's state. Time is emulated time since power-on; the model moves
/// in steps of [`STEP`], with sums and products only, so a run repeats to the
/// last bit on any host.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    now: Duration,
    /// The block's temperature and the probe's, in °C.
    block: f64,
    probe: f64,
    /// What the chip drives on the heater's gate.
    gate: bool,
    cutout_open: bool,
    fault: Fault,
}

impl Block {
    /// A block at room temperature, heater off, cutout closed.
    pub fn new(fault: Fault) -> Self {
        Self {
            now: Duration::ZERO,
            block: AMBIENT,
            probe: AMBIENT,
            gate: false,
            cutout_open: false,
            fault,
        }
    }

    /// What is wrong with the rig.
    pub fn fault(&self) -> Fault {
        self.fault
    }

    /// Whether the heater heats: its gate is on (or its MOSFET is stuck), and
    /// the cutout is closed.
    pub fn heating(&self) -> bool {
        (self.gate || self.fault == Fault::StuckOn) && !self.cutout_open
    }

    /// Runs the model up to `t`, in whole steps.
    pub fn run_until(&mut self, t: Duration) {
        let dt = STEP.as_secs_f64();
        let lag = PROBE_LAG.as_secs_f64();
        while self.now + STEP <= t {
            let power = if self.heating() { HEATER_WATTS } else { 0.0 };
            let flow = power - LOSS * (self.block - AMBIENT);
            self.block += flow / HEAT_CAPACITY * dt;
            self.probe += (self.block - self.probe) / lag * dt;
            self.now += STEP;
        }
    }

    /// The chip drives the heater's gate from `t` on.
    pub fn set_gate(&mut self, t: Duration, on: bool) {
        self.run_until(t);
        self.gate = on;
    }

    /// Opens the cutout if the block has reached [`CUTOUT`]; true if it
    /// opened now.
    pub fn check_cutout(&mut self) -> bool {
        let opens = !self.cutout_open && self.block >= CUTOUT;
        self.cutout_open |= opens;
        opens
    }

    /// What the probe reads, in °C.
    pub fn probe(&self) -> f64 {
        self.probe
    }

    /// The block's own temperature, in °C.
    pub fn temperature(&self) -> f64 {
        self.block
    }
}
// ANCHOR_END: block

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_left_alone_stays_at_room_temperature() {
        let mut block = Block::new(Fault::None);
        block.run_until(Duration::from_secs(60));
        assert_eq!(block.probe(), AMBIENT);
    }

    #[test]
    fn the_heater_warms_it_about_three_degrees_a_second_and_the_probe_lags() {
        let mut block = Block::new(Fault::None);
        block.set_gate(Duration::ZERO, true);
        block.run_until(Duration::from_secs(1));
        let warmed = block.temperature() - AMBIENT;
        assert!((2.8..3.0).contains(&warmed), "{warmed}");
        assert!(block.probe() < block.temperature() - 1.0);
    }

    #[test]
    fn a_stuck_heater_opens_the_cutout_which_stays_open() {
        let mut block = Block::new(Fault::StuckOn);
        let mut opened = None;
        for tenth in 1..400 {
            block.run_until(Duration::from_millis(tenth * 100));
            if block.check_cutout() {
                opened = Some(tenth);
            }
        }
        let opened = opened.expect("the cutout opens");
        assert!((130..160).contains(&opened), "{opened}");
        assert!(!block.heating());
        assert!(block.temperature() < CUTOUT);
    }
}
