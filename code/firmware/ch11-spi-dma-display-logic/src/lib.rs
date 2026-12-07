//! The Lab Monitor's first screen, without the chip: where the title and the three
//! tiles go, what each tile shows, which tiles a new reading changes, a canvas to
//! draw a tile into before it goes on the wire, and a wrapper that counts what an
//! SPI device sends (Chapter 11).
//!
//! Everything here draws on any `embedded-graphics` target, so it builds for the
//! host and for both chips, and `cargo test -p ch11-spi-dma-display-logic` checks
//! the screen's pixels on your computer.

#![cfg_attr(not(test), no_std)]

mod canvas;
mod screen;
mod traffic;

pub use canvas::Canvas;
pub use screen::{Layout, Tile, TileView, Title, Values, changed_tiles, palette};
pub use traffic::{BusCounter, CountingDevice, Traffic};
