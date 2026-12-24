//! Bounce buffers: a few blocks of lines in internal RAM that the RGB panel's DMA
//! reads in a circle, and the plan that says which lines of the framebuffer go into
//! a block each time the DMA has finished with it.

use crate::RgbTiming;

// ANCHOR: bounce
/// How the frame is cut for the bounce blocks: `blocks` blocks of `lines` lines each.
/// The frame's segments, `lines` lines each, take turns in the blocks: segment 0 in
/// block 0, segment 1 in block 1, and so on round the circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounce {
    pub lines: u16,
    pub blocks: u8,
}

impl Bounce {
    /// The most blocks a plan keeps track of.
    pub const MAX_BLOCKS: u8 = 4;

    /// The bytes one block takes, for rows of `line_bytes` bytes. A `const fn`, to
    /// size the static blocks, where `usize::from` cannot be called: `as` widens the
    /// `u16` instead, and loses nothing.
    pub const fn block_bytes(&self, line_bytes: usize) -> usize {
        self.lines as usize * line_bytes
    }

    /// How many segments a frame of `height` lines has, if the blocks divide it
    /// evenly: the circle of blocks must start again exactly where a frame starts.
    pub fn segments(&self, height: u16) -> Option<u16> {
        let segments = height.checked_div(self.lines)?;
        let fits = (1..=Self::MAX_BLOCKS).contains(&self.blocks)
            && height.is_multiple_of(self.lines)
            && segments.is_multiple_of(u16::from(self.blocks));
        fits.then_some(segments)
    }

    /// How long a refill may take: from the moment the DMA finishes a block until it
    /// comes back to it, it reads every other block, one line per line time.
    pub fn deadline_ns(&self, timing: &RgbTiming) -> u64 {
        let others = u64::from(self.blocks).saturating_sub(1);
        u64::from(self.lines) * others * timing.line_ns()
    }
}
// ANCHOR_END: bounce

// ANCHOR: refill
/// What to do now that the DMA has finished with a block: copy `segment` into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refill {
    pub block: u8,
    pub segment: u16,
    /// `segment` is the first of a frame: the moment to switch framebuffers.
    pub frame_start: bool,
    /// Blocks finished since the last call that this one never heard of: each
    /// shows its old lines once more, a tear `lines` lines high.
    pub missed: u8,
}

/// Keeps track of which segment each block holds, so the blocks stay in step with
/// the frame the panel scans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefillPlan {
    blocks: u8,
    segments: u16,
    holding: [u16; Bounce::MAX_BLOCKS as usize],
    next_done: u8,
}

impl RefillPlan {
    /// A plan for a frame of `height` lines, or `None` if `bounce` does not divide
    /// it evenly.
    pub fn new(bounce: Bounce, height: u16) -> Option<Self> {
        let segments = bounce.segments(height)?;
        Some(Self {
            blocks: bounce.blocks,
            segments,
            holding: [0, 1, 2, 3],
            next_done: 0,
        })
    }

    /// The segments the blocks must hold before the first frame: block `b` holds
    /// segment `b`.
    pub fn first_fill(&self) -> impl Iterator<Item = (u8, u16)> {
        (0..self.blocks).map(|block| (block, u16::from(block)))
    }

    /// The DMA has finished with `block`: the segment to copy into it, or `None` for a
    /// block the plan does not have.
    pub fn done(&mut self, block: u8) -> Option<Refill> {
        if block >= self.blocks {
            return None;
        }
        // Blocks that finished before this one without a call are past saving: the
        // DMA is reading them again. Move them on, so the plan stays in step.
        let mut missed = 0;
        while self.next_done != block {
            self.advance(self.next_done);
            self.next_done = (self.next_done + 1) % self.blocks;
            missed += 1;
        }
        let segment = self.advance(block);
        self.next_done = (block + 1) % self.blocks;
        Some(Refill {
            block,
            segment,
            frame_start: segment == 0,
            missed,
        })
    }

    /// The segment `block` holds next: the one `blocks` places further on.
    fn advance(&mut self, block: u8) -> u16 {
        let slot = &mut self.holding[usize::from(block)];
        *slot = (*slot + u16::from(self.blocks)) % self.segments;
        *slot
    }
}
// ANCHOR_END: refill

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const TWO: Bounce = Bounce {
        lines: 16,
        blocks: 2,
    };

    #[test]
    fn blocks_must_divide_the_frame() {
        assert_eq!(TWO.segments(480), Some(30));
        assert_eq!(Bounce { lines: 20, ..TWO }.segments(480), Some(24));
        assert_eq!(Bounce { lines: 32, ..TWO }.segments(480), None);
        assert_eq!(Bounce { lines: 0, ..TWO }.segments(480), None);
        assert_eq!(Bounce { blocks: 5, ..TWO }.segments(480), None);
        assert_eq!(Bounce { blocks: 0, ..TWO }.segments(480), None);
        assert_eq!(TWO.block_bytes(960), 15_360);
    }

    #[test]
    fn two_blocks_of_sixteen_lines_give_half_a_millisecond_to_refill() {
        assert_eq!(TWO.deadline_ns(&RgbTiming::WAVESHARE_LCD4B), 520_000);
        let four = Bounce {
            lines: 8,
            blocks: 4,
        };
        assert_eq!(four.deadline_ns(&RgbTiming::WAVESHARE_LCD4B), 780_000);
    }

    #[test]
    fn the_blocks_take_turns_through_the_frame() {
        let mut plan = RefillPlan::new(TWO, 480).expect("divides");
        assert_eq!(plan.first_fill().collect::<Vec<_>>(), [(0, 0), (1, 1)]);
        let segments: Vec<u16> = (0..30)
            .map(|n| plan.done(n % 2).expect("a block").segment)
            .collect();
        // Each block is refilled with the segment two further on, round the frame.
        assert_eq!(&segments[..4], &[2, 3, 4, 5]);
        assert_eq!(&segments[26..], &[28, 29, 0, 1]);
    }

    #[test]
    fn a_frame_starts_when_segment_zero_is_copied() {
        let mut plan = RefillPlan::new(TWO, 480).expect("divides");
        let starts: Vec<usize> = [0, 1]
            .into_iter()
            .cycle()
            .take(90)
            .enumerate()
            .filter(|&(_, block)| plan.done(block).expect("a block").frame_start)
            .map(|(n, _)| n)
            .collect();
        assert_eq!(starts, [28, 58, 88]);
    }

    #[test]
    fn a_missed_block_is_counted_and_the_plan_stays_in_step() {
        let mut plan = RefillPlan::new(TWO, 480).expect("divides");
        assert_eq!(plan.done(0).map(|refill| refill.segment), Some(2));
        // Block 1's end went by unnoticed; block 0 finishes again.
        let refill = plan.done(0).expect("a block");
        assert_eq!(refill.missed, 1);
        assert_eq!(refill.segment, 4);
        assert_eq!(
            plan.done(1),
            Some(Refill {
                block: 1,
                segment: 5,
                frame_start: false,
                missed: 0
            })
        );
        assert_eq!(plan.done(7), None);
    }

    proptest! {
        /// Whatever the layout, every segment is copied once a frame, in order.
        #[test]
        fn every_segment_once_a_frame(lines in 1_u16..=60, blocks in 1_u8..=4) {
            let bounce = Bounce { lines, blocks };
            if let (Some(segments), Some(mut plan)) =
                (bounce.segments(480), RefillPlan::new(bounce, 480))
            {
                // The DMA finishes the blocks in turn, round the circle.
                let copied: Vec<Option<u16>> = (0..blocks)
                    .cycle()
                    .take(usize::from(segments))
                    .map(|block| plan.done(block).map(|refill| refill.segment))
                    .collect();
                let mut expected: Vec<Option<u16>> = (0..segments).map(Some).collect();
                expected.rotate_left(usize::from(blocks));
                prop_assert_eq!(copied, expected);
            }
        }
    }
}
