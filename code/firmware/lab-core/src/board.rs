//! What a board has, as data. The board-support crates fill one
//! [`BoardInfo`] each; the UI and the tasks read it instead of asking which
//! chip they were built for, so `lab-core` and `lab-ui` hold no `cfg`.

use core::fmt;

use ch24_board_models_logic::wiring::{Carrier, Device};

// ANCHOR: board_info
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
// ANCHOR_END: board_info

// ANCHOR: extras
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
// ANCHOR_END: extras

impl fmt::Display for BoardInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shape = match self.shape {
            Shape::Square => "square panel",
            Shape::Round => "round panel",
        };
        write!(f, "{} on the {}: {shape}", self.name, self.chip)?;
        if let Some(codec) = self.extras.tone {
            write!(f, ", alarm tone ({})", codec.name)?;
        }
        if let Some(StatusLeds { pin, count }) = self.extras.leds {
            write!(f, ", {count} status LEDs on GPIO {pin}")?;
        }
        if let Some(tilt) = self.extras.tilt {
            write!(f, ", tilt ({} at {:#04x})", tilt.name, tilt.address)?;
        }
        if self.ble {
            f.write_str(", Bluetooth LE")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;

    use ch24_board_models_logic::wiring::{LCD4B, MOSAICO};

    use super::*;

    #[test]
    fn a_board_describes_itself_in_one_line() {
        let lcd4b = BoardInfo {
            name: "waveshare-lcd4b",
            chip: "esp32s3",
            shape: Shape::Square,
            ble: true,
            carrier: LCD4B,
            extras: Extras::LCD4B,
        };
        assert_eq!(
            lcd4b.to_string(),
            "waveshare-lcd4b on the esp32s3: square panel, alarm tone (es8311), \
             12 status LEDs on GPIO 15, tilt (mpu6500 at 0x69), Bluetooth LE"
        );
        let mosaico = BoardInfo {
            name: "mosaico",
            chip: "esp32s31",
            shape: Shape::Round,
            ble: false,
            carrier: MOSAICO,
            extras: Extras::NONE,
        };
        assert_eq!(mosaico.to_string(), "mosaico on the esp32s31: round panel");
    }

    #[test]
    fn the_extras_fit_on_the_carriers_bus() {
        for device in Extras::LCD4B.on_bus() {
            assert_eq!(LCD4B.name_of(device.address), None, "{}", device.name);
        }
        assert!(LCD4B.own.contains(&CODEC));
    }
}
