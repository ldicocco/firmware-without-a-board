//! Chapter 13's chip-independent code: what an ADC reading means, how to clean it
//! up, how to make a tone, and how loud a block of samples is. The firmware only
//! moves samples in and out; everything here runs under `cargo test` on the host.

#![cfg_attr(not(test), no_std)]

pub mod filter;
pub mod frames;
pub mod level;
pub mod supply;
pub mod tone;

pub use filter::{Ema, Median3, Summary, Window};
pub use frames::{mic_samples32, write_stereo16};
pub use level::{Decibels, Level};
pub use supply::{
    BENCH_DIVIDER, BENCH_SUPPLY, Divider, Millivolts, Supply, SupplyState,
};
pub use tone::{Chime, Note, Oscillator, Sound, sine};
