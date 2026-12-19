//! The flash chip's two data partitions of the Lab Monitor: `settings`, a
//! sequential-storage map, and `log`, a sequential-storage queue. One value of
//! [`Storage`] owns the flash, so one task does every write.

use core::fmt;

use ch21_storage_logic::store::{self, Count, StoreError};
use ch21_storage_logic::{Loaded, Settings, Stamped};
use embassy_embedded_hal::adapter::BlockingAsync;
use esp_bootloader_esp_idf::partitions::{
    self, FlashRegion, FlashStorage, PARTITION_TABLE_MAX_LEN, PartitionEntry,
};
use esp_hal::flash::{self, Config, Flash};
use esp_hal::peripherals::FLASH;
use sequential_storage::cache::{Cache, Uncached};
use sequential_storage::map::{MapConfig, MapStorage};
use sequential_storage::queue::{QueueConfig, QueueStorage};

/// A partition through embedded-storage-async's traits: the flash driver
/// blocks while it reads, programs or erases, and `BlockingAsync` gives that
/// the async shape sequential-storage expects.
type Nor<'a> = BlockingAsync<FlashRegion<'a, 'static>>;

/// sequential-storage without a cache: nothing kept between two operations.
type NoCache<K> = Cache<Uncached, Uncached, Uncached, K>;

// ANCHOR: error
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
// ANCHOR_END: error

// ANCHOR: storage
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
    // ANCHOR_END: storage

    // ANCHOR: methods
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
// ANCHOR_END: methods

/// The partition's size in bytes, if it fits the 32-bit addresses
/// sequential-storage uses.
fn size(region: &FlashRegion<'_, 'static>) -> Option<u32> {
    u32::try_from(region.partition_size()).ok()
}
