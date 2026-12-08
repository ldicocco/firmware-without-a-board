//! The MPU-6500's accelerometer, enough of it to tell whether the bench is
//! level: check the part, wake it, keep its ±2 g range, read the three axes.
//! Register map and reset values from InvenSense's register map for the
//! MPU-6500 (RM-MPU-6500A-00, revision 2.1).

use core::fmt;

use embedded_hal_async::i2c::{self, I2c};

/// WHO_AM_I's value on an MPU-6500.
const MPU6500: u8 = 0x70;
const WHO_AM_I: u8 = 0x75;
/// PWR_MGMT_1: 0x01 picks the best clock and clears SLEEP.
const POWER: u8 = 0x6B;
const AWAKE: u8 = 0x01;
/// ACCEL_CONFIG: full scale in bits 3 and 4, zero for ±2 g.
const ACCEL_CONFIG: u8 = 0x1C;
/// ACCEL_XOUT_H: six bytes, x, y and z, each high byte first.
const ACCEL: u8 = 0x3B;

/// What can go wrong with the sensor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    Bus(E),
    /// Something answered, but WHO_AM_I names another part.
    WrongPart {
        found: u8,
    },
}

impl<E: i2c::Error> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(error) => write!(f, "I²C bus: {}", error.kind()),
            Self::WrongPart { found } => {
                write!(f, "another part (WHO_AM_I {found:#04x})")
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
/// An MPU-6500 on an I²C bus, awake, at ±2 g: 16,384 counts a g.
pub struct Mpu6500<I2C> {
    i2c: I2C,
    address: u8,
}

impl<I2C: I2c> Mpu6500<I2C> {
    /// Checks the part and wakes it.
    pub async fn new(mut i2c: I2C, address: u8) -> Result<Self, Error<I2C::Error>> {
        let mut found = [0];
        i2c.write_read(address, &[WHO_AM_I], &mut found).await?;
        match found {
            [MPU6500] => {}
            [found] => return Err(Error::WrongPart { found }),
        }
        i2c.write(address, &[POWER, AWAKE]).await?;
        i2c.write(address, &[ACCEL_CONFIG, 0]).await?;
        Ok(Self { i2c, address })
    }

    /// The acceleration, x, y and z, in counts.
    pub async fn acceleration(&mut self) -> Result<[i16; 3], I2C::Error> {
        let mut bytes = [0; 6];
        self.i2c
            .write_read(self.address, &[ACCEL], &mut bytes)
            .await?;
        let (axes, _) = bytes.as_chunks::<2>();
        Ok([0, 1, 2].map(|axis| i16::from_be_bytes(axes[axis])))
    }
}
// ANCHOR_END: driver

#[cfg(test)]
mod tests {
    use embassy_futures::block_on;
    use embedded_hal_async::i2c::{ErrorKind, ErrorType, Operation};

    use super::*;

    /// The part as its register map has it after reset, lying flat: z reads
    /// one g once it is awake.
    struct Flat {
        registers: [u8; 128],
    }

    impl Flat {
        fn new(id: u8) -> Self {
            let mut registers = [0; 128];
            registers[usize::from(WHO_AM_I)] = id;
            registers[usize::from(POWER)] = 0x01;
            registers[0x3F..0x41].copy_from_slice(&16_384_i16.to_be_bytes());
            Self { registers }
        }
    }

    impl ErrorType for Flat {
        type Error = ErrorKind;
    }

    impl I2c for Flat {
        async fn transaction(
            &mut self,
            _address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), ErrorKind> {
            let mut at = 0;
            for operation in operations {
                match operation {
                    Operation::Write(bytes) => {
                        if let Some((register, values)) = bytes.split_first() {
                            at = usize::from(*register);
                            for value in values {
                                self.registers[at] = *value;
                                at += 1;
                            }
                        }
                    }
                    Operation::Read(buffer) => {
                        for byte in buffer.iter_mut() {
                            *byte = self.registers[at];
                            at += 1;
                        }
                    }
                }
            }
            Ok(())
        }
    }

    #[test]
    fn a_flat_sensor_reads_one_g_on_z() {
        let mut mpu = block_on(Mpu6500::new(Flat::new(MPU6500), 0x69)).expect("found");
        assert_eq!(block_on(mpu.acceleration()), Ok([0, 0, 16_384]));
        assert_eq!(mpu.i2c.registers[usize::from(POWER)], AWAKE);
    }

    #[test]
    fn another_part_is_refused() {
        let found = block_on(Mpu6500::new(Flat::new(0x19), 0x69)).err();
        assert_eq!(found, Some(Error::WrongPart { found: 0x19 }));
    }
}
