// harness: emulate exit-on="ch26_version: done" max-seconds=5
//! Chapter 26: a firmware that says which build it is. It prints its app
//! descriptor (name, version, build date, and the ELF's SHA-256, which espflash
//! writes into it when it makes the image) and the commit it was built from,
//! which its build script recorded, and whether the chip's eFuses have turned on
//! secure boot or flash encryption. On a board these lines are the first thing
//! to read when a device reports a fault.
//!
//! From the repository's root: `tools/fw.py s3 run -p ch26-silicon --bin
//! ch26_version` (or `s31` for the ESP32-S31).

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use core::fmt;

use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::efuse;
use esp_println::println;

// ANCHOR: descriptor
// The descriptor's short form: the name and the version come from Cargo.toml,
// the date and time from esp-bootloader-esp-idf's build script.
esp_bootloader_esp_idf::esp_app_desc!();
// ANCHOR_END: descriptor

/// The first eight bytes of a SHA-256 in hexadecimal, enough to tell builds
/// apart and to find the ELF that matches.
struct Short<'a>(&'a [u8; 32]);

impl fmt::Display for Short<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .iter()
            .take(8)
            .try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

// ANCHOR: security
/// What the chip's eFuses say about its security features. Reading them is
/// harmless; writing them is not (Chapter 26's section on secure boot).
struct Security {
    secure_boot: bool,
    flash_encryption: bool,
    /// The anti-rollback counter a secure bootloader compares with the
    /// descriptor's secure version.
    secure_version: u16,
}

impl Security {
    fn read() -> Self {
        // Flash encryption is on while an odd number of the counter's three bits
        // are set: one bit turns it on, a second off again, the third on for good.
        let crypt_count: u8 = efuse::read_field_le(efuse::SPI_BOOT_CRYPT_CNT);
        Self {
            secure_boot: efuse::read_bit(efuse::SECURE_BOOT_EN),
            flash_encryption: !crypt_count.count_ones().is_multiple_of(2),
            secure_version: efuse::read_field_le(efuse::SECURE_VERSION),
        }
    }
}

impl fmt::Display for Security {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let on = |enabled: bool| if enabled { "on" } else { "off" };
        write!(
            f,
            "secure boot {}, flash encryption {}, eFuse secure version {}",
            on(self.secure_boot),
            on(self.flash_encryption),
            self.secure_version
        )
    }
}
// ANCHOR_END: security

// ANCHOR: main
#[esp_hal::main]
fn main() -> ! {
    let _peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    // The descriptor lives in flash, in the image's first segment, and the
    // program reads it there: with the ELF's SHA-256 that espflash wrote into it
    // after the link.
    let desc = &ESP_APP_DESC;
    println!(
        "ch26_version: {} {} on the {}",
        desc.project_name(),
        desc.version(),
        esp_hal::chip!()
    );
    println!("commit {}", env!("CH26_COMMIT"));
    println!("built {} {} UTC", desc.date(), desc.time());
    println!("ELF SHA-256 {}", Short(desc.app_elf_sha256()));
    println!("descriptor's secure version {}", desc.secure_version());
    println!("{}", Security::read());
    println!("ch26_version: done");

    let delay = Delay::new();
    loop {
        delay.delay_millis(1000);
    }
}
// ANCHOR_END: main
