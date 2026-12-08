//! The byte layouts I²S moves through DMA, to and from samples.

// ANCHOR: frames
/// Writes `samples` into `out` as 16-bit stereo frames, the same sample in both
/// slots, little-endian, as I²S with `Data16Channel16` sends them. Stops at whichever
/// runs out first and returns the bytes written, always whole frames.
pub fn write_stereo16(
    samples: &mut impl Iterator<Item = i16>,
    out: &mut [u8],
) -> usize {
    let (frames, _) = out.as_chunks_mut::<4>();
    let written = frames
        .iter_mut()
        .zip(samples)
        .map(|(frame, sample)| {
            let [low, high] = sample.to_le_bytes();
            *frame = [low, high, low, high];
        })
        .count();
    written * 4
}

/// The samples of a microphone that sends 32-bit words, little-endian, with its
/// sample left-aligned in each: the top 16 bits are a 16-bit sample.
pub fn mic_samples32(bytes: &[u8]) -> impl Iterator<Item = i16> + '_ {
    let (words, _) = bytes.as_chunks::<4>();
    words
        .iter()
        .map(|&[_, _, low, high]| i16::from_le_bytes([low, high]))
}
// ANCHOR_END: frames

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_frames_carry_each_sample_twice() {
        let mut samples = [0x1234_i16, -2].into_iter();
        let mut out = [0_u8; 10];
        assert_eq!(write_stereo16(&mut samples, &mut out), 8);
        assert_eq!(out, [0x34, 0x12, 0x34, 0x12, 0xfe, 0xff, 0xfe, 0xff, 0, 0]);
    }

    #[test]
    fn writing_stops_at_whole_frames_and_keeps_the_rest_of_the_samples() {
        let mut samples = [1_i16, 2, 3].into_iter();
        let mut out = [0_u8; 6];
        assert_eq!(write_stereo16(&mut samples, &mut out), 4);
        assert_eq!(samples.next(), Some(2));
    }

    #[test]
    fn a_microphone_word_gives_its_top_half() {
        let word = (-1234_i32 << 16 | 0xabcd).to_le_bytes();
        assert_eq!(mic_samples32(&word).collect::<Vec<_>>(), [-1234]);
    }
}
