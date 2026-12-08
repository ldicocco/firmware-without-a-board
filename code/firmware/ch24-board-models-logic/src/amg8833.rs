//! A driver for Panasonic's AMG8833 (Grid-EYE), an 8 × 8 thermal camera, from its
//! reference specification: the registers of section 4-10 and the formats of
//! section 4-11.

use ch06_sensor_pipeline_logic::Temperature;
use embedded_hal_async::i2c::I2c;

use crate::Error;

/// Power control: 0x00 is normal mode.
const PCTL: u8 = 0x00;
/// Reset: 0x3F is the initial reset, which also clears the flags.
const RST: u8 = 0x01;
/// Frame rate: 0x00 is ten frames a second, 0x01 one.
const FPSC: u8 = 0x02;
/// The thermistor's reading, two bytes, low first.
const TTHL: u8 = 0x0e;
/// The first pixel's reading; 64 pixels of two bytes follow, row by row.
const T01L: u8 = 0x80;

/// The thermistor counts in sixteenths of a degree, as sign and magnitude.
pub fn thermistor(word: u16) -> Temperature {
    let magnitude = i32::from(word & 0x07ff) * 100 / 16;
    let sign = if word & 0x0800 == 0 { 1 } else { -1 };
    Temperature::from_centi(sign * magnitude)
}

/// A pixel counts in quarters of a degree, in 12-bit two's complement.
pub fn pixel(word: u16) -> Temperature {
    // Move the sign bit to the top, then shift back with the sign.
    let quarters = (word << 4).cast_signed() >> 4;
    Temperature::from_centi(i32::from(quarters) * 25)
}

// ANCHOR: frame
/// One frame: 64 temperatures, row by row from the top left as the lens sees
/// the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame(pub [Temperature; 64]);

impl Frame {
    /// The hottest pixel: what an alarm on a hot surface watches.
    pub fn hottest(&self) -> Temperature {
        self.0.iter().copied().max().unwrap_or_default()
    }

    /// The frame's mean, to the hundredth.
    pub fn mean(&self) -> Temperature {
        let sum: i32 = self.0.iter().map(|pixel| pixel.centi()).sum();
        Temperature::from_centi(sum / 64)
    }
}
// ANCHOR_END: frame

// ANCHOR: driver
/// An AMG8833 at `address` (0x68 with AD_SELECT to ground, 0x69 to the supply).
pub struct Amg8833<I2C> {
    i2c: I2C,
    address: u8,
}

impl<I2C: I2c> Amg8833<I2C> {
    pub fn new(i2c: I2C, address: u8) -> Self {
        Self { i2c, address }
    }

    /// Wakes the camera: normal mode, an initial reset, ten frames a second.
    /// The first frame is ready a tenth of a second later. The part has no
    /// identity register, so a part that acknowledges is taken for one.
    pub async fn start(&mut self) -> Result<(), Error<I2C::Error>> {
        for command in [[PCTL, 0x00], [RST, 0x3f], [FPSC, 0x00]] {
            self.i2c.write(self.address, &command).await?;
        }
        Ok(())
    }

    /// The temperature of the camera's own board.
    pub async fn thermistor(&mut self) -> Result<Temperature, Error<I2C::Error>> {
        let mut bytes = [0; 2];
        self.i2c
            .write_read(self.address, &[TTHL], &mut bytes)
            .await?;
        Ok(thermistor(u16::from_le_bytes(bytes)))
    }

    /// The last frame, in one read of 128 bytes.
    pub async fn frame(&mut self) -> Result<Frame, Error<I2C::Error>> {
        let mut bytes = [0; 128];
        self.i2c
            .write_read(self.address, &[T01L], &mut bytes)
            .await?;
        let mut frame = Frame([Temperature::default(); 64]);
        let (words, _) = bytes.as_chunks::<2>();
        for (out, &word) in frame.0.iter_mut().zip(words) {
            *out = pixel(u16::from_le_bytes(word));
        }
        Ok(frame)
    }

    /// Gives the bus back.
    pub fn release(self) -> I2C {
        self.i2c
    }
}
// ANCHOR_END: driver

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_specification_examples() {
        // Section 4-11: the thermistor's 0x0010 is 1 °C, 0x0801 is -0.0625 °C
        // (shown to the hundredth); a pixel's 0x0064 is 25 °C, 0x0FFF -0.25 °C.
        assert_eq!(thermistor(0x0010), Temperature::from_centi(100));
        assert_eq!(thermistor(0x0801), Temperature::from_centi(-6));
        assert_eq!(thermistor(0x01f4), Temperature::from_centi(3125));
        assert_eq!(pixel(0x0064), Temperature::from_centi(2500));
        assert_eq!(pixel(0x0fff), Temperature::from_centi(-25));
        assert_eq!(pixel(0x0001), Temperature::from_centi(25));
    }

    #[test]
    fn a_frame_has_a_hottest_pixel_and_a_mean() {
        let mut pixels = [Temperature::from_centi(2000); 64];
        pixels[27] = Temperature::from_centi(8000);
        let frame = Frame(pixels);
        assert_eq!(frame.hottest(), Temperature::from_centi(8000));
        assert_eq!(frame.mean(), Temperature::from_centi(2093));
    }
}
