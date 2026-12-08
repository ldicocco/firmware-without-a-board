//! The last hour of readings: the chart's points, in a buffer whose size is fixed
//! when the program is built (Chapter 8).

use heapless::Deque;

use crate::{Quantity, Readings};

// ANCHOR: history
/// An hour of the lab's minutes: the chart's width.
pub const HOUR: usize = 60;

/// The last `N` readings, oldest first. A new reading pushes the oldest out.
#[derive(Clone, Debug, Default)]
pub struct History<const N: usize> {
    readings: Deque<Readings, N>,
}

impl<const N: usize> History<N> {
    pub const fn new() -> Self {
        Self {
            readings: Deque::new(),
        }
    }

    pub fn push(&mut self, readings: Readings) {
        if self.readings.is_full() {
            self.readings.pop_front();
        }
        // There is room: the oldest just left if there was not.
        let _ = self.readings.push_back(readings);
    }

    /// Oldest first.
    pub fn iter(
        &self,
    ) -> impl DoubleEndedIterator<Item = &Readings> + ExactSizeIterator {
        self.readings.iter()
    }

    pub fn len(&self) -> usize {
        self.readings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.readings.is_empty()
    }

    pub fn latest(&self) -> Option<&Readings> {
        self.readings.back()
    }

    /// The lowest and the highest value of `quantity`, if there is any reading.
    pub fn span(&self, quantity: Quantity) -> Option<(i32, i32)> {
        self.iter().map(|r| r[quantity]).fold(None, |span, value| {
            let (low, high) = span.unwrap_or((value, value));
            Some((low.min(value), high.max(value)))
        })
    }
}
// ANCHOR_END: history

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Minute;

    fn at(minute: u32, temperature: i32) -> Readings {
        Readings::new(Minute(minute), [temperature, 0, 0, 0])
    }

    #[test]
    fn keeps_the_newest_n_oldest_first() {
        let mut history = History::<3>::new();
        (0..5).for_each(|m| history.push(at(m, 2000 + 10 * i32::try_from(m).unwrap())));
        let minutes: heapless::Vec<u32, 3> =
            history.iter().map(|r| r.minute.0).collect();
        assert_eq!(minutes, [2, 3, 4]);
        assert_eq!(history.latest().map(|r| r.minute), Some(Minute(4)));
        assert_eq!(history.span(Quantity::Temperature), Some((2020, 2040)));
    }

    #[test]
    fn an_empty_history_has_no_span() {
        assert_eq!(History::<4>::new().span(Quantity::Current), None);
    }
}
