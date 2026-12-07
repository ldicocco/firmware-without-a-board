// harness: emulate exit-on="ch03_blinky_button: done" max-seconds=6 args="--script code/firmware/ch03-pins/scripts/presses.txt" args-s3="--board atech14" args-s31="--board mosaico"
//! Chapter 3's program: a blinky and a button, both on plain GPIO.
//!
//! It checks the indicator pin, blinks it with `Delay` while glancing at the
//! button between delays, then polls the button in a loop that also keeps the
//! indicator blinking, debounces it, and reports each press.
//!
//! From the repository's root, on the ESP32-S3 (esp32sim's `atech14` board):
//!
//! ```text
//! tools/fw.py s3 run -p ch03-pins --bin ch03_blinky_button -- --board atech14 \
//!     --script code/firmware/ch03-pins/scripts/presses.txt \
//!     --exit-on "ch03_blinky_button: done" --max-seconds 6
//! ```
//!
//! On the ESP32-S31, the same with `s31` and `--board mosaico`.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::gpio::{
    AnyPin, DriveStrength, Flex, Input, InputConfig, Level, Output, OutputConfig, Pull,
};
use esp_hal::time::{Duration, Instant};
use esp_println::println;

// The application descriptor that ESP-IDF's second-stage bootloader looks
// for in every image.
esp_bootloader_esp_idf::esp_app_desc!();

// ANCHOR: board_s3
/// The ESP32-S3 on esp32sim's `atech14`, the Atech 14-port board.
#[cfg(feature = "s3")]
mod board {
    use esp_hal::gpio::{AnyPin, Level};
    use esp_hal::peripherals::Peripherals;

    pub const NAME: &str = "atech14";
    /// The board's LEDs are WS2812s, which need a timed bit stream rather
    /// than a level (Chapter 12), so the indicator is a pin the board model
    /// leaves unconnected. Watch it with esp32sim's `--vcd` or `--buslog`.
    pub const INDICATOR: &str = "GPIO 21, a free pin";
    /// Button 1 on GPIO 17 is active low: the pin reads low while pressed.
    pub const PRESSED: Level = Level::Low;

    /// The pins this program uses, taken out of the peripherals.
    pub struct Pins {
        pub indicator: AnyPin<'static>,
        pub button: AnyPin<'static>,
    }

    // ANCHOR: pins_from
    impl From<Peripherals> for Pins {
        fn from(peripherals: Peripherals) -> Self {
            Self {
                indicator: peripherals.GPIO21.into(),
                button: peripherals.GPIO17.into(),
            }
        }
    }
    // ANCHOR_END: pins_from
}
// ANCHOR_END: board_s3

// ANCHOR: board_s31
/// The ESP32-S31 on esp32sim's `mosaico`, Espressif's ESP-Mosaico v1.2.
#[cfg(feature = "s31")]
mod board {
    use esp_hal::gpio::{AnyPin, Level};
    use esp_hal::peripherals::Peripherals;

    pub const NAME: &str = "mosaico";
    /// The vibration motor runs while GPIO 8 is high.
    pub const INDICATOR: &str = "the motor on GPIO 8";
    /// The AI key on GPIO 7 is active low: the pin reads low while pressed.
    pub const PRESSED: Level = Level::Low;

    /// The pins this program uses, taken out of the peripherals.
    pub struct Pins {
        pub indicator: AnyPin<'static>,
        pub button: AnyPin<'static>,
    }

    impl From<Peripherals> for Pins {
        fn from(peripherals: Peripherals) -> Self {
            Self {
                indicator: peripherals.GPIO8.into(),
                button: peripherals.GPIO7.into(),
            }
        }
    }
}
// ANCHOR_END: board_s31

// ANCHOR: constants
/// How long the indicator stays on, and off, in both parts of the program.
const BLINK: Duration = Duration::from_millis(250);
/// How often the polling loop feeds the button's level to the debouncer.
const SAMPLE: Duration = Duration::from_millis(1);
/// Samples in a row that must disagree with the debounced state to change it.
const STABLE_SAMPLES: u8 = 5;
/// The polling loop ends when this many presses have been released.
const PRESSES: u32 = 3;
// ANCHOR_END: constants

// ANCHOR: read_back
/// Drives `pin` high, then low, and reads each level back through the pad's
/// input buffer. On a board, a pin shorted to ground or to the supply fails.
fn reads_back(pin: AnyPin<'_>, delay: &Delay) -> bool {
    let mut flex = Flex::new(pin);
    flex.set_input_enable(true);
    flex.set_output_enable(true);
    [Level::High, Level::Low].into_iter().all(|level| {
        flex.set_level(level);
        delay.delay_micros(1);
        flex.level() == level
    })
}
// ANCHOR_END: read_back

// ANCHOR: debouncer
/// A change of a debounced button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Pressed,
    Released,
}

/// Debounces a contact from regular samples: its state changes only after
/// `threshold` samples in a row disagree with it.
struct Debouncer {
    pressed: bool,
    run: u8,
    threshold: u8,
}

impl Debouncer {
    const fn new(threshold: u8) -> Self {
        Self {
            pressed: false,
            run: 0,
            threshold,
        }
    }

    /// Takes one sample; returns the change it completes, if any.
    fn update(&mut self, pressed: bool) -> Option<Edge> {
        if pressed == self.pressed {
            self.run = 0;
            return None;
        }
        self.run += 1;
        if self.run < self.threshold {
            return None;
        }
        self.run = 0;
        self.pressed = pressed;
        Some(if pressed {
            Edge::Pressed
        } else {
            Edge::Released
        })
    }
}
// ANCHOR_END: debouncer

// ANCHOR: periodic
/// A deadline that repeats every `period`: one per activity of a loop that
/// does several things.
struct Periodic {
    next: Instant,
    period: Duration,
}

impl Periodic {
    fn new(period: Duration) -> Self {
        Self {
            next: Instant::now() + period,
            period,
        }
    }

    /// Whether the deadline has passed; if it has, the next one is set.
    fn due(&mut self, now: Instant) -> bool {
        let due = now >= self.next;
        if due {
            self.next += self.period;
        }
        due
    }
}
// ANCHOR_END: periodic

#[esp_hal::main]
fn main() -> ! {
    // ANCHOR: init
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let mut pins = board::Pins::from(peripherals);
    // ANCHOR_END: init
    println!(
        "ch03_blinky_button on the {} ({})",
        esp_hal::chip!(),
        board::NAME
    );

    // ANCHOR: lend
    let delay = Delay::new();
    let state = if reads_back(pins.indicator.reborrow(), &delay) {
        "reads back"
    } else {
        "does not read back"
    };
    println!("indicator, {}: {state}", board::INDICATOR);
    // ANCHOR_END: lend

    // ANCHOR: drivers
    let output_config =
        OutputConfig::default().with_drive_strength(DriveStrength::_10mA);
    let mut indicator = Output::new(pins.indicator, Level::Low, output_config);
    let button = Input::new(pins.button, InputConfig::default().with_pull(Pull::Up));
    // ANCHOR_END: drivers

    // ANCHOR: blinky
    let start = Instant::now();
    let mut seen = 0;
    for _ in 0..6 {
        indicator.toggle();
        let level = indicator.output_level();
        println!("{:>5} ms  indicator {level:?}", start.elapsed().as_millis());
        delay.delay(BLINK);
        if button.level() == board::PRESSED {
            seen += 1;
        }
    }
    println!("blinky: saw the button pressed {seen} times");
    // ANCHOR_END: blinky

    // ANCHOR: poll
    let mut blink = Periodic::new(BLINK);
    let mut sample = Periodic::new(SAMPLE);
    let mut debouncer = Debouncer::new(STABLE_SAMPLES);
    let polling = Instant::now();
    let (mut passes, mut raw_presses, mut presses) = (0u32, 0u32, 0u32);
    let mut last = button.level();
    let mut pressed_at = polling;
    while presses < PRESSES || debouncer.pressed {
        passes += 1;
        let now = Instant::now();
        let level = button.level();
        if level != last && level == board::PRESSED {
            raw_presses += 1;
        }
        last = level;
        if blink.due(now) {
            indicator.toggle();
        }
        if !sample.due(now) {
            continue;
        }
        let at = (now - start).as_millis();
        match debouncer.update(level == board::PRESSED) {
            Some(Edge::Pressed) => {
                presses += 1;
                pressed_at = now;
                println!("{at:>5} ms  press {presses}");
            }
            Some(Edge::Released) => {
                let held = (now - pressed_at).as_millis();
                println!("{at:>5} ms  release {presses}, held {held} ms");
            }
            None => {}
        }
    }
    // ANCHOR_END: poll
    indicator.set_low();

    // ANCHOR: report
    let ms = polling.elapsed().as_millis();
    println!("polling: {passes} passes of the loop in {ms} ms");
    println!("polling: {raw_presses} presses seen raw, {presses} debounced");
    println!("ch03_blinky_button: done");
    // ANCHOR_END: report

    loop {
        delay.delay_millis(1000);
    }
}
