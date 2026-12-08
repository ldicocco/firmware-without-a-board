//! The lab task: Chapter 17's bench, now behind a network. It takes a reading
//! each second and the network's commands at any time, and it publishes what
//! the programs send out: every reading, and the alarms and settings after
//! every change.

use core::future;

use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::pubsub::PubSubChannel;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Watch;
use embassy_time::{Duration, Instant, Ticker};
use esp_println::println;

use ch17_lab_model::{Bench, Command, LabState};
use ch18_wifi_logic::Reading;

/// The simulated lab's seed; the temperature alarm above 28 °C, armed.
pub const SEED: u32 = 18;
pub const LIMIT: i32 = 2800;
pub const ARMED: bool = true;

/// One reading a second.
pub const PERIOD: Duration = Duration::from_secs(1);

// ANCHOR: links
/// Commands from the network: the page's form, MQTT's `set/` topics.
pub static COMMANDS: Channel<CriticalSectionRawMutex, Command, 4> = Channel::new();
/// The alarms and settings. Each receiver sees the latest, and when it changes.
pub static STATE: Watch<CriticalSectionRawMutex, LabState, 4> = Watch::new();
/// Every reading, to each of up to 3 subscribers, with room for 4 that a
/// subscriber has not read; a slower one misses the oldest.
pub static READINGS: PubSubChannel<CriticalSectionRawMutex, Reading, 4, 3, 1> =
    PubSubChannel::new();
/// The lab has taken its last reading.
pub static LAST_READING: Signal<CriticalSectionRawMutex, ()> = Signal::new();
// ANCHOR_END: links

// ANCHOR: lab
/// Runs the lab for `readings` readings, then only takes commands.
#[embassy_executor::task]
pub async fn lab(readings: u32) {
    let mut bench = Bench::new(SEED, LIMIT, ARMED);
    let state = STATE.sender();
    state.send(bench.state());
    let publisher = READINGS.immediate_publisher();
    let mut ticker = Ticker::every(PERIOD);
    let mut taken = 0;
    loop {
        let next = async {
            if taken < readings {
                ticker.next().await;
            } else {
                future::pending::<()>().await;
            }
        };
        match select(next, COMMANDS.receive()).await {
            Either::First(()) => {
                let (values, events) = bench.tick();
                let uptime = Instant::now().as_micros();
                publisher.publish_immediate(Reading { uptime, values });
                taken += 1;
                if taken == readings {
                    LAST_READING.signal(());
                }
                for event in &events {
                    println!("lab: {event}");
                }
                if !events.is_empty() {
                    state.send(bench.state());
                }
            }
            Either::Second(command) => {
                if bench.apply(command) {
                    println!("lab: {command}");
                    state.send(bench.state());
                }
            }
        }
    }
}
// ANCHOR_END: lab
