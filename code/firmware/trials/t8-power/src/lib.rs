//! Trial T8's shared pieces: a phase number kept in flash, so a trial can walk
//! through several resets whatever survives them; a counter in RTC fast memory,
//! to see whether it does; and esp-backtrace's two hooks, which note a panic in
//! that memory and reset the chip instead of halting it.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use esp_bootloader_esp_idf::partitions::{self, PARTITION_TABLE_MAX_LEN};
use esp_println::println;
use esp_storage::FlashStorage;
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
    RTC.as_ptr() as usize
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
    at: u32,
}

impl Phase {
    pub fn new(flash: FlashStorage<'static>) -> Self {
        let mut flash = flash;
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        let at = partitions::read_partition_table(&mut flash, &mut table)
            .ok()
            .and_then(|table| table.iter().find(|e| e.label_as_str() == "trial"))
            .map(|entry| entry.offset())
            .unwrap_or(0x31_0000);
        Self { flash, at }
    }

    pub fn get(&mut self) -> u32 {
        let mut word = [0; 4];
        self.flash.read(self.at, &mut word).unwrap();
        u32::from_le_bytes(word)
    }

    pub fn set(&mut self, phase: u32) {
        self.flash.write(self.at, &phase.to_le_bytes()).unwrap();
    }

    pub fn flash(&mut self) -> &mut FlashStorage<'static> {
        &mut self.flash
    }
}
