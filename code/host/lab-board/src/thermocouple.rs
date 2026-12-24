//! The thermocouple board: a bare module, nothing on it but a MAX31855 on SPI2
//! (Chapter 24). The board watches the converter's chip select and answers the
//! transactions made while it is low with the frame the converter would send.

use std::cell::RefCell;
use std::fmt;
use std::iter;
use std::rc::Rc;

use ch24_board_models_logic::max31855::{Fault, Reading, Temperature};
use ch24_board_models_logic::wiring::{MAX31855, SpiPart};
use esp_soc::BoardModel;

// ANCHOR: converter
/// What the converter measures, and what the chip asked of it. A clone is a
/// second handle to the same converter: the board keeps one, a test another.
#[derive(Clone)]
pub struct Thermocouple(Rc<RefCell<Converter>>);

struct Converter {
    reading: Reading,
    fault: Option<Fault>,
    /// Frames sent: transactions with chip select low.
    frames: u32,
    /// Transactions on the converter's bus with chip select high, which it
    /// did not see.
    missed: u32,
}

impl Thermocouple {
    /// The probe's tip and the cold junction at these temperatures, to the
    /// converter's resolution.
    pub fn measure(&self, probe: Temperature, junction: Temperature) {
        self.0.borrow_mut().reading = Reading::nearest(probe, junction);
    }

    /// A fault on the thermocouple's wires, or `None` to clear it.
    pub fn fail(&self, fault: Option<Fault>) {
        self.0.borrow_mut().fault = fault;
    }

    /// The frames the converter has sent.
    pub fn frames(&self) -> u32 {
        self.0.borrow().frames
    }

    /// The transactions on its bus it did not take part in.
    pub fn missed(&self) -> u32 {
        self.0.borrow().missed
    }
}
// ANCHOR_END: converter

impl fmt::Debug for Thermocouple {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let converter = self.0.borrow();
        f.debug_struct("Thermocouple")
            .field("reading", &converter.reading)
            .field("fault", &converter.fault)
            .field("frames", &converter.frames)
            .finish_non_exhaustive()
    }
}

// ANCHOR: board
/// The board: the converter, at the pins of the shared wiring.
pub struct ThermocoupleBoard {
    part: SpiPart,
    /// Chip select is low.
    selected: bool,
    converter: Thermocouple,
}

impl ThermocoupleBoard {
    /// The board on a bench at 23 °C: the probe's tip and the cold junction
    /// at the same temperature, no fault.
    pub fn new() -> Self {
        let room = Temperature::from_centi(2300);
        let converter = Thermocouple(Rc::new(RefCell::new(Converter {
            reading: Reading::nearest(room, room),
            fault: None,
            frames: 0,
            missed: 0,
        })));
        Self {
            part: MAX31855,
            selected: false,
            converter,
        }
    }

    /// A handle to the converter, for a test to keep.
    pub fn converter(&self) -> Thermocouple {
        self.converter.clone()
    }
}

impl Default for ThermocoupleBoard {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardModel for ThermocoupleBoard {
    fn name(&self) -> &'static str {
        "thermocouple"
    }

    /// Chip select is a GPIO: both chips deliver its changes when the firmware
    /// writes the register, and the S3 delivers any still pending before it
    /// hands the board a transaction.
    fn gpio_changes(&mut self, changes: &[(u8, bool)]) {
        if let Some(&(_, level)) =
            changes.iter().rev().find(|(pin, _)| *pin == self.part.cs)
        {
            self.selected = !level;
        }
    }

    /// The converter drives MISO only while selected; otherwise the line
    /// stays high. Past the frame's four bytes the model sends ones.
    fn spi_transfer(&mut self, host: u8, _tx: &[u8], rx_len: usize) -> Vec<u8> {
        let mut converter = self.converter.0.borrow_mut();
        if host != self.part.host {
            return vec![0xff; rx_len];
        }
        if !self.selected {
            converter.missed += 1;
            return vec![0xff; rx_len];
        }
        converter.frames += 1;
        let frame = converter.reading.frame(converter.fault);
        frame
            .into_iter()
            .chain(iter::repeat(0xff))
            .take(rx_len)
            .collect()
    }
}
// ANCHOR_END: board

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_converter_answers_only_while_selected() {
        let mut board = ThermocoupleBoard::new();
        let converter = board.converter();
        let room = Reading::nearest(
            Temperature::from_centi(2300),
            Temperature::from_centi(2300),
        );

        assert_eq!(board.spi_transfer(2, &[], 4), vec![0xff; 4]);
        board.gpio_changes(&[(MAX31855.cs, true), (MAX31855.cs, false)]);
        assert_eq!(board.spi_transfer(2, &[], 4), room.frame(None));
        // Another controller's transaction is not the converter's.
        assert_eq!(board.spi_transfer(3, &[], 4), vec![0xff; 4]);
        converter.fail(Some(Fault::Open));
        assert_eq!(
            board.spi_transfer(2, &[], 6)[..4],
            room.frame(Some(Fault::Open))
        );
        board.gpio_changes(&[(MAX31855.cs, true)]);
        assert_eq!(board.spi_transfer(2, &[], 4), vec![0xff; 4]);

        assert_eq!((converter.frames(), converter.missed()), (2, 2));
    }
}
