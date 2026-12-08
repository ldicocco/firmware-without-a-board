//! A driver for Texas Instruments' TMP102 thermometer, written from its datasheet
//! (SBOS397, "TMP102 Low-Power Digital Temperature Sensor"). It is generic over
//! `embedded-hal-async`'s `I2c` trait, so it runs on any chip whose HAL implements
//! that trait, on a bus shared with other devices, and against a mock on the host.

// On the host, the tests use the standard library.
#![cfg_attr(not(test), no_std)]

use core::fmt;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::i2c::{self, I2c};

// ANCHOR: address
/// The TMP102's address, chosen by what its ADD0 pin is wired to (the datasheet's
/// "Serial Bus Address"). No other address can be constructed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Address {
    /// ADD0 to ground: 0x48.
    #[default]
    Ground,
    /// ADD0 to the supply, V+: 0x49.
    Supply,
    /// ADD0 to SDA: 0x4A.
    Sda,
    /// ADD0 to SCL: 0x4B.
    Scl,
}

impl From<Address> for u8 {
    fn from(address: Address) -> Self {
        match address {
            Address::Ground => 0x48,
            Address::Supply => 0x49,
            Address::Sda => 0x4a,
            Address::Scl => 0x4b,
        }
    }
}
// ANCHOR_END: address

// ANCHOR: register
/// The four registers the pointer register selects ("Pointer Register").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Register {
    Temperature,
    Configuration,
    LowLimit,
    HighLimit,
}

impl From<Register> for u8 {
    fn from(register: Register) -> Self {
        match register {
            Register::Temperature => 0,
            Register::Configuration => 1,
            Register::LowLimit => 2,
            Register::HighLimit => 3,
        }
    }
}
// ANCHOR_END: register

// ANCHOR: temperature
/// A temperature as the TMP102 measures it: a whole number of sixteenths of a
/// degree Celsius (0.0625 °C), its resolution in both of its formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Temperature(i16);

impl Temperature {
    pub const fn from_sixteenths(sixteenths: i16) -> Self {
        Self(sixteenths)
    }

    pub const fn from_celsius(degrees: i8) -> Self {
        // `i16::from` is not a `const fn`; widening an `i8` loses nothing.
        Self(degrees as i16 * 16)
    }

    pub const fn sixteenths(self) -> i16 {
        self.0
    }

    pub fn celsius(self) -> f32 {
        f32::from(self.0) / 16.0
    }

    /// Decodes a register in the 12-bit format, or in the 13-bit extended format:
    /// a two's-complement number in the top bits, the unused low bits zero.
    fn decode(word: u16, extended: bool) -> Self {
        let shift = if extended { 3 } else { 4 };
        // An arithmetic shift of the signed value keeps the sign.
        Self(word.cast_signed() >> shift)
    }

    /// Decodes the temperature register, whose bit 0 tells its format: 1 for
    /// the extended one (the datasheet's EM bit, repeated there).
    fn from_temperature_register(word: u16) -> Self {
        Self::decode(word, word & 1 == 1)
    }

    /// Encodes a limit in the current format, if the format can hold it: from
    /// -128 to 127.9375 °C in 12 bits, from -256 to 255.9375 °C in 13 bits.
    fn encode(self, extended: bool) -> Option<u16> {
        let (shift, range) = if extended {
            (3, -4096..=4095)
        } else {
            (4, -2048..=2047)
        };
        range
            .contains(&self.0)
            .then(|| (self.0 << shift).cast_unsigned())
    }
}

/// Prints the exact value: a sixteenth is 0.0625, four decimal places.
impl fmt::Display for Temperature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let sixteenths = self.0.unsigned_abs();
        let whole = sixteenths / 16;
        let fraction = sixteenths % 16 * 625;
        write!(f, "{sign}{whole}.{fraction:04} °C")
    }
}
// ANCHOR_END: temperature

// ANCHOR: configuration
/// How often the TMP102 converts in continuous mode (bits CR1 and CR0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversionRate {
    QuarterHertz,
    OneHertz,
    FourHertz,
    EightHertz,
}

/// The two bits of CR1 and CR0.
impl From<ConversionRate> for u16 {
    fn from(rate: ConversionRate) -> Self {
        match rate {
            ConversionRate::QuarterHertz => 0,
            ConversionRate::OneHertz => 1,
            ConversionRate::FourHertz => 2,
            ConversionRate::EightHertz => 3,
        }
    }
}

/// How many conversions in a row must cross a limit before the alert changes
/// (bits F1 and F0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultQueue {
    One,
    Two,
    Four,
    Six,
}

/// The two bits of F1 and F0.
impl From<FaultQueue> for u16 {
    fn from(queue: FaultQueue) -> Self {
        match queue {
            FaultQueue::One => 0,
            FaultQueue::Two => 1,
            FaultQueue::Four => 2,
            FaultQueue::Six => 3,
        }
    }
}

/// The level of the ALERT pin while the alert is active (bit POL).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    ActiveLow,
    ActiveHigh,
}

/// When the alert ends (bit TM): in comparator mode once the temperature falls
/// below the low limit, in interrupt mode when any register is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertMode {
    Comparator,
    Interrupt,
}

/// The configuration register ("Configuration Register"), field by field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configuration {
    /// OS: written as `true` in shutdown, starts one conversion; reads `true`
    /// once that conversion is done.
    pub one_shot: bool,
    pub fault_queue: FaultQueue,
    pub polarity: Polarity,
    pub alert_mode: AlertMode,
    /// SD: no conversions until a one-shot asks for one.
    pub shutdown: bool,
    pub conversion_rate: ConversionRate,
    /// Whether the alert is active, from the read-only bit AL, which reads the
    /// inverse of POL while it is.
    pub alert: bool,
    /// EM: 13-bit readings and limits, for temperatures from 128 °C up to the
    /// part's 150 °C.
    pub extended: bool,
}

/// The configuration after power-up: continuous conversions at 4 Hz, 12 bits,
/// comparator mode, an active-low alert, and no alert.
pub const POWER_UP: u16 = 0x60a0;

impl Default for Configuration {
    fn default() -> Self {
        Self::from(POWER_UP)
    }
}

/// Every bit pattern is a valid configuration, so the conversion cannot fail.
impl From<u16> for Configuration {
    fn from(word: u16) -> Self {
        let bit = |n: u32| word & (1 << n) != 0;
        let pair = |n: u32| (word >> n) & 0b11;
        Self {
            one_shot: bit(15),
            fault_queue: match pair(11) {
                0 => FaultQueue::One,
                1 => FaultQueue::Two,
                2 => FaultQueue::Four,
                _ => FaultQueue::Six,
            },
            polarity: if bit(10) {
                Polarity::ActiveHigh
            } else {
                Polarity::ActiveLow
            },
            alert_mode: if bit(9) {
                AlertMode::Interrupt
            } else {
                AlertMode::Comparator
            },
            shutdown: bit(8),
            conversion_rate: match pair(6) {
                0 => ConversionRate::QuarterHertz,
                1 => ConversionRate::OneHertz,
                2 => ConversionRate::FourHertz,
                _ => ConversionRate::EightHertz,
            },
            alert: bit(5) == bit(10),
            extended: bit(4),
        }
    }
}

impl From<Configuration> for u16 {
    fn from(config: Configuration) -> Self {
        let active_high = config.polarity == Polarity::ActiveHigh;
        u16::from(config.one_shot) << 15
            // R1 and R0, read-only: the resolution is always 12 bits.
            | 0b11 << 13
            | u16::from(config.fault_queue) << 11
            | u16::from(active_high) << 10
            | u16::from(config.alert_mode == AlertMode::Interrupt) << 9
            | u16::from(config.shutdown) << 8
            | u16::from(config.conversion_rate) << 6
            // AL, read-only: written as it would read.
            | u16::from(config.alert == active_high) << 5
            | u16::from(config.extended) << 4
    }
}
// ANCHOR_END: configuration

// ANCHOR: error
/// What can go wrong: the bus, or a request the TMP102 cannot carry out. `E` is
/// the bus's own error type.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// The bus failed: no device answered, the bus was lost, and so on.
    Bus(E),
    /// A limit outside the range of the current format.
    OutOfRange(Temperature),
    /// A one-shot conversion that was not done in the time the datasheet gives.
    Timeout,
}

impl<E: i2c::Error> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // `kind()` is the bus error in embedded-hal's terms, the same on
            // every chip.
            Self::Bus(error) => write!(f, "I²C bus: {}", error.kind()),
            Self::OutOfRange(limit) => {
                write!(f, "{limit} is outside the range of the TMP102's limits")
            }
            Self::Timeout => f.write_str("the one-shot conversion did not finish"),
        }
    }
}

impl<E: i2c::Error> core::error::Error for Error<E> {}

/// Lets `?` turn the bus's error into the driver's.
impl<E> From<E> for Error<E> {
    fn from(error: E) -> Self {
        Self::Bus(error)
    }
}
// ANCHOR_END: error

/// The longest a conversion takes, from the datasheet's electrical
/// characteristics (26 ms is typical).
const CONVERSION_MS: u32 = 35;

// ANCHOR: driver
/// A TMP102 on an I²C bus. `I2C` is anything that implements the async `I2c`
/// trait: a chip's I²C driver, a device on a shared bus, a mock.
pub struct Tmp102<I2C> {
    i2c: I2C,
    address: u8,
    /// The format of the limits, as the driver last wrote or read it.
    extended: bool,
}

impl<I2C: I2c> Tmp102<I2C> {
    /// A driver for the TMP102 at `address`. Nothing is sent on the bus yet.
    pub fn new(i2c: I2C, address: Address) -> Self {
        Self {
            i2c,
            address: address.into(),
            extended: false,
        }
    }

    /// Ends the driver and gives the bus back.
    pub fn release(self) -> I2C {
        self.i2c
    }

    /// Selects `register` with the pointer and reads its two bytes, without
    /// releasing the bus between the two (a repeated start).
    async fn read(&mut self, register: Register) -> Result<u16, Error<I2C::Error>> {
        let mut bytes = [0; 2];
        self.i2c
            .write_read(self.address, &[register.into()], &mut bytes)
            .await?;
        Ok(u16::from_be_bytes(bytes))
    }

    /// Selects `register` and writes `value` to it, most significant byte first.
    async fn write(
        &mut self,
        register: Register,
        value: u16,
    ) -> Result<(), Error<I2C::Error>> {
        let [msb, lsb] = value.to_be_bytes();
        self.i2c
            .write(self.address, &[register.into(), msb, lsb])
            .await?;
        Ok(())
    }
    // ANCHOR_END: driver

    // ANCHOR: api
    /// The last temperature the TMP102 converted.
    pub async fn temperature(&mut self) -> Result<Temperature, Error<I2C::Error>> {
        let word = self.read(Register::Temperature).await?;
        Ok(Temperature::from_temperature_register(word))
    }

    pub async fn configuration(&mut self) -> Result<Configuration, Error<I2C::Error>> {
        let config = Configuration::from(self.read(Register::Configuration).await?);
        self.extended = config.extended;
        Ok(config)
    }

    pub async fn set_configuration(
        &mut self,
        config: Configuration,
    ) -> Result<(), Error<I2C::Error>> {
        self.write(Register::Configuration, config.into()).await?;
        self.extended = config.extended;
        Ok(())
    }

    /// The low and the high limit of the alert.
    pub async fn limits(
        &mut self,
    ) -> Result<(Temperature, Temperature), Error<I2C::Error>> {
        let low = self.read(Register::LowLimit).await?;
        let high = self.read(Register::HighLimit).await?;
        Ok((
            Temperature::decode(low, self.extended),
            Temperature::decode(high, self.extended),
        ))
    }

    /// Sets the limits: the alert starts at `high` and, in comparator mode, ends
    /// below `low`.
    pub async fn set_limits(
        &mut self,
        low: Temperature,
        high: Temperature,
    ) -> Result<(), Error<I2C::Error>> {
        let encode = |limit: Temperature| {
            limit.encode(self.extended).ok_or(Error::OutOfRange(limit))
        };
        let (low, high) = (encode(low)?, encode(high)?);
        self.write(Register::LowLimit, low).await?;
        self.write(Register::HighLimit, high).await
    }

    /// Shuts the TMP102 down, converts once, and returns that temperature: the
    /// way to read it rarely and spend almost nothing in between. `delay` waits
    /// the conversion out; the bus is free while it does.
    pub async fn one_shot<D: DelayNs>(
        &mut self,
        delay: &mut D,
    ) -> Result<Temperature, Error<I2C::Error>> {
        let mut config = self.configuration().await?;
        // OS starts a conversion only in shutdown, so shut down first.
        config.shutdown = true;
        config.one_shot = false;
        self.set_configuration(config).await?;
        config.one_shot = true;
        self.set_configuration(config).await?;
        delay.delay_ms(CONVERSION_MS).await;
        if self.configuration().await?.one_shot {
            self.temperature().await
        } else {
            Err(Error::Timeout)
        }
    }
    // ANCHOR_END: api
}

// ANCHOR: tests
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_datasheet_examples() {
        // 12 bits: 25 °C, the smallest step, and below zero.
        assert_eq!(
            Temperature::from_temperature_register(0x1900).sixteenths(),
            400
        );
        assert_eq!(
            Temperature::from_temperature_register(0x0010).sixteenths(),
            1
        );
        assert_eq!(
            Temperature::from_temperature_register(0xe700).sixteenths(),
            -400
        );
        // 13 bits, flagged by bit 0: 150 °C does not fit 12 bits.
        assert_eq!(
            Temperature::from_temperature_register(0x4b01).sixteenths(),
            2400
        );
    }

    #[test]
    fn prints_exact_values() {
        let print =
            |sixteenths| format!("{}", Temperature::from_sixteenths(sixteenths));
        assert_eq!(print(400), "25.0000 °C");
        assert_eq!(print(-1), "-0.0625 °C");
        assert_eq!(print(-440), "-27.5000 °C");
    }

    #[test]
    fn limits_fit_their_format() {
        let hot = Temperature::from_sixteenths(200 * 16);
        assert_eq!(hot.encode(false), None);
        assert_eq!(hot.encode(true), Some(0x6400));
        assert_eq!(Temperature::from_celsius(-128).encode(false), Some(0x8000));
        assert_eq!(Temperature::from_celsius(80).encode(false), Some(0x5000));
    }

    #[test]
    fn power_up_configuration() {
        let config = Configuration::default();
        assert_eq!(config.conversion_rate, ConversionRate::FourHertz);
        assert_eq!(config.polarity, Polarity::ActiveLow);
        assert!(!config.alert && !config.shutdown && !config.extended);
        assert_eq!(u16::from(config), POWER_UP);
    }

    #[test]
    fn configuration_round_trips() {
        let config = Configuration {
            one_shot: true,
            fault_queue: FaultQueue::Four,
            polarity: Polarity::ActiveHigh,
            alert_mode: AlertMode::Interrupt,
            shutdown: true,
            conversion_rate: ConversionRate::OneHertz,
            alert: true,
            extended: true,
        };
        assert_eq!(Configuration::from(u16::from(config)), config);
    }
}
// ANCHOR_END: tests
