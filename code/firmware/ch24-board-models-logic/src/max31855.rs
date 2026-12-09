//! The MAX31855: a converter for a K-type thermocouple, read on SPI.
//!
//! The part converts on its own, about ten times a second, and keeps the last
//! conversion in a 32-bit frame. Reading it is one transaction with no command:
//! pull chip select low, clock 32 bits in from MISO, release chip select. The
//! frame holds the probe's temperature (the thermocouple's tip), the cold
//! junction's (the part itself, where the thermocouple's wires end), and three
//! fault bits. Two bits are always 0, which tells a frame from a line that no
//! converter drives.
//!
//! The same frame format serves the board model in `code/host/lab-board`,
//! through [`Reading::frame`]; the datasheet's own examples, in the tests,
//! keep both sides honest.

use core::fmt;

pub use ch06_sensor_pipeline_logic::Temperature;
use embedded_hal_async::spi::{self, SpiDevice};

// ANCHOR: frame
/// D31..D18: the probe's temperature, 14 bits, two's complement, in quarters
/// of a degree.
const PROBE_SHIFT: u32 = 18;
const PROBE_MIN: i32 = -(1 << 13);
const PROBE_MAX: i32 = (1 << 13) - 1;
/// D15..D4: the cold junction's temperature, 12 bits, two's complement, in
/// sixteenths of a degree.
const JUNCTION_SHIFT: u32 = 4;
const JUNCTION_MIN: i32 = -(1 << 11);
const JUNCTION_MAX: i32 = (1 << 11) - 1;
/// D16: one of the faults below is present.
const FAULT: u32 = 1 << 16;
/// D17 and D3 are always 0. All ones, the level of a MISO line that nothing
/// drives against its pull-up, has both set.
const RESERVED: u32 = 1 << 17 | 1 << 3;

/// What the converter found wrong with the thermocouple: D0, D1 and D2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// OC: no thermocouple, or a broken one.
    Open,
    /// SCG: a thermocouple wire touches ground.
    ShortToGround,
    /// SCV: a thermocouple wire touches the supply.
    ShortToSupply,
}

impl Fault {
    const ALL: [Self; 3] = [Self::Open, Self::ShortToGround, Self::ShortToSupply];

    const fn bit(self) -> u32 {
        match self {
            Self::Open => 1 << 0,
            Self::ShortToGround => 1 << 1,
            Self::ShortToSupply => 1 << 2,
        }
    }
}
// ANCHOR_END: frame

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Open => "the thermocouple is open: unplugged or broken",
            Self::ShortToGround => "the thermocouple is shorted to ground",
            Self::ShortToSupply => "the thermocouple is shorted to the supply",
        })
    }
}

// ANCHOR: reading
/// One conversion: the probe's temperature and the cold junction's, at the
/// converter's own resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// Quarters of a degree.
    probe: i32,
    /// Sixteenths of a degree.
    junction: i32,
}

impl Reading {
    /// The reading the converter would send for these temperatures: each to
    /// the nearest step, and held to what its field can hold.
    pub fn nearest(probe: Temperature, junction: Temperature) -> Self {
        // A quarter is 25 hundredths; a sixteenth is 6.25, so 25 of 4 hundredths.
        Self {
            probe: nearest(probe.centi(), 25).clamp(PROBE_MIN, PROBE_MAX),
            junction: nearest(junction.centi().saturating_mul(4), 25)
                .clamp(JUNCTION_MIN, JUNCTION_MAX),
        }
    }

    /// The tip's temperature.
    pub fn probe(self) -> Temperature {
        Temperature::from_centi(self.probe * 25)
    }

    /// The cold junction's temperature, to the hundredth (truncated: the
    /// converter's sixteenths are finer).
    pub fn junction(self) -> Temperature {
        Temperature::from_centi(self.junction * 625 / 100)
    }
}
// ANCHOR_END: reading

/// `n / step`, to the nearest whole number, halves up.
fn nearest(n: i32, step: i32) -> i32 {
    n.saturating_mul(2)
        .saturating_add(step)
        .div_euclid(2 * step)
}

impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "probe {}, cold junction {}",
            self.probe(),
            self.junction()
        )
    }
}

// ANCHOR: decode
/// Why a frame holds no temperature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoReading {
    /// Not a frame a MAX31855 sends: a reserved bit is set, or the fault bit
    /// names no fault. Most likely nothing drove the line.
    NoConverter,
    /// The converter answered, and found the thermocouple faulty.
    Fault(Fault),
}

impl TryFrom<[u8; 4]> for Reading {
    type Error = NoReading;

    fn try_from(frame: [u8; 4]) -> Result<Self, NoReading> {
        let bits = u32::from_be_bytes(frame);
        if bits & RESERVED != 0 {
            return Err(NoReading::NoConverter);
        }
        if bits & FAULT != 0 {
            // The first fault the frame names.
            return Err(Fault::ALL
                .into_iter()
                .find(|fault| bits & fault.bit() != 0)
                .map_or(NoReading::NoConverter, NoReading::Fault));
        }
        // Each field is the top of a 16-bit word: shifting the word as an
        // `i16` keeps its sign.
        let [d31, d23, d15, d7] = frame;
        Ok(Self {
            probe: i32::from(i16::from_be_bytes([d31, d23]) >> 2),
            junction: i32::from(i16::from_be_bytes([d15, d7]) >> 4),
        })
    }
}
// ANCHOR_END: decode

// ANCHOR: encode
impl Reading {
    /// The frame a converter sends for this reading, with `fault` if the
    /// thermocouple has one: for a board model that plays the part.
    pub fn frame(self, fault: Option<Fault>) -> [u8; 4] {
        let probe = (self.probe.cast_unsigned() & 0x3fff) << PROBE_SHIFT;
        let junction = (self.junction.cast_unsigned() & 0x0fff) << JUNCTION_SHIFT;
        let fault = fault.map_or(0, |fault| FAULT | fault.bit());
        (probe | junction | fault).to_be_bytes()
    }
}
// ANCHOR_END: encode

impl fmt::Display for NoReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoConverter => f.write_str("no converter answers"),
            Self::Fault(fault) => fault.fmt(f),
        }
    }
}

impl core::error::Error for NoReading {}

/// What can go wrong reading the converter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// The SPI bus failed.
    Bus(E),
    /// The frame came, but it holds no temperature.
    NoReading(NoReading),
}

impl<E: spi::Error> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(error) => write!(f, "SPI bus: {:?}", error.kind()),
            Self::NoReading(why) => why.fmt(f),
        }
    }
}

impl<E: spi::Error> core::error::Error for Error<E> {}

impl<E> From<NoReading> for Error<E> {
    fn from(why: NoReading) -> Self {
        Self::NoReading(why)
    }
}

// ANCHOR: driver
/// The MAX31855 on its own chip select: any `SpiDevice`, which owns the select
/// line and wraps each read in a transaction.
pub struct Max31855<SPI> {
    spi: SPI,
}

impl<SPI: SpiDevice> Max31855<SPI> {
    pub fn new(spi: SPI) -> Self {
        Self { spi }
    }

    /// The last conversion: one 32-bit read, no command.
    pub async fn read(&mut self) -> Result<Reading, Error<SPI::Error>> {
        let mut frame = [0; 4];
        self.spi.read(&mut frame).await.map_err(Error::Bus)?;
        Ok(Reading::try_from(frame)?)
    }

    /// The device back, for a test to check what the driver did.
    pub fn release(self) -> SPI {
        self.spi
    }
}
// ANCHOR_END: driver
