//! The wall clock from one SNTP exchange over embassy-net.

use core::fmt;

use embassy_net::dns::{self, DnsQueryType};
use embassy_net::udp::{BindError, PacketMetadata, SendError, UdpSocket};
use embassy_net::{IpEndpoint, Stack};
use embassy_time::{Duration, Instant, with_timeout};

use ch18_wifi_logic::{SntpError, WallClock, sntp};

// ANCHOR: error
/// Why the clock could not be set.
#[derive(Debug)]
pub enum TimeError {
    /// The server's name did not resolve.
    Dns(dns::Error),
    /// No local port for the socket.
    Bind(BindError),
    /// The request could not be sent.
    Send(SendError),
    /// No answer in time.
    NoAnswer,
    /// An answer without a usable time.
    Sntp(SntpError),
}

impl fmt::Display for TimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TimeError::Dns(error) => write!(f, "DNS: {error:?}"),
            TimeError::Bind(error) => write!(f, "binding: {error:?}"),
            TimeError::Send(error) => write!(f, "sending: {error:?}"),
            TimeError::NoAnswer => f.write_str("no answer"),
            TimeError::Sntp(error) => write!(f, "SNTP: {error}"),
        }
    }
}

impl core::error::Error for TimeError {}

impl From<dns::Error> for TimeError {
    fn from(error: dns::Error) -> Self {
        TimeError::Dns(error)
    }
}

impl From<BindError> for TimeError {
    fn from(error: BindError) -> Self {
        TimeError::Bind(error)
    }
}

impl From<SendError> for TimeError {
    fn from(error: SendError) -> Self {
        TimeError::Send(error)
    }
}

impl From<SntpError> for TimeError {
    fn from(error: SntpError) -> Self {
        TimeError::Sntp(error)
    }
}
// ANCHOR_END: error

/// How long to wait for the server's answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

// ANCHOR: sync
/// Asks `server` for the time, once. The socket and its buffers live on this
/// function's stack and go away with it: 48 bytes out, 48 back.
pub async fn sync(stack: Stack<'_>, server: &str) -> Result<WallClock, TimeError> {
    let address = stack
        .dns_query(server, DnsQueryType::A)
        .await?
        .first()
        .copied()
        .ok_or(TimeError::Dns(dns::Error::Failed))?;

    let mut rx_meta = [PacketMetadata::EMPTY; 1];
    let mut tx_meta = [PacketMetadata::EMPTY; 1];
    let mut rx_buffer = [0; sntp::PACKET_LEN];
    let mut tx_buffer = [0; sntp::PACKET_LEN];
    let mut socket = UdpSocket::new(
        stack,
        &mut rx_meta,
        &mut rx_buffer,
        &mut tx_meta,
        &mut tx_buffer,
    );
    // Port 0: embassy-net picks a free local port.
    socket.bind(0)?;

    let sent = Instant::now();
    socket
        .send_to(&sntp::request(), IpEndpoint::new(address, sntp::PORT))
        .await?;
    let mut answer = [0; sntp::PACKET_LEN];
    let (len, _from) = with_timeout(ANSWER_TIMEOUT, socket.recv_from(&mut answer))
        .await
        .map_err(|_| TimeError::NoAnswer)?
        .map_err(|_| TimeError::NoAnswer)?;
    let received = Instant::now();

    let server_time = sntp::parse(&answer[..len])?;
    Ok(WallClock::from_exchange(
        server_time,
        sent.as_micros(),
        received.as_micros(),
    ))
}
// ANCHOR_END: sync
