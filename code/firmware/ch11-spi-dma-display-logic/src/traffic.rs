//! An SPI device that counts what passes through it.

use core::cell::Cell;
use core::fmt;
use core::ops::{Add, AddAssign, Sub};
use embedded_hal::spi::{ErrorType, Operation, SpiDevice};

// ANCHOR: traffic
/// How much went over a bus: transactions (one chip-select low each) and bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traffic {
    pub transactions: u32,
    pub bytes: u32,
}

impl Traffic {
    /// One transaction of `bytes` bytes.
    pub fn transaction(bytes: usize) -> Self {
        Self {
            transactions: 1,
            bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
        }
    }
}

impl Add for Traffic {
    type Output = Traffic;

    fn add(self, more: Traffic) -> Traffic {
        Traffic {
            transactions: self.transactions.wrapping_add(more.transactions),
            bytes: self.bytes.wrapping_add(more.bytes),
        }
    }
}

impl AddAssign for Traffic {
    fn add_assign(&mut self, more: Traffic) {
        *self = *self + more;
    }
}

impl Sub for Traffic {
    type Output = Traffic;

    /// The traffic between two counts, the earlier one subtracted.
    fn sub(self, earlier: Traffic) -> Traffic {
        Traffic {
            transactions: self.transactions.wrapping_sub(earlier.transactions),
            bytes: self.bytes.wrapping_sub(earlier.bytes),
        }
    }
}

impl fmt::Display for Traffic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} transactions, {} bytes",
            self.transactions, self.bytes
        )
    }
}

/// The running count a `CountingDevice` adds to. It stays with the caller while the
/// device itself goes into a driver, so the program can read it at any time.
#[derive(Debug, Default)]
pub struct BusCounter(Cell<Traffic>);

impl BusCounter {
    pub const fn new() -> Self {
        Self(Cell::new(Traffic {
            transactions: 0,
            bytes: 0,
        }))
    }

    /// Everything counted so far.
    pub fn traffic(&self) -> Traffic {
        self.0.get()
    }

    /// Adds `more` to the count.
    fn count(&self, more: Traffic) {
        self.0.set(self.0.get() + more);
    }
}

/// An `SpiDevice` that passes every transaction on to `device` and counts it.
pub struct CountingDevice<'a, D> {
    device: D,
    counter: &'a BusCounter,
}

impl<'a, D: SpiDevice> CountingDevice<'a, D> {
    pub fn new(device: D, counter: &'a BusCounter) -> Self {
        Self { device, counter }
    }
}

impl<D: SpiDevice> ErrorType for CountingDevice<'_, D> {
    type Error = D::Error;
}

impl<D: SpiDevice> SpiDevice for CountingDevice<'_, D> {
    fn transaction(
        &mut self,
        operations: &mut [Operation<'_, u8>],
    ) -> Result<(), D::Error> {
        let bytes: usize = operations
            .iter()
            .map(|operation| match operation {
                Operation::Read(words) => words.len(),
                Operation::Write(words) => words.len(),
                Operation::Transfer(read, write) => read.len().max(write.len()),
                Operation::TransferInPlace(words) => words.len(),
                Operation::DelayNs(_) => 0,
            })
            .sum();
        self.counter.count(Traffic::transaction(bytes));
        self.device.transaction(operations)
    }
}
// ANCHOR_END: traffic

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal_mock::eh1::spi::{Mock, Transaction};

    #[test]
    fn every_transaction_and_byte_is_counted() {
        let expectations = [
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x2c]),
            Transaction::transaction_end(),
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0xf8, 0x00, 0x07, 0xe0]),
            Transaction::transaction_end(),
        ];
        let mut mock = Mock::new(&expectations);
        let counter = BusCounter::new();
        let mut device = CountingDevice::new(&mut mock, &counter);
        device.write(&[0x2c]).expect("expected");
        let after_command = counter.traffic();
        device.write(&[0xf8, 0x00, 0x07, 0xe0]).expect("expected");

        assert_eq!(
            after_command,
            Traffic {
                transactions: 1,
                bytes: 1
            }
        );
        let pixels = counter.traffic() - after_command;
        assert_eq!(pixels.bytes, 4);
        assert_eq!(counter.traffic().to_string(), "2 transactions, 5 bytes");
        mock.done();
    }
}
