//! The Wi-Fi around an emulated chip (Chapter 18): access points, networks heard
//! but not joinable, and what is behind them, as esp32sim's `--wifi`,
//! `--wifi-nearby` and `--net` give them, plus a server inside the test.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io;
use std::net::SocketAddrV4;
use std::rc::Rc;

use esp_soc::nat::{Connect, FlowId, Nat, NatTransport, Resolve};
use esp_soc::wifi::{ApConfig, BeaconAp};

use crate::SimError;
use crate::lan::Lan;

// ANCHOR: air
/// What the chip's radio can hear: access points, each a `--wifi` spec such as
/// `ssid=lab,psk=lab-pass-2026`; networks a scan lists but nobody can join, each a
/// `--wifi-nearby` spec; and the network behind the access points.
#[derive(Clone, Debug, Default)]
pub struct Air {
    access_points: Vec<String>,
    nearby: Vec<String>,
    network: Network,
    epoch_s: Option<u64>,
}

/// What is behind the access points.
#[derive(Clone, Debug, Default)]
pub enum Network {
    /// `--net none`: DHCP, DNS and SNTP answer, every other connection is refused.
    #[default]
    Offline,
    /// `--net nat`: connections leave through the host's sockets.
    Host,
    /// A [`Collector`] inside the test takes TCP connections to its port, at any
    /// address; DNS answers every name with the gateway and SNTP answers locally.
    Collector(Collector),
    /// A [`Lan`] inside the test: servers on their ports at any address, and
    /// clients that dial the firmware; DNS and SNTP as for a collector.
    Lan(Lan),
}

impl Air {
    pub fn new() -> Self {
        Self::default()
    }

    /// One more access point, as `--wifi` describes it.
    #[must_use]
    pub fn access_point(mut self, spec: &str) -> Self {
        self.access_points.push(spec.to_owned());
        self
    }

    /// A network a scan lists but nobody can join, as `--wifi-nearby` describes it.
    #[must_use]
    pub fn nearby(mut self, spec: &str) -> Self {
        self.nearby.push(spec.to_owned());
        self
    }

    #[must_use]
    pub fn network(mut self, network: Network) -> Self {
        self.network = network;
        self
    }

    /// The network's clock at power-on, in seconds since 1970, as `--net
    /// none,epoch=S` sets it: what SNTP answers, plus emulated time.
    #[must_use]
    pub fn epoch(mut self, seconds: u64) -> Self {
        self.epoch_s = Some(seconds);
        self
    }
}
// ANCHOR_END: air

/// [`Air`] taken apart for esp32sim: a fresh network each time.
pub(crate) struct AirParts {
    pub access_points: Vec<ApConfig>,
    pub nearby: Vec<BeaconAp>,
    /// The NAT, and whether the network answers SNTP itself beside it.
    pub nat: Option<(Nat, bool)>,
}

impl Air {
    pub(crate) fn parts(&self) -> Result<AirParts, SimError> {
        let mut access_points = ApConfig::parse_all(&self.access_points)
            .map_err(|e| SimError::Setup(format!("access point: {e}")))?;
        let Some(first) = access_points.first_mut() else {
            return Err(SimError::Setup("the air needs an access point".into()));
        };
        first.epoch_s = self.epoch_s;
        let nearby = BeaconAp::parse_all(&self.nearby)
            .map_err(|e| SimError::Setup(format!("nearby network: {e}")))?;
        let nat = match &self.network {
            Network::Offline => None,
            Network::Host => Some((Nat::new(false), false)),
            Network::Collector(collector) => Some((
                Nat::with_transport(false, Box::new(collector.clone())),
                true,
            )),
            Network::Lan(lan) => {
                Some((Nat::with_transport(false, Box::new(lan.clone())), true))
            }
        };
        Ok(AirParts {
            access_points,
            nearby,
            nat,
        })
    }
}

// ANCHOR: collector
/// A TCP server inside the test, on esp32sim's network: it takes connections to
/// its port at whatever address the firmware dials, and keeps the bytes each one
/// sends. A clone shares the same server, so the test keeps one to look at while
/// the network holds another.
#[derive(Clone)]
pub struct Collector {
    port: u16,
    state: Rc<RefCell<CollectorState>>,
}

#[derive(Default)]
struct CollectorState {
    refusing: bool,
    next_flow: FlowId,
    /// The open connections: their index in `received`, and whether the
    /// collector closed its end.
    flows: BTreeMap<FlowId, (usize, bool)>,
    /// What each connection sent, in the order the connections came.
    received: Vec<Vec<u8>>,
    /// Connections refused while `refusing`, and to other ports.
    refused: usize,
    /// DNS answers not yet taken, with their query numbers.
    answers: VecDeque<(u32, Resolve)>,
}

impl Collector {
    pub fn new(port: u16) -> Self {
        Self {
            port,
            state: Rc::default(),
        }
    }

    /// Refuses new connections from now on, or takes them again, as a server
    /// that is stopped and started.
    pub fn set_refusing(&self, refusing: bool) {
        self.state.borrow_mut().refusing = refusing;
    }

    /// Closes the collector's end of every open connection, as a server that
    /// restarts: the firmware gets a FIN, and data it sends after that a reset.
    pub fn close_all(&self) {
        let mut state = self.state.borrow_mut();
        state
            .flows
            .values_mut()
            .for_each(|(_, closed)| *closed = true);
    }

    /// How many connections the collector accepted.
    pub fn connections(&self) -> usize {
        self.state.borrow().received.len()
    }

    /// How many it refused.
    pub fn refused(&self) -> usize {
        self.state.borrow().refused
    }

    /// Every complete line received, connection after connection.
    pub fn lines(&self) -> Vec<String> {
        self.state
            .borrow()
            .received
            .iter()
            .flat_map(|bytes| {
                String::from_utf8_lossy(bytes)
                    .split_inclusive('\n')
                    .filter(|line| line.ends_with('\n'))
                    .map(|line| line.trim_end().to_owned())
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

impl fmt::Debug for Collector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.state.borrow();
        f.debug_struct("Collector")
            .field("port", &self.port)
            .field("refusing", &state.refusing)
            .field("connections", &state.received.len())
            .field("refused", &state.refused)
            .finish_non_exhaustive()
    }
}

/// esp32sim's gateway, which every name resolves to on a network in the test.
pub(crate) const GATEWAY: [u8; 4] = [10, 0, 2, 2];
/// esp32sim's resolver.
pub(crate) const RESOLVER: [u8; 4] = [10, 0, 2, 3];
/// DNS's query type of an IPv4 address.
pub(crate) const DNS_A: u16 = 1;

impl NatTransport for Collector {
    fn tcp_connect(&mut self, dst: SocketAddrV4) -> Option<FlowId> {
        let mut state = self.state.borrow_mut();
        let id = state.next_flow;
        state.next_flow += 1;
        if dst.port() != self.port || state.refusing {
            // A flow the collector does not know: `tcp_state` reports it refused.
            state.refused += 1;
            return Some(id);
        }
        let index = state.received.len();
        state.received.push(Vec::new());
        state.flows.insert(id, (index, false));
        Some(id)
    }

    fn tcp_state(&mut self, id: FlowId) -> Connect {
        if self.state.borrow().flows.contains_key(&id) {
            Connect::Open
        } else {
            Connect::Failed(io::ErrorKind::ConnectionRefused)
        }
    }

    fn tcp_read(&mut self, id: FlowId, _buf: &mut [u8]) -> io::Result<usize> {
        match self.state.borrow().flows.get(&id) {
            // The collector sends nothing; a closed end reads as the end of the stream.
            Some((_, true)) => Ok(0),
            Some((_, false)) => Err(io::ErrorKind::WouldBlock.into()),
            None => Err(io::ErrorKind::NotConnected.into()),
        }
    }

    fn tcp_write(&mut self, id: FlowId, data: &[u8]) -> io::Result<usize> {
        let mut state = self.state.borrow_mut();
        match state.flows.get(&id).copied() {
            Some((index, false)) => {
                state.received[index].extend_from_slice(data);
                Ok(data.len())
            }
            _ => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn tcp_shutdown(&mut self, _id: FlowId) {}

    fn tcp_close(&mut self, id: FlowId, _abort: bool) {
        self.state.borrow_mut().flows.remove(&id);
    }

    fn udp_open(&mut self, _dst: SocketAddrV4) -> io::Result<FlowId> {
        Err(io::ErrorKind::ConnectionRefused.into())
    }

    fn udp_send(&mut self, _id: FlowId, _data: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::NotConnected.into())
    }

    fn udp_recv(&mut self, _id: FlowId, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::NotConnected.into())
    }

    fn udp_close(&mut self, _id: FlowId) {}

    fn resolver(&self) -> [u8; 4] {
        RESOLVER
    }

    fn resolve(&mut self, _name: &str, qtype: u16) -> Option<u32> {
        // Every A query gets the gateway, an AAAA query no records.
        let mut state = self.state.borrow_mut();
        let query = state.next_flow;
        state.next_flow += 1;
        let addresses = if qtype == DNS_A {
            vec![GATEWAY]
        } else {
            Vec::new()
        };
        state
            .answers
            .push_back((query, Resolve::Addrs(addresses, 60)));
        Some(query)
    }

    fn resolved(&mut self) -> Option<(u32, Resolve)> {
        self.state.borrow_mut().answers.pop_front()
    }
}
// ANCHOR_END: collector
