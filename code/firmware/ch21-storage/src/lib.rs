//! Chapter 21's storage, shared by its programs: the flash chip's partitions,
//! the Lab Monitor's settings and event log in two of them, why the chip last
//! started, and on the S3 an SD card with a FAT file system.

#![no_std]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

pub mod reset;
#[cfg(feature = "s3")]
pub mod sd;
pub mod storage;

pub use storage::{Storage, StorageError};
