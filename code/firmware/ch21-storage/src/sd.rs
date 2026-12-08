//! An SD card on the S3: esp-hal's SDMMC host, the `sdio` crate's card on top
//! of it, and embedded-sdmmc's FAT file system on top of that.
//!
//! The `sdio` crate's card is async, and embedded-sdmmc's `BlockDevice` trait
//! is blocking. [`Card`] joins them: each block it is asked for, it reads or
//! writes by polling the async transfer to its end. The executor waits
//! meanwhile, so a program writes in bursts, and one that writes a lot keeps
//! the card in a task of its own.

use core::cell::RefCell;

use aligned::{A4, Aligned};
use embassy_futures::block_on;
use embedded_sdmmc::{Block, BlockCount, BlockDevice, BlockIdx, TimeSource, Timestamp};
use sdio::MmcError;

// ANCHOR: card
/// embedded-sdmmc's blocking block device over an async card of 512-byte
/// blocks, such as `sdio::BlockDevice<sdio::sd::Card, ...>`.
pub struct Card<D>(RefCell<D>);

impl<D> Card<D> {
    pub fn new(card: D) -> Self {
        Self(RefCell::new(card))
    }
}

impl<D> BlockDevice for Card<D>
where
    D: block_device_driver::BlockDevice<512, Align = A4, Error = MmcError>,
{
    type Error = MmcError;

    fn read(&self, blocks: &mut [Block], start: BlockIdx) -> Result<(), MmcError> {
        let mut card = self.0.borrow_mut();
        for (address, block) in (start.0..).zip(blocks) {
            let mut aligned = [Aligned([0; 512])];
            block_on(card.read(address, &mut aligned))?;
            block.contents = *aligned[0];
        }
        Ok(())
    }

    fn write(&self, blocks: &[Block], start: BlockIdx) -> Result<(), MmcError> {
        let mut card = self.0.borrow_mut();
        for (address, block) in (start.0..).zip(blocks) {
            block_on(card.write(address, &[Aligned(block.contents)]))?;
        }
        Ok(())
    }

    fn num_blocks(&self) -> Result<BlockCount, MmcError> {
        let bytes = block_on(self.0.borrow_mut().size())?;
        Ok(BlockCount(u32::try_from(bytes / 512).unwrap_or(u32::MAX)))
    }
}
// ANCHOR_END: card

// ANCHOR: clock
/// The time a file is stamped with. The Lab Monitor would ask Chapter 18's
/// wall clock; this program has no network, so its files carry the date the
/// chapter was written.
pub struct FixedClock;

impl TimeSource for FixedClock {
    fn get_timestamp(&self) -> Timestamp {
        Timestamp {
            year_since_1970: 56,
            zero_indexed_month: 11,
            zero_indexed_day: 7,
            hours: 12,
            minutes: 0,
            seconds: 0,
        }
    }
}
// ANCHOR_END: clock
