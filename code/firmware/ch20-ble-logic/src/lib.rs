//! The chip-independent parts of Chapter 20: the Lab Monitor as a Bluetooth LE
//! peripheral. Readings in the Environmental Sensing service's formats, the
//! advertisement and the device's name, alarm limits that a client writes and
//! Chapter 21's checks accept or refuse, and a trouble-host GATT server with
//! the loop that serves it. The server runs on any HCI controller: esp-radio's
//! on the S3, and lab-central's virtual one in the tests on your computer.

#![no_std]

#[cfg(test)]
extern crate std;

pub mod advert;
pub mod ess;
pub mod limits;
pub mod server;

pub use ess::{Reading, Values};
pub use server::{Event, LabServer, ServeError, Shared, serve};
