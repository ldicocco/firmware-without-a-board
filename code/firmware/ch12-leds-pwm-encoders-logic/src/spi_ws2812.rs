//! A WS2812 chain's bits as SPI bytes, for a chip with an SPI controller and no RMT.

use crate::Rgb;

// ANCHOR: spi
/// The SPI clock: 3.2 MHz, so that four SPI bits last one WS2812 bit, 1.25 µs.
pub const SPI_HZ: u32 = 3_200_000;

/// A zero is one SPI bit high and three low (312 ns high); a one is three high and
/// one low (937 ns high). Both are within the WS2812B's 150 ns of 400 and 800 ns.
const ZERO: u32 = 0b1000;
const ONE: u32 = 0b1110;

/// Each color byte becomes 32 SPI bits; an LED's three bytes become twelve.
pub const BYTES_PER_LED: usize = 12;

/// The low time that ends a frame, 300 µs, as zero bytes at 3.2 MHz.
pub const RESET_BYTES: usize = 120;

/// The bytes `leds` LEDs need, the reset included.
pub const fn encoded_len(leds: usize) -> usize {
    leds * BYTES_PER_LED + RESET_BYTES
}

/// Writes the SPI bytes for `colors` into `out`, green, red and blue for each LED,
/// and the reset after them. Returns how many bytes to send, or `None` if `out` is
/// too small.
pub fn encode(colors: &[Rgb], out: &mut [u8]) -> Option<usize> {
    let len = encoded_len(colors.len());
    let out = out.get_mut(..len)?;
    let (pixels, reset) = out.split_at_mut(colors.len() * BYTES_PER_LED);
    let bytes = colors.iter().flat_map(|c| [c.g, c.r, c.b]);
    for (chunk, byte) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(bytes) {
        let wire = (0..8)
            .rev()
            .map(|bit| if byte >> bit & 1 == 1 { ONE } else { ZERO })
            .fold(0_u32, |word, nibble| word << 4 | nibble);
        *chunk = wire.to_be_bytes();
    }
    reset.fill(0);
    Some(len)
}
// ANCHOR_END: spi

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Reads the colors back from the SPI bytes, as a WS2812 would: a nibble with
    /// more than one high bit is a one.
    fn decode(bytes: &[u8]) -> Vec<Rgb> {
        let color_bytes: Vec<u8> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| {
                let word = u32::from_be_bytes(*chunk);
                (0..8).rev().fold(0_u8, |byte, i| {
                    let nibble = word >> (i * 4) & 0xf;
                    byte << 1 | u8::from(nibble.count_ones() > 1)
                })
            })
            .collect();
        color_bytes
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[g, r, b]| Rgb::new(r, g, b))
            .collect()
    }

    #[test]
    fn one_led_by_hand() {
        let mut out = [0xff; encoded_len(1)];
        assert_eq!(encode(&[Rgb::new(0x00, 0xff, 0x01)], &mut out), Some(132));
        // Green 0xff: eight ones, 1110 each.
        assert_eq!(out[..4], [0xee; 4]);
        // Red 0x00: eight zeros, 1000 each.
        assert_eq!(out[4..8], [0x88; 4]);
        // Blue 0x01: seven zeros and a one.
        assert_eq!(out[8..12], [0x88, 0x88, 0x88, 0x8e]);
        // Then 300 µs low.
        assert!(out[12..].iter().all(|&b| b == 0));
    }

    #[test]
    fn a_buffer_too_small_is_refused() {
        let mut out = [0; encoded_len(2) - 1];
        assert_eq!(encode(&[Rgb::RED, Rgb::GREEN], &mut out), None);
    }

    proptest! {
        #[test]
        fn the_colors_come_back(colors in prop::collection::vec(any::<(u8, u8, u8)>(), 0..=16)) {
            let colors: Vec<Rgb> = colors.into_iter().map(|(r, g, b)| Rgb::new(r, g, b)).collect();
            let mut out = vec![0; encoded_len(colors.len())];
            let len = encode(&colors, &mut out).expect("sized to fit");
            prop_assert_eq!(decode(&out[..len - RESET_BYTES]), colors);
        }
    }
}
