//! The lab task: each sample through the alarms, each command from the panel
//! or the network, the link's changes, and the status that follows from all
//! of them. It writes nothing itself: the keeper does, so that the lab task
//! never waits for the flash while the updater holds it.

use ch17_lab_model::{Command, LabState};
use ch18_wifi::link::LINK;
use ch19_protocols_logic::Settings as Announced;
use ch21_storage_logic::event::Event as Logged;
use ch21_storage_logic::{Settings, Stamped};
use ch23_robust::{kept, watchdog};
use ch23_robust_logic::Task;
use embassy_futures::select::{Either, Either4, select, select4};
use embassy_time::{Duration, Ticker};
use esp_println::println;
use lab_core::{Applied, BoardInfo, Cue, Monitor, Present, Status, logged};

use crate::app::{self, Fault};
use crate::flash::Shared;
use crate::links::{
    COMMANDS, CUES, KEEP, Keep, LIVE, PRESENT, READINGS, REPORTS, RING, SAMPLES,
    SETTINGS, SHOWN, STATE, STATUS,
};
use crate::status;
use crate::update::SENSED;

/// The heartbeat's period: a quarter of the sensors' limit (Chapter 23).
const BEAT: Duration = Duration::from_millis(250);

// ANCHOR: lab
/// What the lab task starts from.
pub struct Lab {
    pub board: &'static BoardInfo,
    pub settings: Settings,
    /// False in safe mode: no sensors, no samples.
    pub sense: bool,
    pub safe_mode: bool,
}

/// The lab task's state between two messages.
struct Bench {
    monitor: Monitor,
    status: Status,
    tone: bool,
    /// The limit and the switch MQTT last heard: the retained settings are
    /// sent again only when one of them changes.
    announced: (i32, bool),
    /// Samples since the last report.
    since_report: u16,
}

#[embassy_executor::task]
pub async fn lab(lab: Lab) {
    let mut beat = Ticker::every(BEAT);
    // The board's task says which sensors answered once it has started them;
    // until then, and in safe mode for good, no alarm has a sensor.
    let present = if lab.sense {
        loop {
            match select(PRESENT.wait(), beat.next()).await {
                Either::First(present) => break present,
                Either::Second(()) => {
                    let _ = heartbeat();
                }
            }
        }
    } else {
        Present::default()
    };
    SENSED.signal(());
    #[cfg(feature = "ble")]
    crate::ble::settings(&lab.settings);
    let monitor = Monitor::new(lab.settings, present, true);
    let state = monitor.state();
    SHOWN.sender().send(Announced::from(&state));
    let mut bench = Bench {
        announced: (state.limit, state.armed),
        monitor,
        status: Status {
            safe_mode: lab.safe_mode,
            ..Status::default()
        },
        tone: lab.board.extras.tone.is_some(),
        since_report: 0,
    };
    bench.show_status(true);
    let mut link = LINK.receiver().expect("a free receiver");
    loop {
        match select4(
            SAMPLES.receive(),
            COMMANDS.receive(),
            link.changed(),
            select(beat.next(), status::CHANGED.wait()),
        )
        .await
        {
            Either4::First(sample) => {
                watchdog::step(Task::Sensors);
                bench.observe(&sample);
            }
            Either4::Second(command) => bench.apply(command),
            Either4::Third(state) => bench.link(state.is_online()),
            Either4::Fourth(Either::First(())) => {
                if heartbeat() == Some(Fault::Hang) {
                    core::future::pending::<()>().await;
                }
            }
            Either4::Fourth(Either::Second(())) => {}
        }
        bench.show_status(false);
    }
}
// ANCHOR_END: lab

/// A step of the lab task, and its heartbeat; and the fault a test may have
/// planted in it, which returns a hang for the task to do.
fn heartbeat() -> Option<Fault> {
    watchdog::step(Task::Sensors);
    let fault = app::fault_point(Task::Sensors);
    if fault.is_none() {
        watchdog::beat(Task::Sensors);
    }
    fault
}

impl Bench {
    // ANCHOR: observe
    fn observe(&mut self, sample: &lab_core::Sample) {
        let minute = self.monitor.minute();
        let (readings, events) = self.monitor.observe(sample);
        // A full channel drops the reading: the panel is behind.
        let _ = READINGS.try_send(readings);
        LIVE.immediate_publisher().publish_immediate(readings);
        #[cfg(feature = "ble")]
        crate::ble::feed(&readings);
        for event in &events {
            println!("lab: {event}");
            if let Some(logged) = logged(event) {
                keep(Keep::Event(logged));
            }
            if self.tone {
                let _ = CUES.try_send(Cue::from(event));
            }
        }
        if !events.is_empty() {
            self.publish_state();
        }
        self.since_report += 1;
        if self.since_report >= self.monitor.settings().report_period_s {
            self.since_report = 0;
            println!("lab: {}", sample.line(minute));
            let _ = REPORTS.try_send(readings);
        }
        watchdog::beat(Task::Sensors);
    }
    // ANCHOR_END: observe

    // ANCHOR: apply
    fn apply(&mut self, command: Command) {
        match self.monitor.apply(command) {
            Applied::Unchanged => return,
            Applied::Changed => println!("lab: {command}"),
            Applied::Save(settings) => {
                println!("lab: {command}, saved");
                #[cfg(feature = "ble")]
                crate::ble::settings(&settings);
                keep(Keep::Settings(settings));
            }
            Applied::Refused => {
                println!("lab: {command}: out of range, refused");
                return;
            }
        }
        self.publish_state();
    }
    // ANCHOR_END: apply

    /// The network came or went: the log keeps each change.
    fn link(&mut self, online: bool) {
        if online != self.status.online {
            self.status.online = online;
            let event = if online {
                Logged::LinkBack
            } else {
                Logged::LinkLost
            };
            keep(Keep::Event(event));
        }
    }

    /// The alarms and settings to the panel, and the settings to MQTT if
    /// they changed.
    fn publish_state(&mut self) {
        let state = self.monitor.state();
        let settings = (state.limit, state.armed);
        if settings != self.announced {
            self.announced = settings;
            SHOWN.sender().send(Announced::from(&state));
            SETTINGS.signal(state.clone());
        }
        STATE.signal(state);
    }

    // ANCHOR: status
    /// Works the status out from the alarms, the link and the updater, and
    /// shows it if it changed, or if `always`.
    fn show_status(&mut self, always: bool) {
        let state: LabState = self.monitor.state();
        let raised = state.alarms.iter().filter(|alarm| !alarm.cleared);
        let status = Status {
            unacknowledged: raised.clone().filter(|alarm| !alarm.acknowledged).count(),
            raised: raised.count() > 0,
            on_trial: status::on_trial(),
            ..self.status
        };
        if status.ring() != self.status.ring() || always {
            println!("status: {}", status.ring());
            RING.signal(status.ring());
        }
        if status != self.status || always {
            STATUS.signal(status);
        }
        self.status = status;
    }
    // ANCHOR_END: status
}

/// Hands `what` to the keeper; a full queue loses it, with a line that says so.
fn keep(what: Keep) {
    if KEEP.try_send(what).is_err() {
        println!("lab: the keeper is behind; an entry is lost");
    }
}

// ANCHOR: keeper
/// Writes the log and the settings, one at a time, as the lab task hands
/// them over. The flash may be busy for seconds with an update; this task
/// waits for it, so that the lab task does not.
#[embassy_executor::task]
pub async fn keeper(flash: &'static Shared, boot: u32) {
    loop {
        let what = KEEP.receive().await;
        let mut flash = flash.lock().await;
        let event = match &what {
            Keep::Event(event) => *event,
            Keep::Settings(settings) => match flash.save_settings(settings).await {
                Ok(()) => Logged::SettingsSaved,
                Err(error) => {
                    println!("keeper: settings: {error}");
                    continue;
                }
            },
        };
        let stamped = Stamped {
            boot,
            uptime_ms: kept::uptime_ms(),
            event,
        };
        if let Err(error) = flash.append(&stamped).await {
            println!("keeper: log: {error}");
        }
    }
}
// ANCHOR_END: keeper

/// The panel's first picture of the alarms and settings, before the lab
/// task has any.
pub fn initial_state(settings: &Settings) -> LabState {
    Monitor::new(settings.clone(), Present::default(), true).state()
}
