//! The flash chip, with one owner: Chapter 21's settings and log, Chapter 23's
//! OTA slots, and the update marker. esp-storage takes the `FLASH` peripheral
//! once, so every partition goes through this one value: the boot's, then,
//! behind a mutex, the keeper's and the updater's.

use core::fmt;

use ch21_storage_logic::store::{self, StoreError};
use ch21_storage_logic::{Loaded, Settings, Stamped};
use embassy_embedded_hal::adapter::BlockingAsync;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use esp_bootloader_esp_idf::partitions::{
    self, FlashRegion, NorFlashRegion, PARTITION_TABLE_MAX_LEN, PartitionEntry,
};
use esp_hal::peripherals::FLASH;
use esp_storage::FlashStorage;
use lab_core::Marker;
use sequential_storage::cache::{Cache, Uncached};
use sequential_storage::map::{MapConfig, MapStorage};
use sequential_storage::queue::{QueueConfig, QueueStorage};

/// The flash, for the tasks that share it.
pub type Shared = Mutex<CriticalSectionRawMutex, Flash>;

type Nor<'r, 'a> = BlockingAsync<NorFlashRegion<'r, 'a, 'static>>;
type NoCache<K> = Cache<Uncached, Uncached, Uncached, K>;

// ANCHOR: error
/// What can go wrong with the flash.
#[derive(Debug)]
pub enum FlashError {
    Partitions(partitions::Error),
    /// The partition table has no partition with this label.
    Missing(&'static str),
    /// The partition cannot hold a store.
    Layout(&'static str),
    Store(StoreError<partitions::Error>),
}

impl fmt::Display for FlashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Partitions(error) => write!(f, "partition: {error}"),
            Self::Missing(label) => write!(f, "no partition named {label}"),
            Self::Layout(label) => write!(f, "partition {label} cannot hold a store"),
            Self::Store(error) => write!(f, "{error}"),
        }
    }
}

impl core::error::Error for FlashError {}

impl From<partitions::Error> for FlashError {
    fn from(error: partitions::Error) -> Self {
        Self::Partitions(error)
    }
}

impl From<StoreError<partitions::Error>> for FlashError {
    fn from(error: StoreError<partitions::Error>) -> Self {
        Self::Store(error)
    }
}
// ANCHOR_END: error

// ANCHOR: flash
/// The flash chip and the Lab Monitor's three data partitions.
pub struct Flash {
    storage: FlashStorage<'static>,
    settings: PartitionEntry,
    log: PartitionEntry,
    marker: PartitionEntry,
}

impl Flash {
    /// Finds the data partitions by their labels. Everything runs on core 0,
    /// so a write has no other core to park (Chapter 22).
    pub fn new(flash: FLASH<'static>) -> Result<Self, FlashError> {
        let mut storage = FlashStorage::new(flash);
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        let table = partitions::read_partition_table(&mut storage, &mut table)?;
        let find = |label| {
            table
                .iter()
                .find(|entry| entry.label_as_str() == label)
                .ok_or(FlashError::Missing(label))
        };
        let (settings, log, marker) =
            (find("settings")?, find("log")?, find("marker")?);
        Ok(Self {
            storage,
            settings,
            log,
            marker,
        })
    }

    /// The chip itself, for the OTA slots.
    pub fn storage(&mut self) -> &mut FlashStorage<'static> {
        &mut self.storage
    }
    // ANCHOR_END: flash

    pub async fn load_settings(&mut self) -> Result<Loaded, FlashError> {
        let mut region = self.settings.as_flash_region(&mut self.storage);
        Ok(store::load_settings(&mut map(&mut region)?).await?)
    }

    pub async fn save_settings(
        &mut self,
        settings: &Settings,
    ) -> Result<(), FlashError> {
        let mut region = self.settings.as_flash_region(&mut self.storage);
        Ok(store::save_settings(&mut map(&mut region)?, settings).await?)
    }

    /// Counts this boot in the settings partition: the log's boot number,
    /// which a power cut does not reset as it resets RTC memory.
    pub async fn count_boot(&mut self) -> Result<u32, FlashError> {
        let mut region = self.settings.as_flash_region(&mut self.storage);
        Ok(store::count_boot(&mut map(&mut region)?).await?)
    }

    pub async fn append(&mut self, event: &Stamped) -> Result<(), FlashError> {
        let mut region = self.log.as_flash_region(&mut self.storage);
        Ok(store::append(&mut queue(&mut region)?, event).await?)
    }

    // ANCHOR: marker
    /// The marker an update left, if the sector holds one.
    pub fn marker(&mut self) -> Result<Option<Marker>, FlashError> {
        let mut bytes = [0; Marker::LEN];
        self.marker
            .as_flash_region(&mut self.storage)
            .read(0, &mut bytes)?;
        Ok(Marker::decode(&bytes))
    }

    /// Writes `marker`: esp-storage erases the sector, then programs it.
    pub fn set_marker(&mut self, marker: Marker) -> Result<(), FlashError> {
        let mut region = self.marker.as_flash_region(&mut self.storage);
        region.write(0, &marker.encode())?;
        Ok(())
    }

    /// Erases the marker: an erased sector holds none.
    pub fn clear_marker(&mut self) -> Result<(), FlashError> {
        let mut region = self.marker.as_flash_region(&mut self.storage);
        region.write(0, &[0xff; Marker::LEN])?;
        Ok(())
    }
    // ANCHOR_END: marker
}

fn map<'r, 'a>(
    region: &'r mut FlashRegion<'a, 'static>,
) -> Result<MapStorage<u8, Nor<'r, 'a>, NoCache<u8>>, FlashError> {
    let config = MapConfig::try_new(0..size(region, "settings")?)
        .map_err(|_| FlashError::Layout("settings"))?;
    let flash = BlockingAsync::new(region.as_nor_flash()?);
    Ok(MapStorage::new(flash, config, Cache::new_uncached()))
}

fn queue<'r, 'a>(
    region: &'r mut FlashRegion<'a, 'static>,
) -> Result<QueueStorage<Nor<'r, 'a>, NoCache<()>>, FlashError> {
    let config = QueueConfig::try_new(0..size(region, "log")?)
        .map_err(|_| FlashError::Layout("log"))?;
    let flash = BlockingAsync::new(region.as_nor_flash()?);
    Ok(QueueStorage::new(flash, config, Cache::new_uncached()))
}

fn size(
    region: &FlashRegion<'_, 'static>,
    label: &'static str,
) -> Result<u32, FlashError> {
    u32::try_from(region.partition_size()).map_err(|_| FlashError::Layout(label))
}
