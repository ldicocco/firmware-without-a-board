//! A pulse counter's raw counts, turned into the detents a knob clicks through.

// ANCHOR: detents
/// Turns readings of a 16-bit pulse counter into detents. A quadrature encoder
/// decoded on every edge of both lines gives four counts per click. The knob's
/// position is kept in counts, and a detent is reported when the position passes
/// halfway to the next click, the same distance either way, so a knob that jitters
/// on a click reports nothing and no count is ever lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Detents {
    counts_per_detent: i64,
    last: i16,
    position: i64,
    reported: i64,
}

impl Detents {
    /// Starts from the counter's value now. `counts_per_detent` must be positive.
    pub fn new(counts_per_detent: i16, now: i16) -> Option<Self> {
        (counts_per_detent > 0).then(|| Self {
            counts_per_detent: i64::from(counts_per_detent),
            last: now,
            position: 0,
            reported: 0,
        })
    }

    /// Takes the counter's value now and returns the detents turned since the last
    /// call: positive one way, negative the other.
    ///
    /// The difference is taken with wrapping arithmetic, so a counter that rolls over
    /// from 32,767 to -32,768 between two readings costs nothing, as long as the knob
    /// turns fewer than 32,768 counts between them.
    pub fn update(&mut self, now: i16) -> i32 {
        self.position += i64::from(now.wrapping_sub(self.last));
        self.last = now;
        let nearest = nearest_click(self.position, self.counts_per_detent);
        let moved = nearest - self.reported;
        self.reported = nearest;
        i32::try_from(moved).unwrap_or(if moved > 0 { i32::MAX } else { i32::MIN })
    }
}

/// The click nearest to `position`, halfway rounding away from the start, so that
/// the knob reports a detent at the same distance whichever way it turns.
fn nearest_click(position: i64, per_click: i64) -> i64 {
    let clicks = (position.abs() + per_click / 2) / per_click;
    if position < 0 { -clicks } else { clicks }
}
// ANCHOR_END: detents

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn four_counts_make_a_detent_from_halfway() {
        let mut d = Detents::new(4, 0).expect("positive");
        assert_eq!(d.update(1), 0);
        assert_eq!(d.update(2), 1); // halfway to the first click
        assert_eq!(d.update(7), 1);
        assert_eq!(d.update(9), 0); // jitter around the second click
        assert_eq!(d.update(7), 0);
        assert_eq!(d.update(0), -2);
        assert_eq!(d.update(-1), 0);
        assert_eq!(d.update(-2), -1); // halfway the other way
    }

    #[test]
    fn the_counter_may_roll_over() {
        let mut d = Detents::new(4, i16::MAX - 1).expect("positive");
        assert_eq!(d.update(i16::MIN + 2), 1);
    }

    #[test]
    fn counts_per_detent_must_be_positive() {
        assert_eq!(Detents::new(0, 0), None);
        assert_eq!(Detents::new(-4, 0), None);
    }

    proptest! {
        #[test]
        fn no_count_is_lost(steps in prop::collection::vec(-200_i16..200, 0..50)) {
            let mut d = Detents::new(4, 0).expect("positive");
            let (mut counter, mut total, mut detents) = (0_i16, 0_i32, 0_i32);
            for step in steps {
                counter = counter.wrapping_add(step);
                total += i32::from(step);
                detents += d.update(counter);
            }
            // The detents reported are the position rounded to the nearest click.
            prop_assert_eq!(i64::from(detents), nearest_click(i64::from(total), 4));
        }
    }
}
