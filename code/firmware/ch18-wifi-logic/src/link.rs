//! The connection as the rest of the firmware sees it, and when to try again.

use core::fmt;
use core::time::Duration;

// ANCHOR: state
/// Where the station is on its way to the network. The connection task
/// publishes it; the display and the network's users wait on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkState {
    /// Not on a network: before the first attempt, or waiting to try again.
    #[default]
    Offline,
    /// Looking for the access point, associating, running the handshake.
    Joining,
    /// On the network, waiting for DHCP to give an address.
    NoAddress,
    /// An address: sockets work.
    Online([u8; 4]),
}

impl LinkState {
    pub const fn is_online(self) -> bool {
        matches!(self, LinkState::Online(_))
    }
}

impl fmt::Display for LinkState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkState::Offline => f.write_str("offline"),
            LinkState::Joining => f.write_str("joining"),
            LinkState::NoAddress => f.write_str("waiting for an address"),
            LinkState::Online([a, b, c, d]) => write!(f, "online at {a}.{b}.{c}.{d}"),
        }
    }
}
// ANCHOR_END: state

// ANCHOR: join_error
/// Why joining failed, in the terms a person can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinError {
    /// No access point of that name answered.
    NotFound,
    /// The access point turned the passphrase down.
    WrongPassphrase,
    /// Joined, but DHCP gave no address in time.
    NoAddress,
}

impl fmt::Display for JoinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            JoinError::NotFound => "the network was not found",
            JoinError::WrongPassphrase => "the passphrase was refused",
            JoinError::NoAddress => "the network gave no address",
        })
    }
}

impl core::error::Error for JoinError {}
// ANCHOR_END: join_error

// ANCHOR: backoff
/// How long to wait before the next attempt: the first delay after a first
/// failure, twice as long after each further one, never more than `max`. A
/// refused passphrase will not fix itself, so it waits the longest at once.
#[derive(Clone, Copy, Debug)]
pub struct Backoff {
    first: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    pub const fn new(first: Duration, max: Duration) -> Self {
        Self {
            first,
            max,
            next: first,
        }
    }

    /// The wait after `error`.
    pub fn after(&mut self, error: JoinError) -> Duration {
        if error == JoinError::WrongPassphrase {
            self.next = self.max;
        }
        let wait = self.next;
        self.next = self.next.saturating_mul(2).min(self.max);
        wait
    }

    /// A join worked: the next failure starts from the first delay again.
    pub fn reset(&mut self) {
        self.next = self.first;
    }
}
// ANCHOR_END: backoff

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn delays_double_up_to_the_cap_and_start_over_after_a_join() {
        let mut backoff = Backoff::new(SECOND, 30 * SECOND);
        let waits: [u64; 7] =
            core::array::from_fn(|_| backoff.after(JoinError::NotFound).as_secs());
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30]);
        backoff.reset();
        assert_eq!(backoff.after(JoinError::NoAddress), SECOND);
    }

    #[test]
    fn a_refused_passphrase_waits_longest_at_once() {
        let mut backoff = Backoff::new(SECOND, 30 * SECOND);
        assert_eq!(backoff.after(JoinError::WrongPassphrase), 30 * SECOND);
        assert_eq!(backoff.after(JoinError::NotFound), 30 * SECOND);
    }

    #[test]
    fn states_read_as_a_status_line() {
        assert_eq!(
            LinkState::Online([10, 0, 2, 15]).to_string(),
            "online at 10.0.2.15"
        );
        assert_eq!(LinkState::default().to_string(), "offline");
    }

    proptest::proptest! {
        #[test]
        fn no_wait_exceeds_the_cap(errors in proptest::collection::vec(0..3_u8, 0..40)) {
            let mut backoff = Backoff::new(SECOND, 30 * SECOND);
            for error in errors {
                let error = [JoinError::NotFound, JoinError::WrongPassphrase,
                    JoinError::NoAddress][usize::from(error)];
                let wait = backoff.after(error);
                proptest::prop_assert!(wait >= SECOND && wait <= 30 * SECOND);
            }
        }
    }
}
