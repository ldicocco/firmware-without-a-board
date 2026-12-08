//! What a chip keeps without power (Chapter 21): its flash, which a test takes
//! from one run and boots the next from, and an SD card the test can read.

use std::cell::{Ref, RefCell};
use std::fmt;
use std::io;
use std::rc::Rc;

use esp_periph::sdmmc::SdStore;

// ANCHOR: flash
/// The flash chip's contents when the power went off: the boot loader, the
/// partition table, the application, and whatever the firmware wrote. A test
/// gets one from [`Sim::power_off`](crate::Sim::power_off) and boots from it again
/// with [`SimBuilder::flash`](crate::SimBuilder::flash).
#[derive(Clone, PartialEq, Eq)]
pub struct FlashImage(Vec<u8>);

impl FlashImage {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// The bytes, address 0 first.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The bytes of `range`, such as a partition's (Chapter 21's are in
    /// `ch21-storage/partitions.csv`); `None` past the end of the flash.
    pub fn get(&self, range: std::ops::Range<usize>) -> Option<&[u8]> {
        self.0.get(range)
    }
}

impl fmt::Debug for FlashImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FlashImage({} KiB)", self.0.len() / 1024)
    }
}
// ANCHOR_END: flash

// ANCHOR: card
/// An SD card that the emulated S3 and the test share: the firmware reads and
/// writes its blocks through the SDMMC host, and the test looks at the image
/// after a run (with Chapter 21's `lab-card`, for example).
///
/// ```no_run
/// use sim_harness::SdCard;
///
/// # fn blank() -> Vec<u8> { Vec::new() }
/// let card = SdCard::new(blank());
/// // ... boot with `.sd_card(&card)`, run ...
/// let image = card.image();
/// ```
///
/// Do not hold [`SdCard::image`]'s borrow while the chip runs.
#[derive(Clone)]
pub struct SdCard(Rc<RefCell<Vec<u8>>>);

impl SdCard {
    /// A card holding `image`, block 0 first. esp32sim rounds the card's size
    /// down to a multiple of 512 KiB, as SD's size register counts it.
    pub fn new(image: Vec<u8>) -> Self {
        Self(Rc::new(RefCell::new(image)))
    }

    /// The card's bytes as the firmware left them.
    pub fn image(&self) -> Ref<'_, [u8]> {
        Ref::map(self.0.borrow(), Vec::as_slice)
    }

    /// The same card, as the SD slot holds it.
    pub(crate) fn in_slot(&self) -> Box<dyn SdStore> {
        Box::new(InSlot(Rc::clone(&self.0)))
    }
}

impl fmt::Debug for SdCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SdCard({} MiB)", self.0.borrow().len() >> 20)
    }
}

/// The slot's handle to a shared card.
struct InSlot(Rc<RefCell<Vec<u8>>>);

impl InSlot {
    /// Where block `lba` starts, if the image has it.
    fn at(&self, lba: u64) -> io::Result<std::ops::Range<usize>> {
        let start = usize::try_from(lba)
            .ok()
            .and_then(|lba| lba.checked_mul(512))
            .filter(|start| start + 512 <= self.0.borrow().len())
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        Ok(start..start + 512)
    }
}

impl SdStore for InSlot {
    fn len(&self) -> u64 {
        u64::try_from(self.0.borrow().len()).unwrap_or(u64::MAX)
    }

    fn read(&mut self, lba: u64, buf: &mut [u8; 512]) -> io::Result<()> {
        let at = self.at(lba)?;
        buf.copy_from_slice(&self.0.borrow()[at]);
        Ok(())
    }

    fn write(&mut self, lba: u64, data: &[u8; 512]) -> io::Result<()> {
        let at = self.at(lba)?;
        self.0.borrow_mut()[at].copy_from_slice(data);
        Ok(())
    }
}
// ANCHOR_END: card
