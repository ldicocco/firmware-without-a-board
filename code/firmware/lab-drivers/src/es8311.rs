//! The ES8311, the audio codec beside the Waveshare board's speaker. The
//! ESP32-S3 sends it samples over I²S; the codec turns them into the voltage
//! the speaker's amplifier takes. It does nothing until it is set up over I²C:
//! clocks, the serial format, power to the converter, and the volume.
//!
//! The sequence follows `es8311_init` in Espressif's esp-bsp component
//! (`components/es8311/es8311.c`), for a codec that takes its clocks from the
//! chip (slave mode), a master clock of 256 times the sample rate on the MCLK
//! pin, 16 kHz and 16-bit samples.

use core::fmt;

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::i2c::{self, I2c};

/// The codec's address with its CE pin low, as on the Waveshare board; 0x19
/// with it high, as on the Mosaico.
pub const ADDRESS: u8 = 0x18;

/// The chip's identity, in registers 0xFD and 0xFE.
const CHIP_ID: [u8; 2] = [0x83, 0x11];
const ID_REGISTER: u8 = 0xFD;

/// The DAC's volume (0 is -95.5 dB, 0xBF is 0 dB, 0xFF is +32 dB) and the
/// DAC's mute bits.
const VOLUME: u8 = 0x32;
const DAC_MUTE: u8 = 0x31;
const MUTE_BITS: u8 = 0x60;

// ANCHOR: steps
/// One step of the bring-up: a register written, a register changed in
/// some bits, or a pause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Write {
        register: u8,
        value: u8,
    },
    /// Keeps the bits of `keep` that the register has, and sets `set`.
    Update {
        register: u8,
        keep: u8,
        set: u8,
    },
    WaitMs(u32),
}

const fn write(register: u8, value: u8) -> Step {
    Step::Write { register, value }
}

const fn update(register: u8, keep: u8, set: u8) -> Step {
    Step::Update {
        register,
        keep,
        set,
    }
}

/// The bring-up for slave mode, MCLK from its pin at 4.096 MHz, 16 kHz and
/// 16-bit I²S, the DAC on, the ADC's path set as esp-bsp sets it.
pub const START: [Step; 22] = [
    // Reset the digital part, then start it again.
    write(0x00, 0x1F),
    Step::WaitMs(20),
    write(0x00, 0x00),
    write(0x00, 0x80),
    // Clocks: MCLK from the pin, every clock on.
    write(0x01, 0x3F),
    // SCLK not inverted.
    update(0x06, !0x20, 0x00),
    // The divider table's row for 4.096 MHz and 16 kHz: no pre-divider, no
    // multiplier, oversampling 16, ADC and DAC dividers 1, LRCK 256.
    update(0x02, 0x07, 0x00),
    write(0x03, 0x10),
    write(0x04, 0x10),
    write(0x05, 0x00),
    update(0x06, 0xE0, 0x03),
    update(0x07, 0xC0, 0x00),
    write(0x08, 0xFF),
    // Slave mode: the chip drives BCLK and LRCK.
    update(0x00, 0xBF, 0x00),
    // Serial ports in and out: I²S, 16 bits.
    write(0x09, 0x0C),
    write(0x0A, 0x0C),
    // Power: analog on, the ADC's modulator, the DAC, the output driver.
    write(0x0D, 0x01),
    write(0x0E, 0x02),
    write(0x12, 0x00),
    write(0x13, 0x10),
    // The ADC's equalizer bypassed with DC offset removal; the DAC's too.
    write(0x1C, 0x6A),
    write(0x37, 0x08),
];
// ANCHOR_END: steps

/// What can go wrong with the codec.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    Bus(E),
    /// Something answered, but its identity registers name another part.
    WrongPart {
        found: [u8; 2],
    },
}

impl<E: i2c::Error> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(error) => write!(f, "I²C bus: {}", error.kind()),
            Self::WrongPart { found: [a, b] } => {
                write!(f, "another part (ID {a:#04x} {b:#04x})")
            }
        }
    }
}

impl<E: i2c::Error> core::error::Error for Error<E> {}

impl<E> From<E> for Error<E> {
    fn from(error: E) -> Self {
        Self::Bus(error)
    }
}

// ANCHOR: driver
/// An ES8311 on an I²C bus.
pub struct Es8311<I2C> {
    i2c: I2C,
    address: u8,
}

impl<I2C: I2c> Es8311<I2C> {
    pub fn new(i2c: I2C, address: u8) -> Self {
        Self { i2c, address }
    }

    /// Checks the part, then runs the bring-up. The I²S clocks should be
    /// running already: the codec's clock manager starts from MCLK.
    pub async fn start(
        &mut self,
        delay: &mut impl DelayNs,
    ) -> Result<(), Error<I2C::Error>> {
        let mut found = [0; 2];
        self.i2c
            .write_read(self.address, &[ID_REGISTER], &mut found)
            .await?;
        if found != CHIP_ID {
            return Err(Error::WrongPart { found });
        }
        for step in START {
            self.run(step, delay).await?;
        }
        Ok(())
    }

    async fn run(
        &mut self,
        step: Step,
        delay: &mut impl DelayNs,
    ) -> Result<(), I2C::Error> {
        match step {
            Step::Write { register, value } => self.write(register, value).await,
            Step::Update {
                register,
                keep,
                set,
            } => {
                let value = self.read(register).await?;
                self.write(register, value & keep | set).await
            }
            Step::WaitMs(ms) => {
                delay.delay_ms(ms).await;
                Ok(())
            }
        }
    }

    /// The speaker's volume in percent of the DAC's range, and the mute
    /// bits cleared: esp-bsp's `es8311_voice_volume_set` and `_mute(false)`.
    pub async fn play_at(&mut self, percent: u8) -> Result<(), Error<I2C::Error>> {
        self.write(VOLUME, volume_register(percent)).await?;
        let mute = self.read(DAC_MUTE).await?;
        self.write(DAC_MUTE, mute & !MUTE_BITS).await?;
        Ok(())
    }

    async fn write(&mut self, register: u8, value: u8) -> Result<(), I2C::Error> {
        self.i2c.write(self.address, &[register, value]).await
    }

    async fn read(&mut self, register: u8) -> Result<u8, I2C::Error> {
        let mut value = [0];
        self.i2c
            .write_read(self.address, &[register], &mut value)
            .await?;
        Ok(value[0])
    }
}
// ANCHOR_END: driver

/// esp-bsp's volume curve: 0 % is register value 0, 100 % is 0xFF, linear
/// between.
fn volume_register(percent: u8) -> u8 {
    match percent.min(100) {
        0 => 0,
        percent => u8::try_from(u32::from(percent) * 256 / 100 - 1).unwrap_or(u8::MAX),
    }
}

#[cfg(test)]
mod tests {
    use embassy_futures::block_on;
    use embedded_hal_async::i2c::{
        ErrorKind, ErrorType, NoAcknowledgeSource, Operation,
    };

    use super::*;

    /// A codec as esp32sim models it: a file of 8-bit registers, reset to
    /// zero, with its identity in 0xFD and 0xFE.
    struct Registers([u8; 256]);

    impl Registers {
        fn es8311() -> Self {
            let mut registers = [0; 256];
            registers[0xFD] = 0x83;
            registers[0xFE] = 0x11;
            registers[0x31] = 0x60;
            Self(registers)
        }
    }

    impl ErrorType for Registers {
        type Error = ErrorKind;
    }

    impl I2c for Registers {
        async fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), ErrorKind> {
            if address != ADDRESS {
                return Err(ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address));
            }
            let mut at = 0;
            for operation in operations {
                match operation {
                    Operation::Write(bytes) => {
                        if let Some((register, values)) = bytes.split_first() {
                            at = usize::from(*register);
                            for value in values {
                                self.0[at] = *value;
                                at += 1;
                            }
                        }
                    }
                    Operation::Read(buffer) => {
                        for byte in buffer.iter_mut() {
                            *byte = self.0[at];
                            at += 1;
                        }
                    }
                }
            }
            Ok(())
        }
    }

    struct NoWait;

    impl DelayNs for NoWait {
        async fn delay_ns(&mut self, _ns: u32) {}
    }

    #[test]
    fn the_bring_up_leaves_the_registers_esp_bsp_leaves() {
        let mut codec = Es8311::new(Registers::es8311(), ADDRESS);
        block_on(codec.start(&mut NoWait)).expect("an ES8311");
        block_on(codec.play_at(60)).expect("volume");
        let registers = codec.i2c.0;
        let expected = [
            (0x00, 0x80),
            (0x01, 0x3F),
            (0x02, 0x00),
            (0x03, 0x10),
            (0x06, 0x03),
            (0x08, 0xFF),
            (0x09, 0x0C),
            (0x0D, 0x01),
            (0x13, 0x10),
            (0x31, 0x00),
            (0x32, 152),
        ];
        for (register, value) in expected {
            assert_eq!(registers[register], value, "register {register:#04x}");
        }
    }

    #[test]
    fn another_part_is_refused() {
        let mut registers = Registers::es8311();
        registers.0[0xFD] = 0x00;
        let mut codec = Es8311::new(registers, ADDRESS);
        assert_eq!(
            block_on(codec.start(&mut NoWait)),
            Err(Error::WrongPart {
                found: [0x00, 0x11]
            })
        );
    }

    #[test]
    fn the_volume_follows_esp_bsps_curve() {
        assert_eq!(volume_register(0), 0);
        assert_eq!(volume_register(50), 0x7F);
        assert_eq!(volume_register(100), 0xFF);
        assert_eq!(volume_register(200), 0xFF);
    }
}
