//! What the status ring shows: the Lab Monitor's state as a color, and the knob's
//! page as a lit segment.

use ch06_sensor_pipeline_logic::{Temperature, Threshold};
use core::fmt;

use crate::{Lightness, Rgb};

// ANCHOR: status
/// The Lab Monitor at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Below the alarm, with room to spare.
    Normal,
    /// Within a degree of raising the alarm.
    Warning,
    /// The alarm is raised.
    Alarm,
}

impl Status {
    /// How close to the alarm a reading may come before the status says so.
    pub const WARNING_MARGIN: Temperature = Temperature::from_centi(100);

    /// The status for the latest filtered value, with the threshold already updated.
    pub fn of(value: Temperature, threshold: &Threshold) -> Status {
        let warn_from = threshold.raise_above().centi() - Self::WARNING_MARGIN.centi();
        if threshold.is_raised() {
            Status::Alarm
        } else if value.centi() >= warn_from {
            Status::Warning
        } else {
            Status::Normal
        }
    }

    pub const fn color(self) -> Rgb {
        match self {
            Status::Normal => Rgb::GREEN,
            Status::Warning => Rgb::AMBER,
            Status::Alarm => Rgb::RED,
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Normal => "normal",
            Status::Warning => "warning",
            Status::Alarm => "alarm",
        })
    }
}
// ANCHOR_END: status

// ANCHOR: page
/// The pages the knob steps through, one detent each, round and round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Readings,
    Alarms,
    Network,
    Settings,
}

impl Page {
    pub const ALL: [Page; 4] =
        [Page::Readings, Page::Alarms, Page::Network, Page::Settings];

    /// The page `detents` steps from the first, either way round.
    pub fn after(detents: i32) -> Page {
        let len = i32::try_from(Self::ALL.len()).unwrap_or(1);
        let index = usize::try_from(detents.rem_euclid(len)).unwrap_or(0);
        Self::ALL[index]
    }

    /// The page's place on the ring: 0 at the top.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&page| page == self).unwrap_or(0)
    }
}

impl fmt::Display for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Page::Readings => "readings",
            Page::Alarms => "alarms",
            Page::Network => "network",
            Page::Settings => "settings",
        })
    }
}
// ANCHOR_END: page

// ANCHOR: ring
/// The LEDs on the ring.
pub const RING_LEDS: usize = 12;

/// The ring for a page and a status: the page's quarter of the ring in the status
/// color at `lightness`, the other three quarters in the same color, dimmer.
pub fn ring(page: Page, status: Status, lightness: Lightness) -> [Rgb; RING_LEDS] {
    let per_page = RING_LEDS / Page::ALL.len();
    let segment = page.index() * per_page..(page.index() + 1) * per_page;
    let background =
        Lightness::new(lightness.percent() * 2 / 5).unwrap_or(Lightness::OFF);
    core::array::from_fn(|led| {
        let shown = if segment.contains(&led) {
            lightness
        } else {
            background
        };
        status.color().dimmed(shown)
    })
}
// ANCHOR_END: ring

// ANCHOR: chain
/// Where each LED of the `atech14` knob's chain sits on its ring, counted
/// counter-clockwise from 12 o'clock. The Knob V1.1 interleaves its chain: LEDs 0 to
/// 5 at every other position, 6 to 11 in the gaps.
pub const KNOB_CHAIN_POSITIONS: [usize; RING_LEDS] =
    [0, 2, 4, 6, 8, 10, 11, 1, 3, 5, 7, 9];

/// A ring given clockwise from 12 o'clock, in the order the knob's chain takes it.
pub fn in_chain_order(clockwise: &[Rgb; RING_LEDS]) -> [Rgb; RING_LEDS] {
    core::array::from_fn(|led| {
        let counter_clockwise = KNOB_CHAIN_POSITIONS[led];
        clockwise[(RING_LEDS - counter_clockwise) % RING_LEDS]
    })
}
// ANCHOR_END: chain

#[cfg(test)]
mod tests {
    use super::*;

    fn threshold() -> Threshold {
        Threshold::new(Temperature::from_centi(2800), Temperature::from_centi(2700))
            .expect("ordered")
    }

    #[test]
    fn the_status_follows_the_reading_and_the_alarm() {
        let mut t = threshold();
        let status = |t: &mut Threshold, centi| {
            let value = Temperature::from_centi(centi);
            t.update(value);
            Status::of(value, t)
        };
        assert_eq!(status(&mut t, 2650), Status::Normal);
        assert_eq!(status(&mut t, 2700), Status::Warning);
        assert_eq!(status(&mut t, 2850), Status::Alarm);
        // Raised until it falls below 27 °C, even through the warning band.
        assert_eq!(status(&mut t, 2750), Status::Alarm);
        assert_eq!(status(&mut t, 2690), Status::Normal);
    }

    #[test]
    fn the_knob_wraps_round_both_ways() {
        assert_eq!(Page::after(0), Page::Readings);
        assert_eq!(Page::after(5), Page::Alarms);
        assert_eq!(Page::after(-1), Page::Settings);
        assert_eq!(Page::after(-4), Page::Readings);
    }

    #[test]
    fn the_page_lights_its_quarter() {
        let leds = ring(Page::Network, Status::Normal, Lightness::FULL);
        assert_eq!(&leds[6..9], &[Rgb::GREEN; 3]);
        let dim = Rgb::GREEN.dimmed(Lightness::new(40).expect("in range"));
        assert!(leds[..6].iter().chain(&leds[9..]).all(|&led| led == dim));
    }

    #[test]
    fn the_chain_order_puts_each_color_in_its_place() {
        // One step clockwise from 12 o'clock is position 11 counter-clockwise,
        // where the chain's LED 6 sits.
        let mut clockwise = [Rgb::OFF; RING_LEDS];
        clockwise[1] = Rgb::RED;
        let chain = in_chain_order(&clockwise);
        assert_eq!(chain[6], Rgb::RED);
        assert_eq!(chain.iter().filter(|&&led| led == Rgb::RED).count(), 1);
        // 12 o'clock is the chain's first LED.
        clockwise[0] = Rgb::GREEN;
        assert_eq!(in_chain_order(&clockwise)[0], Rgb::GREEN);
    }

    #[test]
    fn off_is_dark() {
        let leds = ring(Page::Readings, Status::Alarm, Lightness::OFF);
        assert_eq!(leds, [Rgb::OFF; RING_LEDS]);
    }
}
