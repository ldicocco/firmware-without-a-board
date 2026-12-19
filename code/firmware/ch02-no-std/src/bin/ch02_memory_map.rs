// harness: emulate exit-on="ch02_memory_map: done" max-seconds=5
//! Chapter 2: where the linker and the start-up code put a program's code, its
//! constants, its statics and its stack, on the chip it runs on.
//!
//! From the repository's root: `tools/fw.py s3 run -p ch02-no-std --bin
//! ch02_memory_map` (or `s31` for the ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::fmt;
use core::hint::black_box;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: statics
/// A calibration table that never changes: an immutable `static` without interior
/// mutability, so it can stay in flash (`.rodata`).
static CALIBRATION: [u16; 4] = [1000, 1012, 1025, 1037];

/// A setting that starts at a value other than zero: `.data`. The image carries the
/// initial value, and it must be in RAM before `main` runs.
static SAMPLE_PERIOD_MS: AtomicU32 = AtomicU32::new(250);

/// A counter that starts at zero: `.bss`. The image carries nothing for it; the
/// start-up code fills the whole section with zeros.
static SAMPLES_TAKEN: AtomicU32 = AtomicU32::new(0);
// ANCHOR_END: statics

// ANCHOR: linker_symbols
// Symbols that esp-hal's linker script defines at the edges of sections. They are
// addresses with nothing behind them: the program takes their addresses and never
// reads them.
unsafe extern "C" {
    static _data_start: u8;
    static _bss_start: u8;
    static _bss_end: u8;
    static _stack_end: u8;
    static _stack_start: u8;
}
// ANCHOR_END: linker_symbols

// ANCHOR: functions
/// Ordinary code: the linker puts it in `.text`, which stays in flash.
#[inline(never)]
fn average(values: &[u16]) -> u32 {
    let sum: u32 = values.iter().copied().map(u32::from).sum();
    sum / u32::try_from(values.len()).expect("a short table")
}

/// Code that must run from RAM (Chapter 8 says when): `#[ram]` puts it in `.rwtext`,
/// which the bootloader copies into internal SRAM.
#[esp_hal::ram]
fn scale(raw: u32, factor: u16) -> u32 {
    raw * u32::from(factor) / 1000
}

/// The address of a local variable one call deeper than `main`.
#[inline(never)]
fn local_address_one_call_deeper() -> usize {
    let local = black_box(0_u32);
    ptr::from_ref(black_box(&local)).addr()
}
// ANCHOR_END: functions

/// The region of the chip's address map that `address` falls in.
fn region_of(address: usize) -> chip::Region {
    chip::REGIONS
        .iter()
        .find(|(range, _)| range.contains(&address))
        .map_or(chip::Region::Unknown, |&(_, region)| region)
}

/// One line of the map: what it is, where it is, and which region that is.
struct Placement {
    what: &'static str,
    address: usize,
}

impl fmt::Display for Placement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:<26} {:#010x}  {}",
            self.what,
            self.address,
            region_of(self.address)
        )
    }
}

// ANCHOR: main
#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    println!("ch02_memory_map on the {}", esp_hal::chip!());

    // ANCHOR: map
    let local = black_box(0_u32);
    let map = [
        Placement {
            what: "ESP_APP_DESC",
            address: ptr::from_ref(&ESP_APP_DESC).addr(),
        },
        Placement {
            what: "CALIBRATION",
            address: CALIBRATION.as_ptr().addr(),
        },
        Placement {
            what: "a string literal",
            address: "Lab Monitor".as_ptr().addr(),
        },
        Placement {
            what: "SAMPLE_PERIOD_MS",
            address: ptr::from_ref(&SAMPLE_PERIOD_MS).addr(),
        },
        Placement {
            what: "SAMPLES_TAKEN",
            address: ptr::from_ref(&SAMPLES_TAKEN).addr(),
        },
        Placement {
            what: "fn average",
            address: (average as *const ()).addr(),
        },
        Placement {
            what: "fn scale (#[ram])",
            address: (scale as *const ()).addr(),
        },
        Placement {
            what: "a local in main",
            address: ptr::from_ref(black_box(&local)).addr(),
        },
        Placement {
            what: "a local one call deeper",
            address: local_address_one_call_deeper(),
        },
    ];
    for placement in &map {
        println!("{placement}");
    }
    // ANCHOR_END: map

    // ANCHOR: sections
    let data_start = (&raw const _data_start).addr();
    let bss = (&raw const _bss_start).addr()..(&raw const _bss_end).addr();
    let stack_top = (&raw const _stack_start).addr();
    let stack_bottom = (&raw const _stack_end).addr();
    println!(".data starts at {data_start:#010x}");
    println!(
        ".bss  {:#010x}..{:#010x} ({} bytes)",
        bss.start,
        bss.end,
        bss.len()
    );
    println!(
        "stack {stack_top:#010x} down to {stack_bottom:#010x} ({} KiB)",
        (stack_top - stack_bottom) / 1024
    );
    println!(
        "main's local is {} bytes below the top of the stack",
        stack_top - ptr::from_ref(&local).addr()
    );
    // ANCHOR_END: sections

    // ANCHOR: values
    // The start-up code ran before `main`: `.data` holds its initial values, `.bss`
    // holds zeros.
    println!(
        "SAMPLE_PERIOD_MS = {}, SAMPLES_TAKEN = {}",
        SAMPLE_PERIOD_MS.load(Ordering::Relaxed),
        SAMPLES_TAKEN.load(Ordering::Relaxed)
    );
    println!(
        "average {} -> scaled {}",
        average(&CALIBRATION),
        scale(average(&CALIBRATION), CALIBRATION[1])
    );
    // ANCHOR_END: values
    println!("ch02_memory_map: done");

    let delay = Delay::new();
    loop {
        delay.delay_millis(1000);
    }
}
// ANCHOR_END: main

// ANCHOR: s3_regions
/// The ESP32-S3's address map, as esp-bootloader-esp-idf's linker script and
/// esp-hal's metadata give it. The same internal SRAM appears twice: at `0x4037_xxxx` for instruction
/// fetches and at `0x3fcx_xxxx` for loads and stores.
#[cfg(feature = "s3")]
mod chip {
    use core::fmt;
    use core::ops::Range;

    #[derive(Clone, Copy)]
    pub enum Region {
        FlashData,
        FlashCode,
        Iram,
        Dram,
        Unknown,
    }

    pub const REGIONS: [(Range<usize>, Region); 4] = [
        (0x3c00_0000..0x3e00_0000, Region::FlashData),
        (0x4200_0000..0x4400_0000, Region::FlashCode),
        (0x4037_0000..0x403e_0000, Region::Iram),
        (0x3fc8_8000..0x3fd0_0000, Region::Dram),
    ];

    impl fmt::Display for Region {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(match self {
                Self::FlashData => "flash, mapped for data (DROM)",
                Self::FlashCode => "flash, mapped for code (IROM)",
                Self::Iram => "SRAM, instruction bus (IRAM)",
                Self::Dram => "SRAM, data bus (DRAM)",
                Self::Unknown => "elsewhere",
            })
        }
    }
}
// ANCHOR_END: s3_regions

// ANCHOR: s31_regions
/// The ESP32-S31's address map, as esp-bootloader-esp-idf's linker script and
/// esp32sim's documentation give it: one SRAM for code and data, one window for flash and one
/// for PSRAM.
#[cfg(feature = "s31")]
mod chip {
    use core::fmt;
    use core::ops::Range;

    #[derive(Clone, Copy)]
    pub enum Region {
        Flash,
        Sram,
        Psram,
        Unknown,
    }

    pub const REGIONS: [(Range<usize>, Region); 3] = [
        (0x4000_0000..0x4400_0000, Region::Flash),
        (0x2f00_0000..0x2f08_0000, Region::Sram),
        (0x5000_0000..0x5400_0000, Region::Psram),
    ];

    impl fmt::Display for Region {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(match self {
                Self::Flash => "flash, mapped (code and data)",
                Self::Sram => "HP SRAM (code and data)",
                Self::Psram => "PSRAM, mapped",
                Self::Unknown => "elsewhere",
            })
        }
    }
}
// ANCHOR_END: s31_regions
