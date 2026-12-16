//! The store on a flash chip in RAM that behaves as NOR flash does, and that
//! can lose its power after any number of operations: settings survive a cut
//! at every point of a save, and the log keeps the newest events.

use ch21_storage_logic::store::{self, Count};
use ch21_storage_logic::{Event, Found, ResetKind, Settings, Stamped};
use embassy_futures::block_on;
use embedded_storage_async::nor_flash::{
    ErrorType, MultiwriteNorFlash, NorFlash, NorFlashError, NorFlashErrorKind,
    ReadNorFlash,
};
use sequential_storage::cache::{Cache, Uncached};
use sequential_storage::map::{MapConfig, MapStorage};
use sequential_storage::queue::{QueueConfig, QueueStorage};

// ANCHOR: ram_flash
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
// ANCHOR_END: ram_flash

/// sequential-storage without a cache, for a map's `u8` keys or a queue.
type NoCache<K> = Cache<Uncached, Uncached, Uncached, K>;

fn map(flash: &mut RamFlash) -> MapStorage<u8, &mut RamFlash, NoCache<u8>> {
    let len = u32::try_from(flash.capacity()).unwrap();
    MapStorage::new(flash, MapConfig::new(0..len), Cache::new_uncached())
}

fn queue(flash: &mut RamFlash) -> QueueStorage<&mut RamFlash, NoCache<()>> {
    let len = u32::try_from(flash.capacity()).unwrap();
    QueueStorage::new(flash, QueueConfig::new(0..len), Cache::new_uncached())
}

fn warm() -> Settings {
    Settings {
        alarm_high: 3500,
        ..Settings::default()
    }
}

#[test]
fn saved_settings_load_on_the_next_boot() {
    let mut flash = RamFlash::erased(4);
    block_on(async {
        let first = store::load_settings(&mut map(&mut flash)).await.unwrap();
        assert_eq!(first.found, Found::Nothing);
        store::save_settings(&mut map(&mut flash), &warm())
            .await
            .unwrap();
        let again = store::load_settings(&mut map(&mut flash)).await.unwrap();
        assert_eq!((again.found, again.settings), (Found::Version(2), warm()));
    });
}

// ANCHOR: power_cut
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
// ANCHOR_END: power_cut

#[test]
fn boots_are_counted_from_one() {
    let mut flash = RamFlash::erased(2);
    block_on(async {
        for expected in 1..=3 {
            assert_eq!(
                store::count_boot(&mut map(&mut flash)).await.unwrap(),
                expected
            );
        }
    });
}

// ANCHOR: log_full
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
// ANCHOR_END: log_full

#[test]
fn an_empty_log_has_no_events() {
    let mut flash = RamFlash::erased(2);
    let count = block_on(store::for_each(&mut queue(&mut flash), |_| {})).unwrap();
    assert_eq!(count, Count::default());
}
