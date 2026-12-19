//! Trial T8's shared pieces: a phase number kept in flash, so a trial can walk
//! through several resets whatever survives them; a counter in RTC fast memory,
//! to see whether it does; and esp-backtrace's two hooks, which note a panic in
//! that memory and reset the chip instead of halting it.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use esp_bootloader_esp_idf::partitions::{
    self, FlashStorage, PARTITION_TABLE_MAX_LEN, PartitionEntry,
};
use esp_println::println;
use portable_atomic::{AtomicU32, Ordering};

/// "T8RT": the counter below holds a value only if the magic word does.
const MAGIC: u32 = 0x5438_5254;

/// A magic word, a boot counter and the number of panics, in RTC fast memory
/// that the start-up code leaves alone except after a power-on.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static RTC: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];

/// Counts this boot in RTC memory and returns (boots, panics): (1, 0) when the
/// memory held nothing of ours.
pub fn count_boot() -> (u32, u32) {
    if RTC[0].load(Ordering::Relaxed) != MAGIC {
        RTC[1].store(0, Ordering::Relaxed);
        RTC[2].store(0, Ordering::Relaxed);
        RTC[0].store(MAGIC, Ordering::Relaxed);
    }
    let boots = RTC[1].fetch_add(1, Ordering::Relaxed) + 1;
    (boots, RTC[2].load(Ordering::Relaxed))
}

/// Where the RTC counter lives, for the log.
pub fn rtc_address() -> usize {
    RTC.as_ptr().addr()
}

/// esp-backtrace calls this before it prints the panic.
#[unsafe(no_mangle)]
pub fn custom_pre_backtrace() {
    RTC[2].fetch_add(1, Ordering::Relaxed);
}

/// esp-backtrace calls this instead of spinning after the backtrace.
#[unsafe(no_mangle)]
pub fn custom_halt() -> ! {
    println!("t8: custom_halt, software reset");
    esp_hal::system::software_reset()
}

/// The trial's phase, in the first word of the `trial` partition: 0xFF..FF on
/// a fresh image.
pub struct Phase {
    flash: FlashStorage<'static>,
    trial: PartitionEntry,
}

impl Phase {
    pub fn new(mut flash: FlashStorage<'static>) -> Self {
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        let trial = partitions::read_partition_table(&mut flash, &mut table)
            .expect("a partition table")
            .iter()
            .find(|e| e.label_as_str() == "trial")
            .expect("a partition named trial");
        Self { flash, trial }
    }

    pub fn get(&mut self) -> u32 {
        let mut word = [0; 4];
        self.region().read(0, &mut word).unwrap();
        u32::from_le_bytes(word)
    }

    /// Programming only clears bits: the sector is erased first.
    pub fn set(&mut self, phase: u32) {
        let mut region = self.region();
        region.erase(0, 4096).unwrap();
        region.write(0, &phase.to_le_bytes()).unwrap();
    }

    fn region(&mut self) -> partitions::FlashRegion<'_, 'static> {
        self.trial.as_flash_region(&mut self.flash).unwrap()
    }

    pub fn flash(&mut self) -> &mut FlashStorage<'static> {
        &mut self.flash
    }
}
