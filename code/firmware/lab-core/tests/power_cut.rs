//! The activation of an update, cut at every step, on a model of the flash:
//! the two entries of the OTA data, written as esp-bootloader-esp-idf 0.7.0
//! writes them, the marker's sector, and the choice ESP-IDF's bootloader makes.
//! Each sector write is an erase and then a program, as esp-bootloader-esp-idf
//! writes an entry; the model, like esp32sim, programs an entry all at once.

use ch23_robust_logic::SlotState;
use lab_core::{AtBoot, Marker};

// ANCHOR: model
/// One entry of the OTA data: a sequence number and a state. `None` is an
/// erased sector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    seq: u32,
    state: SlotState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Flash {
    otadata: [Option<Entry>; 2],
    marker: Option<Marker>,
}

impl Flash {
    /// The entry with the highest sequence number, as the application reads
    /// it: `current_slot` in esp-bootloader-esp-idf.
    fn current(&self) -> usize {
        match self.otadata {
            [Some(a), Some(b)] if b.seq > a.seq => 1,
            [None, Some(_)] => 1,
            _ => 0,
        }
    }

    /// The slot the application thinks is selected, and its state.
    fn selected(&self) -> (u8, SlotState) {
        let entry = self.otadata[self.current()].expect("a selected slot");
        (slot_of(entry.seq), entry.state)
    }

    /// The slot ESP-IDF's bootloader starts: the highest sequence number
    /// among the entries it accepts, which skips `Invalid` and `Aborted`.
    fn booted(&self) -> u8 {
        self.otadata
            .iter()
            .flatten()
            .filter(|entry| {
                !matches!(entry.state, SlotState::Invalid | SlotState::Aborted)
            })
            .max_by_key(|entry| entry.seq)
            .map_or(0, |entry| slot_of(entry.seq))
    }
}

/// Two OTA slots: sequence 1 is `ota_0`, 2 is `ota_1`, 3 is `ota_0` again.
fn slot_of(seq: u32) -> u8 {
    u8::from((seq - 1) % 2 == 1)
}

/// The flash after each step of an activation of `next`: the marker's two
/// steps when `marked`, then `set_current_app_partition` (the other entry
/// gets the next sequence number and keeps its state), then
/// `set_current_ota_state(New)`. The first state is the flash before.
fn activation(start: &Flash, next: u8, marked: bool) -> Vec<Flash> {
    let mut states = vec![start.clone()];
    if marked {
        step(&mut states, |flash| flash.marker = None);
        step(&mut states, |flash| flash.marker = Some(Marker::new(next)));
    }
    let (selected, _) = start.selected();
    if selected != next {
        let target = 1 - start.current();
        let seq = start
            .otadata
            .iter()
            .flatten()
            .map(|e| e.seq)
            .max()
            .unwrap_or(0);
        let state = start.otadata[target].map_or(SlotState::Undefined, |e| e.state);
        let entry = Entry {
            seq: seq + 1,
            state,
        };
        step(&mut states, |flash| flash.otadata[target] = None);
        step(&mut states, |flash| flash.otadata[target] = Some(entry));
    }
    let activated = states.last().expect("a state").clone();
    let current = activated.current();
    let entry = Entry {
        state: SlotState::New,
        ..activated.otadata[current].expect("a selected slot")
    };
    step(&mut states, |flash| flash.otadata[current] = None);
    step(&mut states, |flash| flash.otadata[current] = Some(entry));
    states
}

/// One step: the flash as the last one left it, changed.
fn step(states: &mut Vec<Flash>, change: impl FnOnce(&mut Flash)) {
    let mut flash = states.last().expect("a state").clone();
    change(&mut flash);
    states.push(flash);
}
// ANCHOR_END: model

// ANCHOR: next_boot
/// What the next boot does: which slot runs, and what it decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Boot {
    runs: u8,
    decides: AtBoot,
}

fn next_boot(flash: &Flash, read_marker: bool) -> Boot {
    let runs = flash.booted();
    let (selected, state) = flash.selected();
    let marked = read_marker && flash.marker.is_some_and(|m| m.slot() == selected);
    Boot {
        runs,
        decides: AtBoot::decide(runs == selected, state, marked),
    }
}

/// Every boot after a cut must start the old version as it was, or the new
/// one on trial: never the new one unchecked, and never the old one refusing
/// an update that did not run.
fn acceptable(boot: Boot, old: u8, new: u8) -> bool {
    match boot.decides {
        AtBoot::Settled | AtBoot::NeverStarted => boot.runs == old,
        AtBoot::Trial => boot.runs == new,
        AtBoot::RollBack | AtBoot::RolledBack => false,
    }
}
// ANCHOR_END: next_boot

/// Where the OTA data can be when an update starts, running `old`: after
/// the first boot of a fresh flash (in two guesses at the state the first
/// entry has), after an update, and after one that rolled back long ago and
/// left an entry `Invalid` behind.
fn histories() -> Vec<(&'static str, Flash, u8)> {
    let entry = |seq, state| Some(Entry { seq, state });
    vec![
        (
            "fresh, undefined",
            Flash {
                otadata: [entry(1, SlotState::Undefined), None],
                marker: None,
            },
            0,
        ),
        (
            "fresh, valid",
            Flash {
                otadata: [entry(1, SlotState::Valid), None],
                marker: None,
            },
            0,
        ),
        (
            "after an update",
            Flash {
                otadata: [entry(1, SlotState::Valid), entry(2, SlotState::Valid)],
                marker: None,
            },
            1,
        ),
        (
            "after an old rollback",
            Flash {
                otadata: [entry(1, SlotState::Invalid), entry(2, SlotState::Valid)],
                marker: None,
            },
            1,
        ),
    ]
}

// ANCHOR: every_cut
#[test]
fn with_the_marker_every_cut_boots_the_old_version_or_the_new_on_trial() {
    for (history, start, old) in histories() {
        let new = 1 - old;
        let states = activation(&start, new, true);
        for (step, flash) in states.iter().enumerate() {
            let boot = next_boot(flash, true);
            assert!(
                acceptable(boot, old, new),
                "{history}, cut after step {step}: {boot:?}"
            );
        }
        let done = next_boot(states.last().expect("a state"), true);
        assert_eq!(
            done,
            Boot {
                runs: new,
                decides: AtBoot::Trial
            },
            "{history}"
        );
    }
}
// ANCHOR_END: every_cut

// ANCHOR: the_window
#[test]
fn without_the_marker_one_cut_runs_the_update_unchecked() {
    for (history, start, old) in histories() {
        let new = 1 - old;
        let states = activation(&start, new, false);
        let wrong: Vec<(usize, Boot)> = states
            .iter()
            .map(|flash| next_boot(flash, false))
            .enumerate()
            .filter(|&(_, boot)| !acceptable(boot, old, new))
            .collect();
        // One step only: after the new sequence number, before the state.
        let [(2, boot)] = wrong.as_slice() else {
            panic!("{history}: {wrong:?}");
        };
        match history {
            // The old entry's state comes along: Undefined or Valid run the
            // new image as settled, with no trial...
            "after an old rollback" => {
                // ...and Invalid makes the bootloader skip the new slot, and
                // the old image refuse an update that never ran.
                assert_eq!(
                    *boot,
                    Boot {
                        runs: old,
                        decides: AtBoot::RolledBack
                    }
                );
            }
            _ => assert_eq!(
                *boot,
                Boot {
                    runs: new,
                    decides: AtBoot::Settled
                }
            ),
        }
    }
}
// ANCHOR_END: the_window

#[test]
fn a_never_started_update_finishes_its_activation() {
    let (_, start, old) = histories().pop().expect("the rollback history");
    let new = 1 - old;
    let states = activation(&start, new, true);
    // The cut in the window: the new slot selected, still `Invalid`.
    let cut = &states[4];
    assert_eq!(
        next_boot(cut, true),
        Boot {
            runs: old,
            decides: AtBoot::NeverStarted
        }
    );
    // The old image writes `New` and restarts, as the activation would have.
    let finished = activation(cut, new, false);
    let boot = next_boot(finished.last().expect("a state"), true);
    assert_eq!(
        boot,
        Boot {
            runs: new,
            decides: AtBoot::Trial
        }
    );
}

#[test]
fn a_stale_marker_changes_nothing() {
    for (history, mut start, old) in histories() {
        start.marker = Some(Marker::new(1 - old));
        let boot = next_boot(&start, true);
        assert_eq!(
            boot,
            Boot {
                runs: old,
                decides: AtBoot::Settled
            },
            "{history}"
        );
    }
}
