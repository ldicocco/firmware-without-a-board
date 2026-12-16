# Chapter 21 · Storage: Flash, Settings and SD Cards

Everything the Lab Monitor has learned so far is lost when the power goes: the alarm
thresholds you set on its configuration page, the brightness of its display, the
record of the alarms it raised overnight. A device on a wall must come back from a
power cut as it was. It keeps those things on the same flash chip that holds its
program, in a region of its own.

Flash is not RAM, and most of this chapter is about the difference. You can read it
byte by byte, but writing can only turn ones into zeros. To get the ones back you erase
a whole sector of 4 KiB at a time, and each sector survives only a limited number of
erases. Write the same settings to the same place every minute and that sector wears
out within a few months. Worse, the power can go in the middle of a write, and the next
boot must still find either the old settings or the new ones, never half of each. The
answer is a layout that spreads writes over many sectors and can tell which record is
the last good one. `sequential-storage` gives the Lab Monitor that layout, as a
key-value map for its settings and a queue for its event log.

SD cards come at the end. They are large, removable and readable on a laptop, which
makes them right for long records of readings and wrong for settings. In the emulator a
card is a file on your computer, so a run can write a CSV file that a spreadsheet opens
afterwards.

Everything in this chapter is also tested where it matters most: with the power cut.
The harness of Chapter 10 learns to switch a chip off at any moment, keep its flash, and
boot it again, so a test can pull the plug in the middle of a save and check what the
next boot finds.

**In this chapter you will learn:**

- how NOR flash works: reads, programming, erasing sectors, and wear
- how the partition table divides the flash, and how to add data partitions of your own
- how to read and write flash through esp-hal's flash driver, a partition at a time, and
  the `embedded-storage` traits
- how `sequential-storage` keeps settings and an append-only log, and why a power cut
  cannot corrupt them
- how to version settings so that a new firmware reads what an old one saved
- how to keep the emulated flash from one run to the next, as a board keeps it
- how to test power cuts, on the host and in the emulator
- how to write files to an SD card on the S3 with esp-hal's SDMMC driver and a FAT
  file system

## What runs where

Every run in this chapter is emulated, in esp32sim at revision `09d66784`, on the bare
module (`--board none`).

| Program | ESP32-S3 | ESP32-S31 | What it shows |
| --- | --- | --- | --- |
| `ch21_flash` | yes | yes | the partition table, erasing and programming, bounds |
| `ch21_settings` | yes | yes | settings loaded, saved after a quiet second, kept across a reset and from one run to the next |
| `ch21_event_log` | yes | yes | an event log across a reset, and a full log |
| `ch21_sd_log` | yes | no | a CSV file on an SD card |

Flash works the same on both chips. esp-hal's flash driver programs and erases it
through each chip's mask ROM, and esp32sim runs those ROM routines on both. SD cards
are S3-only in the emulator: esp-hal 1.3.0 has an SDMMC driver for the S31 too, but
esp32sim models SD cards on the S3 and the P4 only.

Four crates hold the code:

- `ch21-storage-logic` has no chip in it: the settings and how they are versioned and
  checked, the events of the log, the delay before a save, a CSV line, and the functions
  that keep settings and events in `sequential-storage`. Its tests run on your computer,
  against a flash chip in RAM that can lose its power after any operation.
- `ch21-storage` is the firmware: a library that finds the partitions and owns the
  flash, maps the chip's reset reasons, and joins an SD card to a FAT file system, and
  the four programs.
- `lab-card`, in `code/host/`, formats an SD card image and reads files from one.
- `sim-harness` gains `Sim::power_off`, `SimBuilder::flash` and `SdCard`, for the tests
  in `firmware-tests/tests/ch21_storage.rs`.

The storage crates are pinned next to the others:

```toml
# Storage (Chapter 21). esp-hal's `flash` driver reads, writes and erases the
# flash chip.
# esp-bootloader-esp-idf reads the partition table on top of it (its
# `unstable-hal` feature), and its `embedded-storage` feature gives each
# partition embedded-storage's NOR flash traits. sequential-storage keeps a
# key-value map and a queue on any NOR flash, through the async traits of
# embedded-storage-async (embassy-embedded-hal's `BlockingAsync` adapts the
# blocking flash). The SD card: esp-hal's SDMMC host under the `sdio` crate's
# card, and embedded-sdmmc's FAT on top.
embedded-storage = "0.3.1"
embedded-storage-async = "0.4.1"
sequential-storage = "=8.0.2"
sdio = "0.5.4"
block-device-driver = "0.2.0"
aligned = "0.4.3"
embedded-sdmmc = { version = "0.10.0", default-features = false }
```

`sequential-storage` is pinned exactly, because its layout in flash may change between
major versions: a firmware built against a later version might not read what an
earlier one wrote. That is a reason to pin any crate that decides what your bytes on
flash look like.

## How flash behaves

The flash chip next to the ESP32-S3 or the S31 is a NOR flash on a SPI bus, usually
4 to 16 MiB. You met it in Chapter 2 as the place the image lives, and in Chapter 8 as
the memory the CPU executes from through a cache. Three operations work on it, each
with its own rule:

- **Read** any byte, at any time, as often as you like.
- **Program** bytes, which can only change ones into zeros. Programming `0x0f` over a
  byte that holds `0xf0` does not give `0x0f`: it gives `0xf0 & 0x0f`, which is `0x00`.
- **Erase** a sector, which sets every one of its 4,096 bytes back to `0xff`. Erasing is
  the only way back to ones, and it works on whole sectors only.

So "writing" a value means finding bytes that are still erased and programming them,
or erasing a sector first. Erasing is slow and wears the chip out. A typical SPI NOR
data sheet, such as Winbond's W25Q32JV, gives 45 ms for a sector erase (400 ms at
worst), 0.4 ms to program a 256-byte page, and at least 100,000 erase cycles per
sector. Take the naive approach of erasing one sector and writing the settings into it
once a minute, and you reach 100,000 erases in about 70 days.

The way out is never to rewrite in place. Append the new value after the old one, in
bytes that are still erased, and erase a sector only when the region is full. Spread
over several sectors in turn, each erase then pays for hundreds of saves. The rest of
the chapter builds on that idea.

Two more facts shape the code. First, the CPU executes the program from this same chip,
through the cache. While the chip erases or programs, it cannot answer reads, so
esp-hal's flash driver turns the cache off for the duration and runs from internal RAM.
That code must not call into flash, which is why esp-hal 1.3 asks to be built at
`opt-level` 2 or 3 whatever the rest of the program uses; the workspace's `Cargo.toml`
says so for both profiles. On a dual-core chip the other core may be fetching
instructions from flash at that moment. The driver's `Config` chooses what happens then:
by default (`MultiCoreStrategy::AutoPark`) it parks the other core for each operation,
reads included, and lets it go afterwards; `MultiCoreStrategy::Error` refuses instead,
with `OtherCoreRunning`. While only one core runs the program, as in this chapter, there
is nothing to park. Chapter 22 starts the second.

Second, the power can go at any moment, including in the middle of a program
operation. A record that is half programmed must be recognizable as such, so the next
boot can ignore it.

### Seeing it

`ch21_flash` shows the three operations on a real partition. It starts by reading the
partition table, which the next section explains, and finds the partition named `log`:

```rust
let Ok(mut flash) = Flash::new(peripherals.FLASH, Config::default()) else {
    println!("flash: the flash chip did not answer");
    return;
};
println!(
    "flash: {} KiB on the {}",
    flash.capacity() / 1024,
    esp_hal::chip!()
);
let mut table = [0; PARTITION_TABLE_MAX_LEN];
let Ok(table) = partitions::read_partition_table(&mut flash, &mut table) else {
    println!("flash: no partition table at 0x8000");
    return;
};
for entry in table.iter() {
    println!(
        "flash: {:<9} at {:#08x}, {:>4} KiB, {:?}",
        entry.label_as_str(),
        entry.offset(),
        entry.len() / 1024,
        entry.partition_type()
    );
}
let Some(log) = table.iter().find(|entry| entry.label_as_str() == "log") else {
    println!("flash: no partition named log");
    return;
};
```

`Flash::new` takes the `FLASH` peripheral, which stands for the chip's flash and its
controller, and a `Config`; it fails if the flash chip does not identify itself.
esp-bootloader-esp-idf, the crate that already provides the application descriptor,
reads the partition table on top of the driver (its feature `unstable-hal`):
`read_partition_table` reads the table at `0x8000` into a buffer you give it and
returns a view of it. Each `PartitionEntry` has a label, an offset, a
length and a type. Then the program erases a sector of the `log` partition, programs
`0xf0` into its first word, programs `0x0f` over it, and erases it again:

```rust
let Ok(mut nor) = log.as_flash_region(&mut flash) else {
    println!("flash: the log partition is encrypted");
    return;
};
let mut word = [0; 4];

let start = Instant::now();
nor.erase(0, 4096).unwrap();
let erased_us = start.elapsed().as_micros();
nor.read(0, &mut word).unwrap();
println!("flash: erased a sector in {erased_us} us: {word:02x?}");

nor.write(0, &[0xf0; 4]).unwrap();
nor.read(0, &mut word).unwrap();
println!("flash: programmed f0: {word:02x?}");

nor.write(0, &[0x0f; 4]).unwrap();
nor.read(0, &mut word).unwrap();
println!("flash: programmed 0f over it: {word:02x?}");

nor.erase(0, 4096).unwrap();
nor.read(0, &mut word).unwrap();
println!("flash: erased again: {word:02x?}");
```

`as_flash_region` borrows the flash for one partition and gives a region whose addresses
start at the partition's first byte. It refuses an encrypted partition, which needs
`as_encrypted_flash_region` instead. Programming only clears bits, so the program
erases before it writes; the region does not do that for you. Here is the
whole run on the S3:

```text
flash: 4096 KiB on the esp32s3
flash: nvs       at 0x009000,   24 KiB, Data(Nvs)
flash: phy_init  at 0x00f000,    4 KiB, Data(Phy)
flash: factory   at 0x010000, 3968 KiB, App(Factory)
flash: settings  at 0x3f0000,   16 KiB, Data(Undefined)
flash: log       at 0x3f4000,   48 KiB, Data(Undefined)
flash: erased a sector in 26 us: [ff, ff, ff, ff]
flash: programmed f0: [f0, f0, f0, f0]
flash: programmed 0f over it: [00, 00, 00, 00]
flash: erased again: [ff, ff, ff, ff]
flash: a write past the partition: Err(OutOfBounds)
flash: an erase not on a sector: Err(NotAligned)
flash: done
```

The erase sets ones, `0xf0` reads back as `0xf0`, and `0x0f` over it reads `0x00`:
programming is an AND. The S31 prints the same, except the chip's name and an erase of
23 µs.

> [!NOTE]
> **Emulator:** esp32sim erases a sector in a few tens of microseconds of emulated time
> and programs as fast. A real chip takes tens of milliseconds to erase, during which
> your code cannot run from flash, so timings measured in this chapter are lower bounds.
> On a board, measure an erase before you put one in a time-critical path.

## The partition table

Chapter 2 dumped the table that espflash writes by default: `nvs`, `phy_init`, and the
`factory` application, which runs to the end of a 4 MiB flash. There is no room for the
Lab Monitor's data in it. The book's own table makes the application 64 KiB smaller and
puts two partitions there:

```text
# The Lab Monitor's flash (Chapter 21): espflash's default table, with the
# application 64 KiB smaller to make room for two data partitions of the
# book's own. Offsets and sizes are multiples of 4 KiB, a sector; the
# application starts on a 64 KiB boundary, as the flash MMU's pages require.
# Name,     Type, SubType,   Offset,   Size
nvs,        data, nvs,       0x9000,   0x6000
phy_init,   data, phy,       0xf000,   0x1000
factory,    app,  factory,   0x10000,  0x3E0000
settings,   data, undefined, 0x3F0000, 0x4000
log,        data, undefined, 0x3F4000, 0xC000
```

Each line becomes one 32-byte entry: a name of up to 16 characters, a type (`app` or
`data`), a subtype, the offset and the size. Offsets and sizes are multiples of a
sector, so a partition never shares a sector with its neighbor, and an erase in one
cannot touch another. The application starts on a 64 KiB boundary because the cache's
memory map works in pages of 64 KiB. `settings` gets four sectors and `log` twelve.
The subtype `undefined` says the bytes are the application's own business: no
Espressif component will read them.

The table is part of the image. espflash takes it with `--partition-table`, and the
book's tools pass that flag whenever a crate has a `partitions.csv` beside its
`Cargo.toml`:

```python
def partition_table(crate: str) -> list[str]:
    """espflash's flag for the crate's own partition table, `partitions.csv` beside its
    Cargo.toml (Chapter 21); without one, espflash writes its default table."""
    folder = crate_dir(crate)
    table = folder / "partitions.csv" if folder else None
    return ["--partition-table", str(table)] if table and table.exists() else []
```

The firmware does not know the offsets. It reads the table at run time and finds its
partitions by label, as `ch21_flash` did, so you can move or resize a partition by
editing the CSV and nothing else. A hard-coded offset is the classic way to erase your
own application after someone changes the table.

> [!NOTE]
> **Emulator:** esp32sim keeps the flash across a reset within a run: the firmware can
> save, reset itself with `esp_hal::system::software_reset`, and find its data after
> the mask ROM and the bootloader have run again. A new run starts from the image
> again, unless you keep the flash in a file, as the section on settings shows. The
> harness keeps it too, as the section on power cuts shows.

## Partitions and `embedded-storage`

esp-hal's `Flash` reads and writes whole words (`&[u32]`) at addresses that are a
multiple of 4, and erases sectors of 4 KiB. Its `write` and `erase` are `unsafe`: they
reach the whole chip, the running image included. The partition region is the safe
way in, and with esp-bootloader-esp-idf's `embedded-storage` feature it implements the
traits of the `embedded-storage` crate: `ReadNorFlash` (read, with a read size),
`NorFlash` (write and erase, with a write size and an erase size) and
`MultiwriteNorFlash` (a word can be programmed more than once, as long as it only clears
bits). Any crate written against those traits works on the ESP32's flash, and also on a
flash chip in RAM in a test. A region reads any bytes, writes in words of 4 bytes and
erases sectors of 4 KiB.

Besides the traits, the region keeps you inside the partition: addresses start at its
first byte, and nothing outside it can be reached; the partition the application runs
from is read-only. `ch21_flash` tries both kinds of mistake:

```rust
let end = u32::try_from(nor.capacity()).unwrap_or(u32::MAX);
println!(
    "flash: a write past the partition: {:?}",
    nor.write(end, &[0; 4])
);
println!(
    "flash: an erase not on a sector: {:?}",
    nor.erase(100, 4196)
);
```

A write that starts at the partition's end returns `OutOfBounds`, and an erase that is
not on a sector boundary returns `NotAligned`. A bug in the log's code can at worst
damage the log. That is the reason to hand a library a region and never the whole
`Flash`.

### Blocking under an async API

The flash driver is blocking: a call returns when the chip has finished.
`sequential-storage` is async: its functions are futures, written against
`embedded-storage-async`'s traits, so that a driver for an external flash chip on a
DMA-driven SPI bus could wait without blocking. `embassy-embedded-hal` joins the two
with `BlockingAsync`, a wrapper that implements the async traits by calling the blocking
ones. Nothing waits for real: each future completes the first time it is polled, and the
executor is blocked for that long. With erases of tens of milliseconds on a board, that
is a cost to plan for. It is the main reason the Lab Monitor saves rarely, and from one
task only.

### One owner for the flash

The firmware's `Storage` owns the flash and the two partition entries, and nothing else
in the program touches either:

```rust
/// The flash chip and the two partitions the Lab Monitor keeps its data in.
pub struct Storage {
    flash: FlashStorage<'static>,
    settings: PartitionEntry,
    log: PartitionEntry,
}

impl Storage {
    /// Reads the partition table and finds `settings` and `log` by their labels.
    /// The driver's default parks the other core while a write runs
    /// (Chapter 22): the flash cannot be read while it is written, and that
    /// core may run from it.
    pub fn new(flash: FLASH<'static>) -> Result<Self, StorageError> {
        let mut flash = Flash::new(flash, Config::default())?;
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        let table = partitions::read_partition_table(&mut flash, &mut table)?;
        let find = |label| {
            table
                .iter()
                .find(|entry| entry.label_as_str() == label)
                .ok_or(StorageError::Missing(label))
        };
        let (settings, log) = (find("settings")?, find("log")?);
        Ok(Self {
            flash,
            settings,
            log,
        })
    }
```

`PartitionEntry` is a small `Copy` value, so `Storage` keeps the two it needs and
forgets the table. Its methods each borrow the flash for one partition, build a map or
a queue on it, do one thing, and let it go:

```rust
    /// The stored settings, or the defaults.
    pub async fn load_settings(&mut self) -> Result<Loaded, StorageError> {
        let region = self.settings.as_flash_region(&mut self.flash)?;
        Ok(store::load_settings(&mut map(region)?).await?)
    }

    pub async fn save_settings(
        &mut self,
        settings: &Settings,
    ) -> Result<(), StorageError> {
        let region = self.settings.as_flash_region(&mut self.flash)?;
        Ok(store::save_settings(&mut map(region)?, settings).await?)
    }

    /// Counts this boot and returns its number, 1 for the first.
    pub async fn count_boot(&mut self) -> Result<u32, StorageError> {
        let region = self.settings.as_flash_region(&mut self.flash)?;
        Ok(store::count_boot(&mut map(region)?).await?)
    }

    pub async fn append(&mut self, event: &Stamped) -> Result<(), StorageError> {
        let region = self.log.as_flash_region(&mut self.flash)?;
        Ok(store::append(&mut queue(region)?, event).await?)
    }

    /// Calls `each` with every event in the log, oldest first.
    pub async fn for_each_event(
        &mut self,
        each: impl FnMut(Stamped),
    ) -> Result<Count, StorageError> {
        let region = self.log.as_flash_region(&mut self.flash)?;
        Ok(store::for_each(&mut queue(region)?, each).await?)
    }
}

/// The settings partition as a sequential-storage map. Addresses are the
/// partition's own: 0 is its first byte.
fn map<'a>(
    region: FlashRegion<'a, 'static>,
) -> Result<MapStorage<u8, Nor<'a>, NoCache<u8>>, StorageError> {
    let config = size(&region)
        .and_then(|size| MapConfig::try_new(0..size).ok())
        .ok_or(StorageError::Layout("settings"))?;
    let flash = BlockingAsync::new(region);
    Ok(MapStorage::new(flash, config, Cache::new_uncached()))
}

/// The log partition as a sequential-storage queue.
fn queue<'a>(
    region: FlashRegion<'a, 'static>,
) -> Result<QueueStorage<Nor<'a>, NoCache<()>>, StorageError> {
    let config = size(&region)
        .and_then(|size| QueueConfig::try_new(0..size).ok())
        .ok_or(StorageError::Layout("log"))?;
    let flash = BlockingAsync::new(region);
    Ok(QueueStorage::new(flash, config, Cache::new_uncached()))
}
```

A `MapStorage` or `QueueStorage` without a cache holds no state of its own, only the
flash and the range, so making one for every operation costs nothing. The partition's
range starts at 0, because the region's addresses do. `MapConfig::try_new` checks that
the range is a whole number of sectors, and at least two; an error there is a mistake
in the CSV, which `StorageError::Layout` names:

```rust
/// What can go wrong with the Lab Monitor's storage.
#[derive(Debug)]
pub enum StorageError {
    /// The flash driver did not recognize the flash chip.
    Flash(flash::ConfigError),
    /// The partition table, or a partition, refused the access.
    Partitions(partitions::Error),
    /// The partition table has no partition with this label.
    Missing(&'static str),
    /// The partition is too small, too large, or not on sector boundaries.
    Layout(&'static str),
    /// sequential-storage, or the encoding of a value.
    Store(StoreError<partitions::Error>),
}

impl From<flash::ConfigError> for StorageError {
    fn from(error: flash::ConfigError) -> Self {
        Self::Flash(error)
    }
}

impl From<partitions::Error> for StorageError {
    fn from(error: partitions::Error) -> Self {
        Self::Partitions(error)
    }
}

impl From<StoreError<partitions::Error>> for StorageError {
    fn from(error: StoreError<partitions::Error>) -> Self {
        Self::Store(error)
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flash(error) => write!(f, "flash: {error}"),
            Self::Partitions(error) => write!(f, "partition: {error}"),
            Self::Missing(label) => write!(f, "no partition named {label}"),
            Self::Layout(label) => write!(f, "partition {label} cannot hold a store"),
            Self::Store(error) => write!(f, "{error}"),
        }
    }
}

impl core::error::Error for StorageError {}
```

The error type follows Chapter 9's pattern: an enum of what can go wrong, `From`
conversions for `?`, and `Display` and `core::error::Error` for whoever prints it.

## Settings with `sequential-storage`

`sequential-storage` does exactly what the section on flash asked for. It divides its
range into pages (one sector each here) and only ever appends. Each value is an
*item*: a header with the data's length and two CRCs, one over the length and one over
the data, followed by the data, padded to a word. A page's first and last words say
whether it is open, being filled, or closed.

The *map* stores key-value pairs. Storing a value appends a new item, and the newest
item for a key wins. When the last page is full, the map erases the oldest page, but
first it copies every item on that page that has no newer version elsewhere, so no
current value is lost. Pages are used in turn, so every sector is erased equally often.

The *queue* stores byte strings in order: push at one end, read from the other. When
it is full, a push either fails or, if you allow it, erases the oldest page to make
room.

Power cuts are harmless by construction. An item that was only partly programmed fails
its CRC and is ignored. An item counts only once it is completely written, and the old
value is still there until then. A page left in a state that makes no sense, such as
half erased, is found and repaired by the next operation. The crate's README says it
plainly: "The system is always fine or fully recoverable." The section on power cuts
tests that claim instead of trusting it.

### What a save costs

The settings are a record of 7 bytes, and their key is 1 byte. With the item's 8-byte
header that makes 16 bytes, so a 4 KiB page holds 255 saves. Four pages hold about a
thousand, and in that time each page is erased once. At one save a minute, a sector
reaches 100,000 erases after about 190 years, not 70 days. Saving less often matters
much less than never saving in place.

### Keys and values

The map's keys are `u8`, and each key has one meaning forever:

```rust
/// The map's keys. Values under a key never change their type: a new kind of
/// value gets a new key.
pub mod key {
    /// The settings record ([`super::Settings`], in a versioned layout).
    pub const SETTINGS: u8 = 1;
    /// How many times the firmware started, a `u32`.
    pub const BOOTS: u8 = 2;
}
```

The settings themselves are a struct with serde's derives, encoded with postcard, as
Chapter 19 encoded its reports:

```rust
/// The Lab Monitor's settings, version 2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Alarm above this temperature, in hundredths of a degree Celsius.
    pub alarm_high: i16,
    /// Alarm below this temperature, in hundredths of a degree Celsius.
    pub alarm_low: i16,
    /// Seconds between two telemetry readings.
    pub report_period_s: u16,
    /// The display's brightness in percent. New in version 2.
    pub brightness: u8,
}

/// The settings as version 1 of the firmware kept them, before `brightness`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsV1 {
    pub alarm_high: i16,
    pub alarm_low: i16,
    pub report_period_s: u16,
}

/// What flash holds: one variant per layout, never reordered or removed.
#[derive(Serialize, Deserialize)]
enum Record {
    V1(SettingsV1),
    V2(Settings),
}
```

Temperatures are in integer hundredths of a degree, as everywhere in the Lab Monitor.
The interesting part is `Record`. postcard does not describe its data: it writes the
values one after another, with no field names and no lengths for fixed-size fields. A
firmware that adds `brightness` to `Settings` cannot read the bytes an older firmware
saved as the new struct, because the bytes end one field early. The record is
therefore an enum with one variant per layout. postcard writes the variant's index
first, so the bytes say which layout follows. A new layout is a new variant at the end,
and the old variants stay forever. An old record converts to the new struct with a
`From` implementation:

```rust
impl From<SettingsV1> for Settings {
    /// Version 1's values, and the default for what it did not have.
    fn from(old: SettingsV1) -> Self {
        Self {
            alarm_high: old.alarm_high,
            alarm_low: old.alarm_low,
            report_period_s: old.report_period_s,
            ..Self::default()
        }
    }
}
```

Encoding always writes the newest layout; decoding accepts any of them and reports
which one it found:

```rust
/// The record for these settings, in the newest layout, written into `buf`.
pub fn encode<'b>(
    &self,
    buf: &'b mut [u8; RECORD_LEN],
) -> postcard::Result<&'b [u8]> {
    let record = Record::V2(self.clone());
    postcard::to_slice(&record, buf).map(|bytes| &*bytes)
}

/// The record `bytes` holds, in any layout this firmware knows.
pub fn decode(bytes: &[u8]) -> postcard::Result<(Self, u8)> {
    Ok(match postcard::from_bytes(bytes)? {
        Record::V1(old) => (old.into(), 1),
        Record::V2(settings) => (settings, 2),
    })
}
```

A test on the host checks the migration with bytes in version 1's layout, the bytes
the previous firmware would have left:

```rust
#[test]
fn a_version_1_record_keeps_its_values_and_gains_the_default_brightness() {
    let old = SettingsV1 {
        alarm_high: 2800,
        alarm_low: 1500,
        report_period_s: 30,
    };
    let mut buf = [0; RECORD_LEN];
    let bytes = Settings::encode_v1(&old, &mut buf).unwrap();
    let loaded = Loaded::from_record(Some(bytes));
    assert_eq!(loaded.found, Found::Version(1));
    assert_eq!(loaded.settings.alarm_high, 2800);
    assert_eq!(loaded.settings.report_period_s, 30);
    assert_eq!(loaded.settings.brightness, Settings::default().brightness);
    assert!(loaded.repaired.is_empty());
}
```

### Never trust what you read

A record that decodes is not necessarily a record you should use. A bug in an older
firmware, a value written by hand, or a flash bit that failed after years could leave a
high alarm of 650 °C, or a low alarm above the high one. The firmware checks every
value it loads, and replaces what is out of range with its default:

```rust
impl Settings {
    /// The temperatures a sensor of the Lab Monitor can measure, in hundredths
    /// of a degree: an alarm outside them could never sound. The high alarm
    /// leaves one degree below it for the low one.
    pub const ALARM_HIGH: core::ops::RangeInclusive<i16> = -3900..=8500;
    pub const ALARM_LOW: core::ops::RangeInclusive<i16> = -4000..=8400;

    /// These settings with every value that is out of range, or that
    /// contradicts another, replaced by its default, and the fields replaced.
    #[must_use]
    pub fn checked(mut self) -> (Self, Repairs) {
        let defaults = Self::default();
        let mut repairs = Repairs::new();
        let mut repair = |field| {
            // Four fields, four places: a push cannot fail.
            let _ = repairs.push(field);
        };
        if !Self::ALARM_HIGH.contains(&self.alarm_high) {
            self.alarm_high = defaults.alarm_high;
            repair(Field::AlarmHigh);
        }
        if !Self::ALARM_LOW.contains(&self.alarm_low)
            || self.alarm_low >= self.alarm_high
        {
            self.alarm_low = defaults.alarm_low.min(self.alarm_high - 100);
            repair(Field::AlarmLow);
        }
        if !(1..=3600).contains(&self.report_period_s) {
            self.report_period_s = defaults.report_period_s;
            repair(Field::ReportPeriod);
        }
        if !(5..=100).contains(&self.brightness) {
            self.brightness = defaults.brightness;
            repair(Field::Brightness);
        }
        (self, repairs)
    }
```

`checked` returns the fields it repaired, so the device can say so on its console or
in its log, rather than quietly running with a value that someone did not choose. A
proptest on the host feeds it arbitrary settings and checks that what comes out is
always in range.

Loading combines all of it, and never fails:

```rust
/// What was in flash when the settings were loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// No record: a new device, or an erased partition.
    Nothing,
    /// A record in this layout version.
    Version(u8),
    /// A record no layout of this firmware can read.
    Unreadable,
}

/// The settings to use, and how they came about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub settings: Settings,
    pub found: Found,
    /// Fields of the record that were out of range and are defaults now.
    pub repaired: Repairs,
}

impl Loaded {
    /// The settings a stored record gives, or the defaults if there is none or
    /// it cannot be read. Never fails: a device must start with something.
    #[must_use]
    pub fn from_record(record: Option<&[u8]>) -> Self {
        let (settings, found) = match record.map(Settings::decode) {
            None => (Settings::default(), Found::Nothing),
            Some(Ok((settings, version))) => (settings, Found::Version(version)),
            Some(Err(_)) => (Settings::default(), Found::Unreadable),
        };
        let (settings, repaired) = settings.checked();
        Self {
            settings,
            found,
            repaired,
        }
    }
}
```

Nothing stored gives the defaults (`Found::Nothing`). A record in a layout this
firmware does not know, say one written by a newer firmware before a downgrade, gives
the defaults too (`Found::Unreadable`). A device must start with something. The
functions that touch the map are short:

```rust
/// The settings in `map`, or the defaults; see [`Loaded`].
pub async fn load_settings<S: NorFlash, C: CacheImpl<u8>>(
    map: &mut MapStorage<u8, S, C>,
) -> Result<Loaded, StoreError<S::Error>> {
    let mut buf = [0; BUFFER_LEN];
    let record: Option<&[u8]> = map.fetch_item(&mut buf, &key::SETTINGS).await?;
    Ok(Loaded::from_record(record))
}

/// Keeps `settings` in `map`, in the newest layout.
pub async fn save_settings<S: NorFlash, C: CacheImpl<u8>>(
    map: &mut MapStorage<u8, S, C>,
    settings: &Settings,
) -> Result<(), StoreError<S::Error>> {
    let mut record = [0; RECORD_LEN];
    let record = settings.encode(&mut record)?;
    let mut buf = [0; BUFFER_LEN];
    map.store_item(&mut buf, &key::SETTINGS, &record).await?;
    Ok(())
}
```

`fetch_item` and `store_item` take a buffer for the item's bytes, because the crate
allocates nothing. The value type decides how it is encoded. `&[u8]` is stored as it
is, so the settings go in as postcard's bytes; a `u32` is stored as four bytes. The boot
counter uses that:

```rust
/// Counts this boot in `map` and returns its number, 1 for the first.
pub async fn count_boot<S: NorFlash, C: CacheImpl<u8>>(
    map: &mut MapStorage<u8, S, C>,
) -> Result<u32, StoreError<S::Error>> {
    let mut buf = [0; BUFFER_LEN];
    let before: Option<u32> = map.fetch_item(&mut buf, &key::BOOTS).await?;
    let boot = before.unwrap_or(0).wrapping_add(1);
    map.store_item(&mut buf, &key::BOOTS, &boot).await?;
    Ok(boot)
}
```

Every function takes a `MapStorage` over any `NorFlash` and any cache, which is how the
same code runs on the chip's partition and on a vector in a test.

### When to save

Settings do not always change one at a time. A configuration page with a brightness
slider that sends each new value while you drag it sends twenty values in 0.6 s on the
way from 80 % to 40 %. Saving each one would cost twenty items in flash for one
decision, and, on a board, twenty blocking writes in a fraction of a second. Not saving
at all until the page is closed could lose them all if the power goes.

The rule the Lab Monitor uses is to save a second after the last change, but never later
than five seconds after the first unsaved one. A pure value holds the rule:

```rust
/// The time, in milliseconds of uptime, at which changed settings are due to
/// be saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveDelay {
    /// How long to wait after the last change.
    quiet_ms: u64,
    /// How long to wait at most after the first unsaved change.
    limit_ms: u64,
    /// The first unsaved change and the last one, if any are unsaved.
    pending: Option<(u64, u64)>,
}

impl SaveDelay {
    #[must_use]
    pub const fn new(quiet_ms: u64, limit_ms: u64) -> Self {
        Self {
            quiet_ms,
            limit_ms,
            pending: None,
        }
    }

    /// The settings changed at `now_ms`.
    pub fn changed(&mut self, now_ms: u64) {
        let first = self.pending.map_or(now_ms, |(first, _)| first);
        self.pending = Some((first, now_ms));
    }

    /// When the unsaved settings are due, if there are any.
    #[must_use]
    pub fn due(&self) -> Option<u64> {
        self.pending
            .map(|(first, last)| (last + self.quiet_ms).min(first + self.limit_ms))
    }

    /// The settings were saved: nothing is pending.
    pub fn saved(&mut self) {
        self.pending = None;
    }
}
```

It takes times as plain milliseconds, not Embassy's `Instant`, so that tests on the
host can give it any times they like:

```rust
#[test]
fn a_burst_of_changes_is_saved_once_after_the_last() {
    let mut delay = SaveDelay::new(1000, 5000);
    for now in [100, 150, 220, 300] {
        delay.changed(now);
    }
    assert_eq!(delay.due(), Some(1300));
    delay.saved();
    assert_eq!(delay.due(), None);
}

#[test]
fn changes_that_never_stop_are_saved_at_the_limit() {
    let mut delay = SaveDelay::new(1000, 5000);
    for now in (0..=8000).step_by(500) {
        delay.changed(now);
    }
    assert_eq!(delay.due(), Some(5000));
}
```

### The keeper task

In the firmware, the settings in use live in a `Watch` (Chapter 6): one value, the
latest, that several tasks can follow. The configuration page sends to it, and the
display and the alarm read it. One task, the keeper, owns the `Storage` and follows the
`Watch` too:

```rust
/// The settings in use: the configuration page sends, everyone else reads.
static SETTINGS: Watch<CriticalSectionRawMutex, Settings, 2> = Watch::new();

/// Raised by the keeper each time it has saved.
static SAVED: Signal<CriticalSectionRawMutex, Instant> = Signal::new();
```

```rust
/// Owns the flash. Saves the settings once they have been quiet for a
/// second, or five seconds after the first unsaved change at the latest.
#[embassy_executor::task]
async fn keeper(mut storage: Storage) -> ! {
    let mut changes = SETTINGS
        .receiver()
        .expect("the Watch has room for the keeper's receiver");
    let mut latest = changes.get().await;
    let mut delay = SaveDelay::new(1000, 5000);
    let mut unsaved = 0;
    loop {
        let next = match delay.due() {
            None => Either::First(changes.changed().await),
            Some(due) => {
                select(changes.changed(), Timer::at(Instant::from_millis(due))).await
            }
        };
        match next {
            Either::First(settings) => {
                latest = settings;
                delay.changed(Instant::now().as_millis());
                unsaved += 1;
            }
            Either::Second(()) => {
                let start = Instant::now();
                match storage.save_settings(&latest).await {
                    Ok(()) => println!(
                        "settings: saved {unsaved} changes at {} ms, in {} us",
                        start.as_millis(),
                        start.elapsed().as_micros()
                    ),
                    Err(error) => println!("settings: not saved: {error}"),
                }
                delay.saved();
                unsaved = 0;
                SAVED.signal(Instant::now());
            }
        }
    }
}
```

When nothing is pending, the keeper simply waits for a change. When something is
pending, it waits for whichever comes first, a change or the time the save is due. Note
what is inside the `select` and what is not. Only waiting is raced: the save runs after
the `select` has finished, and nothing can cancel it halfway. `sequential-storage`
warns that dropping one of its futures in the middle of a write leaves the flash in a
state it has to repair, and the store may or may not have happened. A save inside a
`select` against a timer would be exactly that.

The program plays the user's part with a task of its own. It drags the slider in steps
of 2 % every 30 ms, pauses, and types a new high alarm:

```rust
/// What a person at the configuration page does: drags the brightness slider
/// from 80 % to 40 %, a new value every 30 ms, then types a high alarm.
#[embassy_executor::task]
async fn page() {
    let sender = SETTINGS.sender();
    let Some(mut settings) = sender.try_get() else {
        return;
    };
    Timer::after_millis(200).await;
    for brightness in (40..=78).rev().step_by(2) {
        settings.brightness = brightness;
        sender.send(settings.clone());
        Timer::after_millis(30).await;
    }
    Timer::after_millis(400).await;
    settings.alarm_high = 3500;
    sender.send(settings);
}
```

And `run` puts it together. It counts the boot, loads the settings, prints what it
found, and starts the keeper. On the first boot it also starts the page, waits for the
save, and resets the chip:

```rust
async fn run(
    spawner: Spawner,
    storage: Result<Storage, StorageError>,
) -> Result<(), StorageError> {
    let mut storage = storage?;
    let boot = storage.count_boot().await?;
    let loaded = storage.load_settings().await?;
    println!("settings: boot {boot}, after {:?}", reset::last());
    println!("settings: found {:?}: {}", loaded.found, loaded.settings);
    for field in &loaded.repaired {
        println!("settings: {field} was out of range, now its default");
    }
    SETTINGS.sender().send(loaded.settings);
    spawner.spawn(keeper(storage).expect("one keeper"));

    if boot == 1 {
        spawner.spawn(page().expect("one page"));
        let saved = SAVED.wait().await;
        println!(
            "settings: resetting, {} ms after the save",
            (Instant::now() - saved).as_millis()
        );
        esp_hal::system::software_reset();
    }
    println!("settings: done");
    Ok(())
}
```

`reset::last` maps esp-hal's reset reason, whose names differ between the S3 (`CoreSw`)
and the S31 (`CpuSw`), to the log's own `ResetKind`. Chapter 23 comes back to reset
reasons. The program ran twice here, on one flash that outlived the first run, as the
next section explains. On the S31:

```text
settings: boot 1, after PowerOn
settings: found Nothing: alarm 10.00 to 30.00 C, report every 10 s, brightness 80 %
settings: saved 21 changes at 2200 ms, in 84 us
settings: resetting, 0 ms after the save
settings: boot 2, after Software
settings: found Version(2): alarm 10.00 to 35.00 C, report every 10 s, brightness 40 %
settings: done
settings: boot 3, after PowerOn
settings: found Version(2): alarm 10.00 to 35.00 C, report every 10 s, brightness 40 %
settings: done
```

Twenty-one changes became one save, a second after the last one. The second boot finds
version 2 of the record, with the alarm at 35 °C and the slider at 40 %. The save took
84 µs of emulated time here, and 92 µs on the S3. On a board, expect a few program
operations of up to 0.4 ms each by the data sheet, and 45 ms or more when the save has
to erase a page. The third boot is the second run. It found the same record after a
power-on, and since it counted its boot from the flash as well, it knew not to play
the page again.

### A flash that outlives the run

Until this section, every run in the book started from the image `fw.py` writes: a
bootloader, a partition table, an application, and erased flash everywhere else. Within
a run, esp32sim keeps what the firmware writes, across software resets and watchdog
resets alike, as a board does. When the run ends, that flash is gone, and the next run
is a chip fresh from the factory. That is what a golden file needs, and not what you
want while you work on a device that keeps settings. You would like to set it up once
and find it set up the next time, the way a board on your desk behaves.

esp32sim's `--flash-file F` keeps the flash in a file. A run on a file that does not
exist yet starts from the image, as before, and writes the whole flash to F when it
ends. A run on a file that exists boots from it. esp32sim writes the file through a
temporary file and a rename, so a run that is killed leaves the previous flash behind,
never half of a new one, and it saves on Ctrl-C as well. From the repository's root:

```sh
$ tools/fw.py s3 run -p ch21-storage --bin ch21_settings -- \
    --flash-file code/firmware/target/lab-flash.bin \
    --exit-on "settings: done" --max-seconds 20
```

The first run prints what you saw above, up to the second boot. Run the same command
again, and the program prints:

```text
settings: boot 3, after PowerOn
settings: found Version(2): alarm 10.00 to 35.00 C, report every 10 s, brightness 40 %
settings: done
```

`PowerOn`, because that is what a new run is to the chip: the power was off in
between, and only the flash came through.

There is one catch, and `fw.py` takes care of it. A file that holds an image wins over
`--flash-image`, so a program you have just rebuilt would never run: the file still
holds the one from before. When `fw.py` sees `--flash-file`, it writes the program it
has just built on top of the file, the bootloader, the partition table and the
application, each with esp32sim's `--flash-at`:

```python
def fresh_program(chip: str, flash: Path, extra: list[str]) -> list[str]:
    """With `--flash-file`, esp32sim boots from the file once it holds an image, and
    `--flash-image` only seeds a new file. So the program just built is written on
    top: its bootloader, partition table and application, each with `--flash-at`. The
    data partitions keep what the last run left in them, as `espflash flash` leaves
    them on a board (Chapter 26). An OTA slot other than the first keeps its old
    program, and the bootloader still picks the slot `otadata` names."""
    if "--flash-file" not in extra:
        return []
    folder = parts(chip, flash)
    pieces = [
        (CHIPS[chip]["bootloader_offset"], "bootloader.bin"),
        (PARTITION_TABLE[0], "partition-table.bin"),
        (APP_OFFSET, "app.bin"),
    ]
    return [arg for offset, name in pieces
            for arg in ("--flash-at", f"{offset:#x}={folder / name}")]
```

That is what `espflash flash` does to a board (Chapter 26). It writes the program and
leaves the data partitions alone, so a new firmware meets the settings the old one
saved. That is exactly the case the record's version is for: change `Settings`, build,
run again on the same file, and watch the new firmware read the old record. To start
over, delete the file.

`tools/run_examples.py` checks `ch21_settings` this way. The program's harness line
says `flash-file`, so the runner runs it twice on a new file each time, and the golden
file holds the second run's lines after the first's.

> [!NOTE]
> **Emulator:** `--flash-file` came to esp32sim in December 2026 (#470), and a fix for
> the S31 followed a day later (#471); the book's pin has both. The file holds exactly
> the flash's size (`--flash-mb`), and esp32sim refuses a larger one, so a file from a
> 4 MiB run does not boot a 16 MiB one. Nothing locks the file: two runs on one file
> each write their own flash when they end, and the last one wins. `--flash-out F`
> writes the flash at the end of a run without reading it back the next time.

## An event log

The Lab Monitor's log records things worth knowing after the fact: each boot and why it
happened, alarms raised and cleared, the network lost and found. Readings do not go
there. The last hour of readings stays in RAM, in Chapter 8's `HistoryBuf`, a ring
buffer, and is lost with the power, which is fine: a reading every second would
erase a sector every few minutes for no lasting value. Events are rare, so the log can
keep weeks of them.

An event carries the boot it happened in and the uptime at which it happened:

```rust
/// Something worth keeping across a power cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// The firmware started.
    Boot(ResetKind),
    /// The temperature crossed an alarm threshold (hundredths of a degree).
    AlarmRaised(i16),
    /// The temperature is back between the thresholds.
    AlarmCleared,
    /// New settings were saved.
    SettingsSaved,
    /// The network was lost, or came back.
    LinkLost,
    LinkBack,
}

/// An event with the boot it happened in and the uptime it happened at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamped {
    pub boot: u32,
    pub uptime_ms: u32,
    pub event: Event,
}
```

Uptime starts again at every boot, so the pair (boot, uptime) orders events across
resets without a wall clock. Once Chapter 18's SNTP has set the clock, a `Boot` event
could carry the wall time too. postcard writes integers as varints, so a typical event
takes 4 to 6 bytes, and 12 to 16 with the item's header.

Appending and reading are the queue's `push` and `iter`:

```rust
/// Appends `event` to the log in `queue`; when the log is full, its oldest
/// page of events makes room.
pub async fn append<S: NorFlash, C: CacheImpl<()>>(
    queue: &mut QueueStorage<S, C>,
    event: &Stamped,
) -> Result<(), StoreError<S::Error>> {
    let mut buf = [0; STAMPED_LEN];
    queue.push(event.encode(&mut buf)?, true).await?;
    Ok(())
}

/// Calls `each` with every event in `queue`, oldest first, and returns how
/// many there were. An entry that does not decode is skipped and counted.
pub async fn for_each<S: NorFlash, C: CacheImpl<()>>(
    queue: &mut QueueStorage<S, C>,
    mut each: impl FnMut(Stamped),
) -> Result<Count, StoreError<S::Error>> {
    let mut buf = [0; BUFFER_LEN];
    let mut count = Count::default();
    let mut entries = queue.iter().await?;
    while let Some(entry) = entries.next(&mut buf).await? {
        match Stamped::decode(&entry) {
            Ok(event) => {
                count.events += 1;
                each(event);
            }
            Err(_) => count.unreadable += 1,
        }
    }
    Ok(count)
}

/// What [`for_each`] went through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    pub events: usize,
    pub unreadable: usize,
}
```

The `true` passed to `push` allows it to drop the oldest page when the log is full. A
log that refuses new events when full keeps the oldest and loses the newest, which is
the wrong way round for a device whose latest trouble is what you want to know about.
Reading skips any entry that does not decode and counts it, and the count is printed:
a log that says "0 unreadable" is a small piece of evidence that it works.

`ch21_event_log` stamps events with the current boot and uptime:

```rust
/// `event` as it happened now, in boot `boot`.
fn stamped(boot: u32, event: Event) -> Stamped {
    let uptime_ms = u32::try_from(Instant::now().as_millis()).unwrap_or(u32::MAX);
    Stamped {
        boot,
        uptime_ms,
        event,
    }
}
```

On its first boot it appends a few events a quarter of a second apart and resets
itself:

```rust
let boot = storage.count_boot().await?;
storage
    .append(&stamped(boot, Event::Boot(reset::last())))
    .await?;
if boot == 1 {
    for event in [
        Event::AlarmRaised(3150),
        Event::AlarmCleared,
        Event::LinkLost,
        Event::LinkBack,
    ] {
        Timer::after_millis(250).await;
        storage.append(&stamped(boot, event)).await?;
    }
    println!("log: boot 1 wrote its events, resetting");
    esp_hal::system::software_reset();
}
```

On the second boot it lists the log, then appends 8,000 more events to see what a full
log does:

```rust
let count = storage
    .for_each_event(|event| println!("log: {event}"))
    .await?;
println!(
    "log: {} events, {} unreadable",
    count.events, count.unreadable
);
```

```rust
let start = Instant::now();
for n in 0..FILL {
    let event = if n % 2 == 0 {
        Event::LinkLost
    } else {
        Event::LinkBack
    };
    storage.append(&stamped(boot, event)).await?;
}
println!(
    "log: {FILL} more events in {} ms",
    start.elapsed().as_millis()
);
let mut first = None;
let mut last = None;
let count = storage
    .for_each_event(|event| {
        first.get_or_insert(event);
        last = Some(event);
    })
    .await?;
println!("log: {} events kept", count.events);
if let (Some(first), Some(last)) = (first, last) {
    println!("log: oldest {first}");
    println!("log: newest {last}");
}
```

The run on the S3:

```text
log: boot 1 wrote its events, resetting
log: boot 1 at 0.00 s: boot (PowerOn)
log: boot 1 at 0.25 s: alarm at 31.50 C
log: boot 1 at 0.50 s: alarm cleared
log: boot 1 at 0.75 s: network lost
log: boot 1 at 1.00 s: network back
log: boot 2 at 0.00 s: boot (Software)
log: 6 events, 0 unreadable
log: 8000 more events in 8838 ms
log: 3926 events kept
log: oldest boot 2 at 4.55 s: network lost
log: newest boot 2 at 8.84 s: network back
log: done
```

The first boot's events survived the reset with their times. Then 8,000 events met a
log of twelve sectors, about 330 events each, and the log kept the newest 3,926: the
oldest pages, with both boots' events on them, made room. Appending took 1.1 ms an
event on average, because a queue without a cache reads its pages to find where the
next item goes. `sequential-storage`'s caches keep page states and pointers in RAM and
cut those reads by more than half; Exercise 1 adds one.

## Pulling the plug

`sequential-storage`'s README promises that a power cut cannot corrupt the store. A
promise like that deserves a test, and it gets two: one on the host that cuts the power
after every single flash operation of a save, and one in the emulator that cuts it in
the middle of the real firmware.

### On the host, after every operation

The host tests give `sequential-storage` a flash chip made of a `Vec<u8>`. It behaves as
NOR flash does, with the flash driver's sizes, and can lose its power after a set
number of operations:

```rust
/// NOR flash in RAM, with esp-hal's flash sizes: 4-byte words, 4 KiB sectors.
/// Programming can only clear bits, erasing sets a sector to ones, and with
/// `cut_after` set the power goes after that many operations: the operation
/// that would exceed it fails and writes nothing more.
#[derive(Clone)]
struct RamFlash {
    bytes: Vec<u8>,
    cut_after: Option<usize>,
    operations: usize,
    erases: usize,
}

#[derive(Debug, PartialEq)]
struct PowerCut;

impl NorFlashError for PowerCut {
    fn kind(&self) -> NorFlashErrorKind {
        NorFlashErrorKind::Other
    }
}

impl RamFlash {
    fn erased(sectors: usize) -> Self {
        Self {
            bytes: vec![0xff; sectors * 4096],
            cut_after: None,
            operations: 0,
            erases: 0,
        }
    }

    /// Counts one operation, or reports that the power is gone.
    fn operate(&mut self) -> Result<(), PowerCut> {
        if self.cut_after.is_some_and(|cut| self.operations >= cut) {
            return Err(PowerCut);
        }
        self.operations += 1;
        Ok(())
    }
}

impl ErrorType for RamFlash {
    type Error = PowerCut;
}

impl ReadNorFlash for RamFlash {
    const READ_SIZE: usize = 4;

    async fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), PowerCut> {
        let start = offset as usize;
        bytes.copy_from_slice(&self.bytes[start..start + bytes.len()]);
        Ok(())
    }

    fn capacity(&self) -> usize {
        self.bytes.len()
    }
}

impl NorFlash for RamFlash {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = 4096;

    async fn erase(&mut self, from: u32, to: u32) -> Result<(), PowerCut> {
        for sector in (from..to).step_by(Self::ERASE_SIZE) {
            self.operate()?;
            self.erases += 1;
            let start = sector as usize;
            self.bytes[start..start + Self::ERASE_SIZE].fill(0xff);
        }
        Ok(())
    }

    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), PowerCut> {
        for (i, word) in bytes.chunks(Self::WRITE_SIZE).enumerate() {
            self.operate()?;
            let start = offset as usize + i * Self::WRITE_SIZE;
            for (cell, byte) in self.bytes[start..].iter_mut().zip(word) {
                *cell &= byte;
            }
        }
        Ok(())
    }
}

impl MultiwriteNorFlash for RamFlash {}
```

Programming ANDs into what is there, and erasing sets ones, so the model is as
unforgiving as the chip. The test fills a two-page map until the next save has to
erase a page, the most dangerous save there is. Then it repeats that save from the
same starting point, cutting the power after zero operations, then one, then two, until
the save completes. After each cut the power comes back: the next load must find the
old settings or the new ones, and a save after it must work:

```rust
#[test]
fn a_save_cut_short_at_any_point_leaves_the_old_settings_or_the_new() {
    // Fill a two-page map, one brightness after another, until the next save
    // has to erase the oldest page.
    let brightness = |n: u32| Settings {
        brightness: 5 + u8::try_from(n % 96).unwrap(),
        ..Settings::default()
    };
    let mut flash = RamFlash::erased(2);
    let mut saved = 0;
    let (full, old) = loop {
        let before = flash.clone();
        let erases = flash.erases;
        block_on(store::save_settings(
            &mut map(&mut flash),
            &brightness(saved),
        ))
        .unwrap();
        if flash.erases > erases {
            break (before, brightness(saved - 1));
        }
        saved += 1;
    };
    let new = Settings {
        alarm_high: 2600,
        ..Settings::default()
    };

    // Cut the power after 0, 1, 2 ... operations of that save, until it ends.
    let mut cuts = 0;
    for cut in 0.. {
        let mut flash = full.clone();
        flash.cut_after = Some(flash.operations + cut);
        let saved = block_on(store::save_settings(&mut map(&mut flash), &new));

        // Power comes back: the next boot loads, and can save again.
        flash.cut_after = None;
        let loaded = block_on(store::load_settings(&mut map(&mut flash))).unwrap();
        if saved.is_ok() {
            assert_eq!(loaded.settings, new, "the save finished: the new settings");
            break;
        }
        assert!(
            loaded.settings == old || loaded.settings == new,
            "cut after {cut} operations: {:?}",
            loaded.settings
        );
        block_on(store::save_settings(&mut map(&mut flash), &new)).unwrap();
        let after = block_on(store::load_settings(&mut map(&mut flash))).unwrap();
        assert_eq!(after.settings, new, "cut after {cut}: saving works again");
        cuts += 1;
    }
    assert!(cuts > 5, "the save erased a page ({cuts} operations)");
}
```

The map takes 255 saves to fill its first page, and the save that erases has 11
operations to cut. Every cut leaves the old or the new settings, never a mix and never
an error. A second test fills a four-page log with 2,000 events and checks that the
newest is kept, in order and without gaps:

```rust
#[test]
fn a_full_log_drops_its_oldest_events() {
    let mut flash = RamFlash::erased(4);
    block_on(async {
        for uptime_ms in 0..2000 {
            let event = Stamped {
                boot: 1,
                uptime_ms,
                event: Event::Boot(ResetKind::PowerOn),
            };
            store::append(&mut queue(&mut flash), &event).await.unwrap();
        }
        let mut times = Vec::new();
        let count =
            store::for_each(&mut queue(&mut flash), |e| times.push(e.uptime_ms))
                .await
                .unwrap();
        assert_eq!(count.unreadable, 0);
        assert!(count.events < 2000, "some were dropped: {count:?}");
        assert_eq!(times.last(), Some(&1999), "the newest is kept");
        assert!(
            times.windows(2).all(|w| w[0] + 1 == w[1]),
            "in order, no gaps"
        );
    });
}
```

### In the emulator, at any moment

The host tests prove the layout; the emulator proves the firmware. That includes
esp-hal's flash driver, the ROM routines it calls, the partition table, and the boot
after the cut. For that, the harness needs two new things. `Sim::power_off` switches
the chip off wherever it is and returns what the flash holds:

```rust
/// Cuts the power, wherever the firmware is: in the middle of a flash write,
/// if the run stopped there. What the flash holds afterwards is what a board
/// would keep; boot from it with [`SimBuilder::flash`].
#[must_use]
pub fn power_off(self) -> FlashImage {
    FlashImage::new(self.machine.power_off())
}
```

And `SimBuilder::flash` boots a new chip from it, in place of the firmware's image:

```rust
/// Boots from `flash`, which [`Sim::power_off`] returned, in place of the
/// firmware's image: what the firmware stored is still there. The flash size
/// must be the same as the run that made it.
#[must_use]
pub fn flash(mut self, flash: FlashImage) -> Self {
    self.flash = Some(flash);
    self
}

/// Puts `card` in the S3's SD slot, on the pins the firmware routes the slot's
/// clock to, as `--sd-rw` does (Chapter 21).
#[must_use]
pub fn sd_card(mut self, card: &SdCard) -> Self {
    self.sd_card = Some(card.clone());
    self
}
```

```rust
/// The flash chip's contents when the power went off: the bootloader, the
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
```

The emulated chip writes to its model of the flash chip directly, so the image holds
everything that was written, up to the instruction at which the run stopped. Nothing
runs between the cut and the reading: no reset, and no instruction more, on either
chip. `power_off` takes the image from esp32sim's `Machine::flash_image`, the same
reading `--flash-file` saves at the end of a run.

The first test switches the power off right after a save and boots again:

```rust
#[test]
fn settings_survive_the_power_going_off() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch21-storage", "ch21_settings")?;
        let mut sim = Sim::boot(&firmware, Board::None)?;
        sim.run_until_console("settings: saved", Duration::from_secs(5))?;
        let flash = sim.power_off();

        let mut sim = Sim::builder(&firmware).flash(flash).boot()?;
        sim.run_until_console("settings: done", Duration::from_secs(5))?;
        let console = sim.program_lines();
        assert!(
            console.contains(&"settings: boot 2, after PowerOn".to_owned()),
            "{chip}: the boot counter survived: {console:?}"
        );
        assert!(
            console.contains(&SAVED.to_owned()),
            "{chip}: the settings survived: {console:?}"
        );
    }
    Ok(())
}
```

The second one does what the host test did, in emulated time. It runs to the reset
that follows the save, then boots fresh chips and cuts their power at 45 moments 4 µs
apart, from that reset back 176 µs, to before the save of about 90 µs began:

```rust
/// The power goes off at moments around the save, 4 microseconds apart, from the
/// reset that follows it back to before it began (a save takes about 90 us in
/// esp32sim). Each time, the next boot finds the settings from before the save
/// or from after it, and nothing to repair.
#[test]
fn a_power_cut_during_a_save_keeps_the_old_settings_or_the_new() -> Result<(), SimError>
{
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch21-storage", "ch21_settings")?;
        let mut sim = Sim::boot(&firmware, Board::None)?;
        let reset =
            sim.run_until_console("settings: resetting", Duration::from_secs(5))?;

        let (mut old, mut new) = (0, 0);
        for step in 0..45 {
            let cut = reset - Duration::from_micros(4 * step);
            let mut sim = Sim::boot(&firmware, Board::None)?;
            sim.run_for(cut)?;
            let flash = sim.power_off();

            let mut sim = Sim::builder(&firmware).flash(flash).boot()?;
            sim.run_until_console("settings: done", Duration::from_secs(5))?;
            let console = sim.program_lines();
            match console.get(1).map(String::as_str) {
                Some(SAVED) => new += 1,
                Some(NOTHING) => old += 1,
                other => panic!("{chip}: cut at {cut:?}, found {other:?}"),
            }
            assert!(
                !console.iter().any(|line| line.contains("out of range")),
                "{chip}: cut at {cut:?}, nothing to repair: {console:?}"
            );
        }
        // Some cuts fell before the save was done, some after.
        assert!(old > 0 && new > 0, "{chip}: {old} old, {new} new");
    }
    Ok(())
}
```

Each step boots a chip, runs it for 2.2 s of emulated time and boots it again, so the
test takes about 20 seconds per chip. It found the old settings after the earliest
cuts and the new ones after the latest, on both chips, and never anything else: no
unreadable record, no repaired field, no error.

The third test cuts the power while the second boot fills the log, 50 ms and 333 ms
into the fill, and checks that the third boot reads every event in order, with no
unreadable entry:

```rust
/// The power goes off while the second boot fills the log. The third boot reads
/// every event that was written, in order, and none of them is damaged.
#[test]
fn a_power_cut_while_the_log_fills_damages_no_event() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch21-storage", "ch21_event_log")?;
        for fill_ms in [50, 333] {
            let mut sim = Sim::boot(&firmware, Board::None)?;
            let filling =
                sim.run_until_console("log: 6 events", Duration::from_secs(5))?;
            sim.run_for(filling + Duration::from_millis(fill_ms) - sim.now())?;
            let flash = sim.power_off();

            let mut sim = Sim::builder(&firmware).flash(flash).boot()?;
            sim.run_until_console("unreadable", Duration::from_secs(10))?;
            let console = sim.program_lines();
            let count = console
                .iter()
                .rev()
                .find(|line| line.ends_with("unreadable"))
                .map_or("", String::as_str);
            assert!(
                count.ends_with(", 0 unreadable"),
                "{chip}: cut {fill_ms} ms into the fill: {count}"
            );
            let events: Vec<_> = console
                .iter()
                .filter(|line| line.starts_with("log: boot "))
                .collect();
            assert!(events.len() > 7, "{chip}: some of the fill was kept");
            assert_eq!(
                events.last().map(|line| line.as_str()),
                Some("log: boot 3 at 0.00 s: boot (PowerOn)"),
                "{chip}: the third boot is the newest event"
            );
            let uptimes: Vec<f64> = events
                .iter()
                .filter(|line| line.starts_with("log: boot 2 "))
                .filter_map(|line| line.split(' ').nth(4))
                .filter_map(|seconds| seconds.parse().ok())
                .collect();
            assert!(
                uptimes.windows(2).all(|pair| pair[0] <= pair[1]),
                "{chip}: the second boot's events are in order"
            );
        }
    }
    Ok(())
}
```

> [!NOTE]
> **Emulator:** esp32sim carries out an erase or a program command at once. A cut in
> the emulator falls between two flash commands, never inside one. On a board, a cut
> during an erase can leave a sector neither erased nor intact, and a cut during
> programming can leave some bits of a word programmed and others not. The host
> test's flash does not model that either. `sequential-storage` is designed for it,
> with a CRC over every item and repairs of half-erased pages, but only a board with a
> switched supply can show it. The section "On a board" says how.

## SD cards on the S3

Flash is the right place for settings and a log of events. It is the wrong place for a
year of readings: a reading every ten seconds, as a 17-byte CSV line, is 53 MB a year,
more than the whole flash chip. An SD card holds gigabytes, costs little, and is read
by any laptop when you take it out. Its file system is FAT, which every operating
system understands.

An SD card is itself a small computer: a flash chip, a controller that maps blocks to
it, levels its wear and hides its erases. The host sees an array of 512-byte blocks.
There are two ways to talk to it. SPI mode needs four wires and any SPI peripheral.
SD mode uses a clock, a command line and one or four data lines, and is several times
faster. The ESP32-S3 has an SD host controller, SDMMC, that speaks SD mode with DMA.

Three layers make a file out of that:

1. **esp-hal's `sdmmc`** drives the controller: clock, commands, data transfers.
2. **The `sdio` crate** knows the SD protocol: it initializes the card, reads its
   registers and size, and reads and writes blocks. It implements the
   `block-device-driver` crate's async `BlockDevice` trait.
3. **`embedded-sdmmc`** reads the partition table on the card and the FAT file system
   in the partition, and offers directories and files.

### The slot

The controller has two slots. Each is a set of signals that the GPIO matrix routes to
any pins:

```rust
let Ok(host) = SdHostController::new(peripherals.SDHOST, Config::default()) else {
    println!("sd: the SDMMC host did not start");
    return;
};
let Ok(slot) = host.slot::<0>(SlotConfig::default()) else {
    println!("sd: slot 0 is taken");
    return;
};
let slot = slot
    .with_clk(peripherals.GPIO14)
    .with_cmd(peripherals.GPIO15)
    .with_data0(peripherals.GPIO2)
    .with_data1(peripherals.GPIO4)
    .with_data2(peripherals.GPIO12)
    .with_data3(peripherals.GPIO13)
    .into_async();
```

These are the pins the original ESP32 fixed for its SD slot. On the S3 the GPIO
matrix can route the signals to any pins, so use the ones your board's socket is wired
to. `into_async` makes the slot wait for transfers with interrupts instead of
spinning.

### The card

The `sdio` crate takes the slot, the clock rate to use once the card is identified, and
a delay for the pauses that initialization needs:

```rust
let start = Instant::now();
let card: BlockDevice<SdCard, _, _, 512> =
    match BlockDevice::new_sd_card(slot, CARD_HZ, Delay).await {
        Ok(card) => card,
        Err(error) => {
            println!("sd: no card: {error:?}");
            return;
        }
    };
println!("sd: card ready in {} us", start.elapsed().as_micros());
```

Initialization starts at 400 kHz, as the SD specification demands, asks the card for
its conditions, waits until it is ready, reads its identity and size, and then switches
to four data lines, if the slot and the card both have them, at the 20 MHz asked for.
In the emulator it takes 1.3 ms.

### Joining two block traits

`sdio`'s card is async; `embedded-sdmmc` 0.10 wants a blocking block device, whose
methods take `&self`. The adapter keeps the card in a `RefCell` and drives each read
or write to its end with `embassy_futures::block_on`:

```rust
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
```

The aligned buffer is there because the SDMMC's DMA wants 4-byte-aligned memory, which
`sdio` asks for in its trait (`Align = A4`). Blocking is acceptable here for the same
reason as with flash: a block takes tens of microseconds, and the program writes in
bursts. A program that writes a lot should keep the card in a task of its own. FAT also
wants the time for its directory entries, from a `TimeSource`; this program has no
network, so its files carry a fixed date:

```rust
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
```

### A file of readings

`VolumeManager` opens the first partition, its root directory, and a file:

```rust
let volumes = VolumeManager::new(Card::new(card), FixedClock);
let volume = match volumes.open_volume(VolumeIdx(0)) {
    Ok(volume) => volume,
    Err(error) => {
        println!("sd: no FAT volume: {error:?}");
        return;
    }
};
let Ok(root) = volume.open_root_dir() else {
    println!("sd: no root directory");
    return;
};
let file =
    match root.open_file_in_dir("READINGS.CSV", Mode::ReadWriteCreateOrAppend) {
        Ok(file) => file,
        Err(error) => {
            println!("sd: cannot open READINGS.CSV: {error:?}");
            return;
        }
    };
if file.length() == 0 && file.write(csv::HEADER.as_bytes()).is_err() {
    println!("sd: cannot write the header");
    return;
}
```

`ReadWriteCreateOrAppend` creates the file or appends to it, so readings from several
runs end up in one file, with one header. Names are FAT's short names: eight characters,
a dot, three characters, upper case. The program then writes ten readings a second
apart, as lines from the logic crate:

```rust
// Ten readings a second apart, from a sensor this program pretends to
// have: 21.50 C rising by 0.05 C, humidity falling by 0.20 %.
for n in 0..10u16 {
    Timer::after_secs(1).await;
    let uptime = u32::try_from(Instant::now().as_millis()).unwrap_or(u32::MAX);
    let line = csv::line(uptime, 2150 + 5 * n.cast_signed(), 4520 - 20 * n);
    if let Err(error) = file.write(line.as_bytes()) {
        println!("sd: write failed: {error:?}");
        return;
    }
}
```

A CSV line is the simplest format a spreadsheet opens, and the logic crate builds one
without a heap, in a `heapless::String`:

```rust
/// One reading as a line: uptime in milliseconds, then the temperature and
/// the relative humidity with two decimals.
#[must_use]
pub fn line(uptime_ms: u32, centi_celsius: i16, centi_humidity: u16) -> String<40> {
    let mut line = String::new();
    // 10 + 7 + 7 digits and signs, two commas and a newline fit in 40 bytes.
    let _ = writeln!(
        line,
        "{uptime_ms},{},{}",
        Centi::from(centi_celsius),
        Centi::from(centi_humidity)
    );
    line
}
```

`write` buffers in `embedded-sdmmc`'s block cache. What reaches the card, and the
file's length in its directory entry, are only certain after `flush`, or when the file
is closed:

```rust
match file.flush() {
    Ok(()) => println!("sd: READINGS.CSV holds {} bytes", file.length()),
    Err(error) => println!("sd: flush failed: {error:?}"),
}
```

A `File` that is dropped closes itself, but ignores any error in doing so. Flush
explicitly when you need to know.

### A card on your computer

The card is a file on your computer: an image of the whole card, block 0 first. `lab-card`
makes one with a master boot record and a FAT16 volume. `embedded-sdmmc` needs both:
it reads the partition table in block 0 and does not accept a "superfloppy" card
formatted without one.

```rust
/// A blank card of `mib` MiB: a master boot record whose one partition holds a
/// FAT16 volume named LABMONITOR. FAT16 takes 16 to 2048 MiB here.
pub fn format(mib: usize) -> io::Result<Vec<u8>> {
    if !(16..=2048).contains(&mib) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{mib} MiB: a FAT16 card here has 16 to 2048"),
        ));
    }
    let mut image = vec![0; mib << 20];
    let blocks = image.len() / BLOCK;
    let start = u32::try_from(VOLUME_START).map_err(io::Error::other)?;
    let count = u32::try_from(blocks - VOLUME_START).map_err(io::Error::other)?;

    // The MBR: its first partition entry at byte 446, the signature at 510.
    let entry = &mut image[446..462];
    entry[4] = FAT16_LBA;
    entry[8..12].copy_from_slice(&start.to_le_bytes());
    entry[12..16].copy_from_slice(&count.to_le_bytes());
    image[510..512].copy_from_slice(&[0x55, 0xaa]);

    let options = FormatVolumeOptions::new()
        .fat_type(FatType::Fat16)
        .volume_label(*b"LABMONITOR ");
    fatfs::format_volume(Cursor::new(&mut image[VOLUME_START * BLOCK..]), options)?;
    Ok(image)
}
```

Make a card, run the program with it, and read the file back, all from the repository's
root:

```sh
(cd code/host && cargo run -q -p lab-card -- new ../firmware/target/card.img)
python3 tools/fw.py s3 run -p ch21-storage --bin ch21_sd_log -- \
  --sd-rw code/firmware/target/card.img --exit-on "sd: done" --max-seconds 15
(cd code/host && cargo run -q -p lab-card -- cat ../firmware/target/card.img READINGS.CSV)
```

The program prints:

```text
sd: card ready in 1301 us
sd: READINGS.CSV holds 198 bytes
sd: done
```

and `lab-card` shows the file a laptop would see:

```text
uptime_ms,celsius,humidity
1007,21.50,45.20
2007,21.55,45.00
3007,21.60,44.80
4007,21.65,44.60
5007,21.70,44.40
6007,21.75,44.20
7007,21.80,44.00
8007,21.85,43.80
9007,21.90,43.60
10007,21.95,43.40
```

`--sd-rw` writes through to the image file. `--sd` gives the firmware a copy-on-write
card instead: its writes succeed, and the file stays as it was, which is what
`run_examples.py` uses (its `sd-card` option). esp32sim puts the card on whichever slot
the firmware routes a clock to, so any pins work.

The emulated test does the same without files. The harness's `SdCard` is a card image
in memory that the test and the emulated slot share, as `SharedDevice` shares an I²C
device model:

```rust
#[test]
fn readings_on_the_sd_card_can_be_read_on_a_computer() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch21-storage", "ch21_sd_log")?;
    let blank = lab_card::format(32).map_err(|e| SimError::Setup(e.to_string()))?;
    let card = SdCard::new(blank);
    let mut sim = Sim::builder(&firmware).sd_card(&card).boot()?;
    sim.run_until_console("sd: done", Duration::from_secs(15))?;

    let file = lab_card::read(&card.image(), "READINGS.CSV")
        .map_err(|e| SimError::Setup(e.to_string()))?;
    let text = String::from_utf8(file).expect("the file is text");
    let mut lines = text.lines();
    assert_eq!(lines.next(), csv::HEADER.lines().next());
    let rows: Vec<Vec<&str>> = lines.map(|line| line.split(',').collect()).collect();
    assert_eq!(rows.len(), 10, "ten readings: {text}");
    for (n, row) in (0_u16..).zip(&rows) {
        let celsius = f64::from(2150 + 5 * n) / 100.0;
        let humidity = f64::from(4520 - 20 * n) / 100.0;
        assert_eq!(row[1], format!("{celsius:.2}"));
        assert_eq!(row[2], format!("{humidity:.2}"));
    }
    Ok(())
}
```

> [!NOTE]
> **S31:** esp-hal 1.3.0 has an SDMMC driver for the S31 as well, but esp32sim has no
> SD card model there, so on the S31 this section is for a board only.

> [!NOTE]
> **Emulator:** commands and data on the emulated S3's SD bus take no emulated time,
> and the card finishes programming at once (`--sd-prg-us` adds a busy time). A real
> card takes milliseconds for some writes, and much longer now and then, when its
> controller reorganizes its own flash.

## The Lab Monitor

In the capstone of Chapter 25, the settings and the log have one writer once the
tasks run: a keeper task, as in `ch21_settings`. The lab task hands it each change of
settings and each event worth logging over a channel, and the keeper saves or appends
them one at a time, so the lab task never waits for the flash. The panel, MQTT and
Chapter 19's configuration page never touch the flash: they send commands to the lab
task, which checks them first. The keeper shares the flash chip only with Chapter 23's
updater, behind a mutex, and waits while an update holds it. The capstone's settings
change one command at a time, not in a stream, so the keeper saves each change as it
comes; the quiet second of this chapter is for a control such as the slider.

Chapter 23 adds two application slots and their OTA data to the partition table, and
keeps its crash record in RTC memory rather than in flash. Chapter 25 adds one sector
for an update marker. The SD card stays in this chapter: the capstone logs to flash
only.

## On a board

- **Measure the erase.** Time a save that erases a page, on your module. Expect tens of
  milliseconds, during which the executor that runs the keeper runs nothing else
  (Chapter 22 moves time-critical work out of its way).
- **Cut the power for real.** Put the board on a supply you can switch from a script
  or a relay, have the firmware save in a loop, and cut the power at random moments a
  few hundred times. Count what the next boot finds. That is the test the emulator
  cannot do, because a cut inside an erase or a program command only happens on
  silicon.
- **Brown-outs.** A battery that sags during a write is the commonest power cut in the
  field. The ESP32's brown-out detector resets the chip, and the next boot's reason says
  so (`ResetKind::BrownOut` in the log).
- **Cards differ.** Test the cheapest card you can find, pull it out in the middle of a
  write, and put it back. Check the file on a laptop afterwards. Some cards need a
  slower clock, or pull-up resistors on the command and data lines that a socket
  board may not have.
- **Flash encryption.** With flash encryption on, `as_flash_region` refuses an encrypted
  partition, and data partitions should be encrypted too. That is a production topic
  beyond this book; `as_encrypted_flash_region` reads and writes such a partition, and
  esp-hal's `flash` documentation describes the rest.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with its 8 MB
> of flash, `ch21_flash` printed the same table and results as esp32sim, but erased a
> sector in 14,470 µs, against 5. `ch21_settings` went through the same three boots and
> found the same settings each time; a save took 330 µs against 26, since it erased
> nothing. `ch21_event_log`, which erases as it fills, took 24.1 s for its 8,000 events,
> against 3.8 s, and kept 2,919 of them where esp32sim kept 3,926. These runs used
> esp-hal 1.2.3 and the esp-storage crate, and the emulated figures beside them are from
> the same versions; with esp-hal 1.3's flash driver, which turns the cache off and on
> around every operation, esp32sim gives 26 µs, 92 µs and 8.8 s. `ch21_sd_log` found
> no card: the board's slot is not on the chapter's pins. Power cuts and brown-outs have
> not been tried.

## Common pitfalls

- **Writing without erasing.** Programming can only clear bits. Writing new bytes over
  old ones gives their AND, with no error.
- **Rewriting in place.** One sector rewritten once a minute is worn out in about 70
  days. Append, and erase whole pages in turn, as `sequential-storage` does.
- **Hard-coded offsets.** A partition moved in the CSV, and the firmware erases the
  wrong place. Find partitions by label.
- **No partition table in the image.** Without `--partition-table`, espflash writes its
  default table and `Storage::new` reports "no partition named settings". The book's
  tools pass the flag when a crate has a `partitions.csv`.
- **Canceling a write.** A `sequential-storage` future dropped halfway leaves work for
  the next operation, and the value may or may not have been stored. Never put a save
  inside a `select` with something that can win.
- **Changing a stored struct.** postcard keeps no field names. Add a variant to the
  record enum for a new layout; never reorder, change or remove one.
- **Trusting what you read.** Check every value you load from flash against its range
  and against the others, and say what you repaired.
- **Saving every change.** A slider sends dozens of values. Wait for a quiet moment, with
  a limit.
- **Writing while the other core runs.** With two cores running, a flash driver set to
  `MultiCoreStrategy::Error` refuses (`OtherCoreRunning`). The default, `AutoPark`,
  parks the other core instead.
- **Writing without erasing.** A partition region programs what you give it and erases
  nothing, and programming only clears bits: erase the sector first, or the bytes read
  back as the AND of old and new.
- **A card without a partition table.** `embedded-sdmmc` 0.10 reads an MBR in block 0
  and accepts FAT16 and FAT32 partitions only.
- **A file that was never flushed.** Until `flush` or `close`, the file's length on the
  card is the old one, and a card pulled out shows less than was written.
- **A flash file that is not the flash's size.** esp32sim refuses a `--flash-file`
  larger than `--flash-mb`, and pads a smaller one with erased bytes. Keep one file per
  program and flash size, and delete it to start from a fresh chip.

## Summary

- NOR flash reads anything, programs only ones to zeros, and erases 4 KiB sectors back
  to ones, each a limited number of times. Never rewrite in place.
- The partition table at `0x8000` divides the flash. A `partitions.csv` beside the
  crate, given to espflash with `--partition-table`, adds `settings` and `log`; the
  firmware finds them by label with `read_partition_table`.
- esp-hal's `Flash` reads, programs and erases the chip; a partition's region, from
  esp-bootloader-esp-idf, implements `embedded-storage`'s traits and confines a library
  to its partition. `BlockingAsync` gives the async traits that `sequential-storage`
  wants.
- `sequential-storage`'s map keeps settings and its queue keeps a log, by appending
  items with CRCs and erasing pages in turn. A power cut leaves the old value or the
  new one.
- Settings are a versioned postcard record: an enum with a variant per layout, converted
  to the newest with `From`, checked against their ranges on every load, and saved by
  one task a quiet second after the last change.
- The log holds events stamped with boot and uptime; when full, it drops the oldest
  page. Readings stay in RAM, or go to an SD card.
- `--flash-file` keeps the emulated flash from one run to the next, as a board keeps it
  through a power cut; `fw.py` writes the program just built on top, as `espflash
  flash` does, and leaves the data partitions alone.
- Power cuts are tested twice: on the host after every flash operation of a save, and
  in the emulator at moments 4 µs apart, with the harness's `power_off` and
  `SimBuilder::flash`.
- On the S3, esp-hal's `sdmmc`, the `sdio` crate and `embedded-sdmmc` write FAT files
  to an SD card. In the emulator the card is an image file (`--sd-rw`) or the harness's
  `SdCard`, and `lab-card` makes and reads it.

## Exercises

1. **A cached log.** Give the log a cache and measure how much faster 8,000 appends
   are.
   *Hint:* a cache must live as long as the queue's state is valid, so keep it in
   `Storage` rather than making one per call: `Cache::new(ArrayPageStates::<12>::new(),
   ArrayPagePointers::<12>::new(), Uncached)`. Build the `QueueStorage` with it and take
   it back afterwards with `destroy`, which returns the flash and the cache.

2. **Wi-Fi credentials in the settings.** Store Chapter 18's network name and
   passphrase in the map, so the Lab Monitor joins the network it was last given.
   *Hint:* a new key with its own record (`heapless::String<32>` and
   `heapless::String<64>` encode with postcard), not a third layout of `Settings`:
   values that change for different reasons belong under different keys. Write the
   host test for a device that has settings but no credentials yet, and try the
   upgrade on the command line: run the old `ch21_settings` with `--flash-file`, then
   the new one on the same file.

3. **The log on the configuration page.** Serve the last fifty events as JSON from
   Chapter 19's page, newest first.
   *Hint:* only the keeper may touch the flash, so the page sends a request over a
   channel and the keeper answers with a `heapless::Vec` of events. Reading 3,900
   events to keep the last fifty is fine on a request; think about why a cache would
   help.

4. **A file a day.** Write readings to one CSV file per day, named after the date, and
   keep the last 90 files.
   *Hint:* FAT short names allow `20261208.CSV`, and names in that form sort by date.
   `embedded-sdmmc`'s directories have `iterate_dir` to list the files and
   `delete_entry_in_dir` to delete one. The date comes from Chapter 18's wall clock; in
   a test, give the harness an `Air` with an `epoch`.

5. **A power cut during an SD write.** In an emulated test, cut the power while
   `ch21_sd_log` writes, then read the card with `lab-card`. What is in the file, and
   what is its length?
   *Hint:* stop the run with `run_for` a few milliseconds after a write, then read
   `card.image()`; the card keeps what was written even though the chip is gone. Compare
   a file that was flushed after each line with one that was not, and explain the
   difference with what `flush` writes.
