//! Joining a network, staying on it, and running the IP stack.

use embassy_futures::select::{Either, select};
use embassy_net::{Runner, Stack};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Watch;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_println::println;
use esp_radio::wifi::sta::{ConnectedInfo, StationConfig};
use esp_radio::wifi::{
    AuthenticationMethodConfig, Config, ConnectionError, DisconnectReason, Interface,
    WifiController, WifiError,
};

use ch18_wifi_logic::{Backoff, JoinError, LinkState};

// ANCHOR: watch
/// The link's state, for every task that cares: the connection task sends, the
/// others wait for the state they need. Up to four receivers.
pub static LINK: Watch<CriticalSectionRawMutex, LinkState, 4> =
    Watch::new_with(LinkState::Offline);
// ANCHOR_END: watch

// ANCHOR: unreachable
/// Set by a task whose connection timed out while the link was up: the radio
/// says it is on the network, but nothing gets through.
static UNREACHABLE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Tells the connection task that nothing gets through, so it leaves the
/// network and joins again. A refused connection is no reason: something
/// answered.
pub fn report_unreachable() {
    UNREACHABLE.signal(());
}
// ANCHOR_END: unreachable

/// A network to join.
#[derive(Clone, Copy, Debug)]
pub struct Network {
    pub ssid: &'static str,
    /// WPA2's passphrase; empty for an open network.
    pub passphrase: &'static str,
}

impl Network {
    /// The network the firmware was built for.
    pub const fn from_settings() -> Self {
        Self {
            ssid: crate::settings::SSID,
            passphrase: crate::settings::PASSPHRASE,
        }
    }
}

// ANCHOR: station
/// The station's configuration for `network`. Fails for an SSID longer than 32
/// bytes or a passphrase outside 8 to 63 characters.
fn station(network: &Network) -> Result<Config, WifiError> {
    let authentication = if network.passphrase.is_empty() {
        AuthenticationMethodConfig::Open
    } else {
        AuthenticationMethodConfig::Wpa2Personal(network.passphrase.try_into()?)
    };
    let station = StationConfig::default()
        .with_ssid(network.ssid.try_into()?)
        .with_authentication(authentication);
    Ok(Config::Station(station))
}
// ANCHOR_END: station

// ANCHOR: join
/// Joins `network`: returns once the station is associated and the four-way
/// handshake is done, or with the reason it was not.
pub async fn join(
    controller: &mut WifiController<'static>,
    network: &Network,
) -> Result<ConnectedInfo, JoinError> {
    controller
        .set_config(&station(network).map_err(|_| JoinError::NotFound)?)
        .map_err(|_| JoinError::NotFound)?;
    match controller.connect_async().await {
        Ok(info) => Ok(info),
        Err(ConnectionError::Failed(info)) => {
            println!("link: joining {} failed: {:?}", network.ssid, info.reason);
            Err(join_error(info.reason))
        }
        Err(error) => {
            println!("link: joining {} failed: {error:?}", network.ssid);
            Err(JoinError::NotFound)
        }
    }
}

/// What the driver's reason means for the person setting the device up. The
/// handshake fails when the passphrase is wrong: the access point cannot check
/// our second message and never sends its third.
fn join_error(reason: DisconnectReason) -> JoinError {
    match reason {
        DisconnectReason::FourWayHandshakeTimeout
        | DisconnectReason::HandshakeTimeout
        | DisconnectReason::AuthenticationFailed
        | DisconnectReason::MicFailure
        | DisconnectReason::_802_1xAuthenticationFailed => JoinError::WrongPassphrase,
        _ => JoinError::NotFound,
    }
}
// ANCHOR_END: join

// ANCHOR: net_task
/// embassy-net's stack: answers ARP, keeps the DHCP lease, retransmits TCP
/// segments, moves frames between the driver and the sockets. It never returns.
#[embassy_executor::task]
pub async fn net_task(mut runner: Runner<'static, Interface>) -> ! {
    runner.run().await
}
// ANCHOR_END: net_task

/// How long DHCP may take once the station has joined.
const ADDRESS_TIMEOUT: Duration = Duration::from_secs(10);

// ANCHOR: connection
/// Keeps the station on `network`: joins, waits for an address, waits for the
/// network to go away or for a report that nothing gets through, and starts
/// again after a pause that grows with each failure. It owns the controller;
/// the rest of the firmware sees only [`LINK`].
#[embassy_executor::task]
pub async fn connection(
    mut controller: WifiController<'static>,
    stack: Stack<'static>,
    network: Network,
) -> ! {
    let link = LINK.sender();
    let mut backoff = Backoff::new(
        core::time::Duration::from_secs(1),
        core::time::Duration::from_secs(30),
    );
    loop {
        link.send(LinkState::Joining);
        let joined = match join(&mut controller, &network).await {
            Ok(_) => {
                link.send(LinkState::NoAddress);
                with_timeout(ADDRESS_TIMEOUT, stack.wait_config_up())
                    .await
                    .map_err(|_| JoinError::NoAddress)
            }
            Err(error) => Err(error),
        };
        match joined.map(|()| stack.config_v4()) {
            Ok(Some(config)) => {
                let address = config.address.address();
                println!("link: online at {address} after {} ms", millis());
                link.send(LinkState::Online(address.octets()));
                backoff.reset();
                UNREACHABLE.reset();
                match select(controller.wait_for_disconnect_async(), UNREACHABLE.wait())
                    .await
                {
                    Either::First(lost) => {
                        let reason = lost.map(|info| info.reason);
                        println!(
                            "link: lost the network at {} ms: {reason:?}",
                            millis()
                        );
                    }
                    Either::Second(()) => {
                        println!(
                            "link: nothing gets through at {} ms; leaving",
                            millis()
                        );
                        let _ = controller.disconnect_async().await;
                    }
                }
            }
            Ok(None) => println!("link: an address came and went"),
            Err(error) => {
                // Leave a half-finished attempt before waiting.
                let _ = controller.disconnect_async().await;
                link.send(LinkState::Offline);
                let wait = backoff.after(error);
                println!("link: {error}; next attempt in {} s", wait.as_secs());
                Timer::after(Duration::try_from(wait).unwrap_or(Duration::MAX)).await;
                continue;
            }
        }
        link.send(LinkState::Offline);
        Timer::after(Duration::from_secs(1)).await;
    }
}
// ANCHOR_END: connection

/// Milliseconds since boot, for the log.
pub fn millis() -> u64 {
    Instant::now().as_millis()
}
