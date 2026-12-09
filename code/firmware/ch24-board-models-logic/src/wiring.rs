//! The Lab Monitor's wiring: which part answers at which I²C address, and which
//! pins the bus is on, for each board the sensors plug into; and the pins of
//! the chapter's two other boards, the heater rig and the thermocouple.
//!
//! The firmware and its board model in `code/host/lab-board` both read these
//! constants, so they cannot disagree about where a sensor is. A board model is
//! a claim about the hardware; keeping the claim in one place is what makes it
//! checkable.

use core::fmt;

// ANCHOR: device
/// A part on an I²C bus: its name and its 7-bit address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: &'static str,
    pub address: u8,
}

/// The Lab Monitor's sensor board. One board for both carriers, so its
/// addresses must be free on both: the INA226's default, 0x40, is the
/// ES7210's on the Waveshare board (A0 to the supply moves it to 0x41), and
/// 0x69, the AMG8833's default, is the BMI270's on the Mosaico (AD_SELECT to
/// ground gives 0x68).
pub const AHT20: Device = Device {
    name: "aht20",
    address: 0x38,
};
pub const BMP280: Device = Device {
    name: "bmp280",
    address: 0x76,
};
pub const INA226: Device = Device {
    name: "ina226",
    address: 0x41,
};
pub const TCS34725: Device = Device {
    name: "tcs34725",
    address: 0x29,
};
pub const AMG8833: Device = Device {
    name: "amg8833",
    address: 0x68,
};

/// Every part of the sensor board.
pub const SENSORS: [Device; 5] = [AHT20, BMP280, INA226, TCS34725, AMG8833];

/// The INA226 measures the bench supply's current as the voltage across this
/// shunt resistor: 0.1 Ω, so 100 mA make 10 mV.
pub const SHUNT_MILLIOHMS: u32 = 100;
// ANCHOR_END: device

// ANCHOR: carrier
/// A board the sensor board plugs into: the I²C bus it brings out, and the
/// parts it already has on that bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Carrier {
    /// The board's name in esp32sim (`--board`).
    pub name: &'static str,
    /// The I²C controller the connector is on: 0 for I2C0.
    pub bus: u8,
    pub sda: u8,
    pub scl: u8,
    /// The board's own parts on that bus.
    pub own: &'static [Device],
}

/// Waveshare's ESP32-S3-Touch-LCD-4B: the I/O expander that resets the panel,
/// the touch controller and the two audio codecs share I2C0 on GPIO 47 and 48.
pub const LCD4B: Carrier = Carrier {
    name: "waveshare-lcd4b",
    bus: 0,
    sda: 47,
    scl: 48,
    own: &[
        Device {
            name: "gt911",
            address: 0x14,
        },
        Device {
            name: "es8311",
            address: 0x18,
        },
        Device {
            name: "tca9554",
            address: 0x20,
        },
        Device {
            name: "es7210",
            address: 0x40,
        },
    ],
};

/// Espressif's ESP-Mosaico: codec, magnetometers, fuel gauge, touch and IMU on
/// I2C0, on GPIO 56 and 3.
pub const MOSAICO: Carrier = Carrier {
    name: "mosaico",
    bus: 0,
    sda: 56,
    scl: 3,
    own: &[
        Device {
            name: "bmm150",
            address: 0x11,
        },
        Device {
            name: "bmm150",
            address: 0x12,
        },
        Device {
            name: "es8311",
            address: 0x19,
        },
        Device {
            name: "bq27220",
            address: 0x55,
        },
        Device {
            name: "cst9220",
            address: 0x5a,
        },
        Device {
            name: "bmi270",
            address: 0x69,
        },
    ],
};
// ANCHOR_END: carrier

// ANCHOR: checks
impl Carrier {
    /// Every part on the bus with the sensor board plugged in: the board's own,
    /// then the sensors.
    pub fn devices(&self) -> impl Iterator<Item = Device> + '_ {
        self.own.iter().copied().chain(SENSORS)
    }

    /// The name of the part at `address`, if the wiring has one there.
    pub fn name_of(&self, address: u8) -> Option<&'static str> {
        self.devices()
            .find(|device| device.address == address)
            .map(|device| device.name)
    }

    /// The first two parts that answer at the same address, if any: on a real
    /// bus both would acknowledge, and every read would mix their answers.
    pub fn conflict(&self) -> Option<(Device, Device)> {
        self.devices().enumerate().find_map(|(i, first)| {
            self.devices()
                .skip(i + 1)
                .find(|second| second.address == first.address)
                .map(|second| (first, second))
        })
    }

    /// Checks the pins a program took against the wiring: esp-hal hands out
    /// pins as types (`GPIO47`), which no constant can name, so the program
    /// checks their numbers once it has them.
    pub fn check_pins(&self, sda: u8, scl: u8) -> Result<(), PinMismatch> {
        check(self.name, [("SDA", self.sda, sda), ("SCL", self.scl, scl)])
    }
}

/// The first of `pins` (signal, wired, taken) whose numbers differ.
fn check<const N: usize>(
    board: &'static str,
    pins: [(&'static str, u8, u8); N],
) -> Result<(), PinMismatch> {
    pins.into_iter()
        .find(|(_, wired, taken)| wired != taken)
        .map_or(Ok(()), |(signal, wired, taken)| {
            Err(PinMismatch {
                board,
                signal,
                wired,
                taken,
            })
        })
}

/// A program took another pin for a signal than the wiring names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinMismatch {
    pub board: &'static str,
    pub signal: &'static str,
    pub wired: u8,
    pub taken: u8,
}

impl fmt::Display for PinMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} is wired to GPIO {}, the program took GPIO {}",
            self.board, self.signal, self.wired, self.taken
        )
    }
}

impl core::error::Error for PinMismatch {}
// ANCHOR_END: checks

// ANCHOR: heater_rig
/// The heater rig of the socket board (S3): a TMP05 probe whose pulses come
/// in on one pin, a heater the chip switches through a MOSFET, a thermal
/// cutout, a switch on the heater block that opens when it overheats, and a
/// serial line to a bench computer on UART1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaterRig {
    /// The probe's output.
    pub probe: u8,
    /// The heater's gate, on while high.
    pub heater: u8,
    /// The cutout: closed, it holds the line low; open, the chip's pull-up
    /// takes it high.
    pub cutout: u8,
    /// UART1's TX: the chip's answers, to the bench computer.
    pub terminal_tx: u8,
    /// UART1's RX: the bench computer's commands.
    pub terminal_rx: u8,
}

pub const HEATER_RIG: HeaterRig = HeaterRig {
    probe: 18,
    heater: 5,
    cutout: 6,
    terminal_tx: 17,
    terminal_rx: 21,
};

/// The serial line's speed, on both ends.
pub const TERMINAL_BAUD: u32 = 115_200;

impl HeaterRig {
    /// Checks the pins a program took, `taken`, against the rig's wiring.
    pub fn check_pins(&self, taken: &HeaterRig) -> Result<(), PinMismatch> {
        check(
            "heater rig",
            [
                ("the probe", self.probe, taken.probe),
                ("the heater", self.heater, taken.heater),
                ("the cutout", self.cutout, taken.cutout),
                ("the terminal's TX", self.terminal_tx, taken.terminal_tx),
                ("the terminal's RX", self.terminal_rx, taken.terminal_rx),
            ],
        )
    }
}
// ANCHOR_END: heater_rig

// ANCHOR: spi_part
/// A part on an SPI bus: the GP-SPI controller (2 for SPI2, as esp32sim
/// numbers them) and its pins. Chip select is a GPIO the firmware drives
/// itself, so a board model sees it change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiPart {
    pub name: &'static str,
    pub host: u8,
    pub sclk: u8,
    pub miso: u8,
    pub cs: u8,
}

/// The thermocouple board (both chips): a bare module with a MAX31855 on SPI2.
/// The converter only sends, so there is no MOSI.
pub const MAX31855: SpiPart = SpiPart {
    name: "max31855",
    host: 2,
    sclk: 12,
    miso: 13,
    cs: 10,
};

impl SpiPart {
    /// Checks the pins a program took against the part's wiring.
    pub fn check_pins(&self, sclk: u8, miso: u8, cs: u8) -> Result<(), PinMismatch> {
        check(
            self.name,
            [
                ("SCLK", self.sclk, sclk),
                ("MISO", self.miso, miso),
                ("CS", self.cs, cs),
            ],
        )
    }
}
// ANCHOR_END: spi_part

#[cfg(test)]
mod tests {
    use super::*;

    // ANCHOR: no_conflicts
    #[test]
    fn the_sensor_board_fits_both_carriers() {
        assert_eq!(LCD4B.conflict(), None);
        assert_eq!(MOSAICO.conflict(), None);
    }

    #[test]
    fn the_parts_defaults_would_not() {
        // With the INA226 and the AMG8833 at their default addresses, each
        // carrier has one part that answers twice.
        let defaults = |address| match address {
            0x41 => 0x40,
            0x68 => 0x69,
            other => other,
        };
        for carrier in [LCD4B, MOSAICO] {
            let clashes = SENSORS
                .iter()
                .filter(|sensor| {
                    carrier
                        .own
                        .iter()
                        .any(|own| own.address == defaults(sensor.address))
                })
                .count();
            assert_eq!(clashes, 1, "{}", carrier.name);
        }
    }
    // ANCHOR_END: no_conflicts

    #[test]
    fn names_the_parts_on_the_bus() {
        assert_eq!(LCD4B.name_of(0x40), Some("es7210"));
        assert_eq!(LCD4B.name_of(0x41), Some("ina226"));
        assert_eq!(MOSAICO.name_of(0x69), Some("bmi270"));
        assert_eq!(MOSAICO.name_of(0x68), Some("amg8833"));
        assert_eq!(MOSAICO.name_of(0x77), None);
        assert_eq!(LCD4B.devices().count(), 9);
        assert_eq!(MOSAICO.devices().count(), 11);
    }

    #[test]
    fn a_wrong_pin_is_reported() {
        assert_eq!(LCD4B.check_pins(47, 48), Ok(()));
        let error = MOSAICO.check_pins(56, 9).unwrap_err();
        assert_eq!(
            error.to_string(),
            "mosaico: SCL is wired to GPIO 3, the program took GPIO 9"
        );
        assert_eq!(HEATER_RIG.check_pins(&HEATER_RIG), Ok(()));
        let swapped = HeaterRig {
            terminal_tx: 21,
            terminal_rx: 17,
            ..HEATER_RIG
        };
        assert_eq!(
            HEATER_RIG.check_pins(&swapped).unwrap_err().signal,
            "the terminal's TX"
        );
    }

    #[test]
    fn a_conflict_names_both_parts() {
        const CLASH: Carrier = Carrier {
            name: "test",
            bus: 0,
            sda: 0,
            scl: 1,
            own: &[Device {
                name: "sht21",
                address: 0x38,
            }],
        };
        let (first, second) = CLASH.conflict().expect("two parts at 0x38");
        assert_eq!((first.name, second.name), ("sht21", "aht20"));
    }
}
