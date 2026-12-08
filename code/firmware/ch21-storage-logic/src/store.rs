//! Settings and events in flash, through sequential-storage's map and queue.
//!
//! The functions take a map or a queue on any NOR flash with embedded-storage-
//! async's traits: the partitions of the chip's flash in the firmware, an array
//! in RAM in the tests. A map or a queue costs nothing to make: without a cache
//! it keeps no state of its own, so the firmware makes one for each operation.

use core::fmt;

use embedded_storage_async::nor_flash::NorFlash;
use sequential_storage::cache::CacheImpl;
use sequential_storage::map::MapStorage;
use sequential_storage::queue::QueueStorage;

use crate::event::{STAMPED_LEN, Stamped};
use crate::settings::{Loaded, RECORD_LEN, Settings};

// ANCHOR: keys
/// The map's keys. Values under a key never change their type: a new kind of
/// value gets a new key.
pub mod key {
    /// The settings record ([`super::Settings`], in a versioned layout).
    pub const SETTINGS: u8 = 1;
    /// How many times the firmware started, a `u32`.
    pub const BOOTS: u8 = 2;
}
// ANCHOR_END: keys

/// Room for the longest key and value in the map, rounded up to a flash word.
pub const BUFFER_LEN: usize = 32;

/// What can go wrong when settings or events are kept.
#[derive(Debug)]
pub enum StoreError<E> {
    /// The flash, or sequential-storage's use of it.
    Flash(sequential_storage::Error<E>),
    /// A value that postcard could not encode.
    Encode(postcard::Error),
}

impl<E> From<sequential_storage::Error<E>> for StoreError<E> {
    fn from(error: sequential_storage::Error<E>) -> Self {
        Self::Flash(error)
    }
}

impl<E> From<postcard::Error> for StoreError<E> {
    fn from(error: postcard::Error) -> Self {
        Self::Encode(error)
    }
}

impl<E: fmt::Display> fmt::Display for StoreError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flash(error) => write!(f, "flash: {error}"),
            Self::Encode(error) => write!(f, "encoding: {error}"),
        }
    }
}

impl<E: fmt::Display + fmt::Debug> core::error::Error for StoreError<E> {}

// ANCHOR: load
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
// ANCHOR_END: load

// ANCHOR: boots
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
// ANCHOR_END: boots

// ANCHOR: log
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
// ANCHOR_END: log
