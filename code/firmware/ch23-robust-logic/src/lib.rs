//! The Lab Monitor's habits of a device that looks after itself (Chapter 23),
//! as logic that knows no chip:
//!
//! - `supervisor`: which tasks must report, how often, and whether the
//!   watchdog may be fed.
//! - `memory`: the crash record and the boot history, as words with a magic
//!   number and a checksum, for memory that survives a reset.
//! - `boot`: what the last run's end was, and whether this boot starts in safe
//!   mode.
//! - `image`: an application image checked as it arrives: its layout, its
//!   checksum, its SHA-256 and its app descriptor.
//! - `version` and `policy`: which offered image the device accepts.
//! - `slots`: what a boot does about an update on trial, since the bootloader
//!   does not roll back.
//! - `power`: the average current of a duty cycle, and what a battery gives.

#![no_std]

#[cfg(test)]
extern crate std;

pub mod boot;
pub mod image;
pub mod memory;
pub mod policy;
pub mod power;
pub mod slots;
pub mod supervisor;
pub mod version;

pub use boot::{Boot, LastEnd, Mode};
pub use image::{AppInfo, Checked, ImageCheck, ImageError};
pub use memory::{Cause, CrashRecord, Memory, Unreadable};
pub use policy::{Refusal, Running};
pub use slots::{AtBoot, SlotState};
pub use supervisor::{Stall, Supervisor, Task};
pub use version::Version;
