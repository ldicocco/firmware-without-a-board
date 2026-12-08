//! A small network inside the test (Chapter 19): servers the firmware dials,
//! each on its port, and clients that dial the firmware, all in the test's
//! process and in emulated time. esp32sim's NAT carries the firmware's TCP to
//! them through the [`NatTransport`] trait, as it carries Chapter 18's
//! [`Collector`](crate::Collector).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io;
use std::net::SocketAddrV4;
use std::rc::Rc;

use esp_soc::nat::{Connect, FlowId, NatTransport, Resolve};

// ANCHOR: peer
/// One end of a TCP connection inside the test: a server's side of a
/// connection the firmware opened, or a client that dials the firmware.
pub trait Peer {
    /// Bytes the firmware sent.
    fn receive(&mut self, data: &[u8]);
    /// Bytes for the firmware, which the network takes and sends.
    fn take(&mut self) -> Vec<u8>;
    /// Whether this end has closed: once its bytes are taken, the firmware
    /// reads the end of the stream.
    fn closed(&self) -> bool {
        false
    }
    /// The firmware closed the connection, or it was reset.
    fn ended(&mut self) {}
}
// ANCHOR_END: peer

/// What a server makes for each connection the firmware opens.
type Accept = Box<dyn FnMut() -> Box<dyn Peer>>;

// ANCHOR: lan
/// The network behind the access point: a server for each port the firmware
/// may dial, at whatever address it dials, and clients the test sends to the
/// firmware's ports. Every name resolves to the gateway. A clone shares the
/// same network.
#[derive(Clone, Default)]
pub struct Lan {
    state: Rc<RefCell<LanState>>,
}
// ANCHOR_END: lan

/// A connection and what is waiting to go to the firmware.
struct Flow {
    peer: Box<dyn Peer>,
    to_firmware: VecDeque<u8>,
}

#[derive(Default)]
struct LanState {
    servers: BTreeMap<u16, Accept>,
    flows: BTreeMap<FlowId, Flow>,
    /// Clients waiting for the NAT to take them to the firmware.
    dialing: VecDeque<(FlowId, u16)>,
    next: FlowId,
    refused: usize,
    /// Connections opened by the firmware, by port.
    opened: BTreeMap<u16, usize>,
    answers: VecDeque<(u32, Resolve)>,
}

impl LanState {
    fn id(&mut self) -> FlowId {
        let id = self.next;
        self.next += 1;
        id
    }
}

/// The firmware's address on esp32sim's network.
const STATION: [u8; 4] = [10, 0, 2, 15];
/// esp32sim's gateway, which every name resolves to on the test's network.
const GATEWAY: [u8; 4] = [10, 0, 2, 2];
/// esp32sim's resolver.
const RESOLVER: [u8; 4] = [10, 0, 2, 3];
/// DNS's query type of an IPv4 address.
const DNS_A: u16 = 1;

impl Lan {
    pub fn new() -> Self {
        Self::default()
    }

    /// Serves `port`: each connection the firmware opens to it gets the peer
    /// `accept` makes.
    #[must_use]
    pub fn serve(
        self,
        port: u16,
        accept: impl FnMut() -> Box<dyn Peer> + 'static,
    ) -> Self {
        self.state
            .borrow_mut()
            .servers
            .insert(port, Box::new(accept));
        self
    }

    /// Opens a connection from the test to the firmware's `port`, with `peer`
    /// as the test's end. The NAT delivers it once the station is on the air;
    /// a firmware that does not listen yet resets it.
    pub fn dial(&self, port: u16, peer: impl Peer + 'static) {
        let mut state = self.state.borrow_mut();
        let id = state.id();
        state.flows.insert(
            id,
            Flow {
                peer: Box::new(peer),
                to_firmware: VecDeque::new(),
            },
        );
        state.dialing.push_back((id, port));
    }

    /// How many connections the firmware opened to `port`.
    pub fn opened(&self, port: u16) -> usize {
        self.state.borrow().opened.get(&port).copied().unwrap_or(0)
    }

    /// How many connections the firmware opened to ports nobody serves.
    pub fn refused(&self) -> usize {
        self.state.borrow().refused
    }
}

impl fmt::Debug for Lan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.state.borrow();
        f.debug_struct("Lan")
            .field("ports", &state.servers.keys().collect::<Vec<_>>())
            .field("open", &state.flows.len())
            .field("refused", &state.refused)
            .finish_non_exhaustive()
    }
}

impl NatTransport for Lan {
    fn tcp_connect(&mut self, dst: SocketAddrV4) -> Option<FlowId> {
        let mut state = self.state.borrow_mut();
        let id = state.id();
        let port = dst.port();
        let Some(accept) = state.servers.get_mut(&port) else {
            // A flow the network does not know: `tcp_state` reports it refused.
            state.refused += 1;
            return Some(id);
        };
        let peer = accept();
        *state.opened.entry(port).or_default() += 1;
        state.flows.insert(
            id,
            Flow {
                peer,
                to_firmware: VecDeque::new(),
            },
        );
        Some(id)
    }

    fn tcp_state(&mut self, id: FlowId) -> Connect {
        if self.state.borrow().flows.contains_key(&id) {
            Connect::Open
        } else {
            Connect::Failed(io::ErrorKind::ConnectionRefused)
        }
    }

    fn tcp_read(&mut self, id: FlowId, buf: &mut [u8]) -> io::Result<usize> {
        let mut state = self.state.borrow_mut();
        let flow = state
            .flows
            .get_mut(&id)
            .ok_or(io::ErrorKind::NotConnected)?;
        let fresh = flow.peer.take();
        flow.to_firmware.extend(fresh);
        if flow.to_firmware.is_empty() {
            return if flow.peer.closed() {
                Ok(0)
            } else {
                Err(io::ErrorKind::WouldBlock.into())
            };
        }
        let len = buf.len().min(flow.to_firmware.len());
        for (slot, byte) in buf.iter_mut().zip(flow.to_firmware.drain(..len)) {
            *slot = byte;
        }
        Ok(len)
    }

    fn tcp_write(&mut self, id: FlowId, data: &[u8]) -> io::Result<usize> {
        let mut state = self.state.borrow_mut();
        match state.flows.get_mut(&id) {
            Some(flow) => {
                flow.peer.receive(data);
                Ok(data.len())
            }
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn tcp_shutdown(&mut self, _id: FlowId) {}

    fn tcp_close(&mut self, id: FlowId, _abort: bool) {
        let flow = self.state.borrow_mut().flows.remove(&id);
        if let Some(mut flow) = flow {
            flow.peer.ended();
        }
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
        let mut state = self.state.borrow_mut();
        let query = state.id();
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

    fn tcp_accept(&mut self) -> Option<(FlowId, [u8; 4], u16)> {
        let (id, port) = self.state.borrow_mut().dialing.pop_front()?;
        Some((id, STATION, port))
    }
}

/// The end of an HTTP/1.1 message's head.
const END_OF_HEAD: &[u8] = b"\r\n\r\n";

/// Where `needle` starts in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

// ANCHOR: broker
/// Chapter 19's MQTT broker, whose connections are peers as they are.
impl Peer for lab_broker::Connection {
    fn receive(&mut self, data: &[u8]) {
        lab_broker::Connection::receive(self, data);
    }

    fn take(&mut self) -> Vec<u8> {
        lab_broker::Connection::take(self)
    }

    fn closed(&self) -> bool {
        lab_broker::Connection::closed(self)
    }

    fn ended(&mut self) {
        lab_broker::Connection::ended(self);
    }
}
// ANCHOR_END: broker

// ANCHOR: files
/// An HTTP server of fixed files: one request per connection, answered with
/// the file at its path or 404, then closed. A clone shares the files and the
/// log of requests.
#[derive(Clone, Default)]
pub struct HttpFiles {
    files: Rc<RefCell<BTreeMap<String, File>>>,
    requests: Rc<RefCell<Vec<String>>>,
}

impl HttpFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Serves `body` at `path`, as `content_type`.
    #[must_use]
    pub fn file(self, path: &str, content_type: &str, body: &[u8]) -> Self {
        self.files.borrow_mut().insert(
            path.to_owned(),
            File {
                content_type: content_type.to_owned(),
                body: body.to_vec(),
            },
        );
        self
    }

    /// Every request line received, in order.
    pub fn requests(&self) -> Vec<String> {
        self.requests.borrow().clone()
    }

    /// The server's end of one connection.
    pub fn peer(&self) -> Box<dyn Peer> {
        Box::new(FilesPeer {
            files: self.clone(),
            request: Vec::new(),
            answer: Vec::new(),
            answered: false,
        })
    }
}
// ANCHOR_END: files

/// A file's type and bytes.
struct File {
    content_type: String,
    body: Vec<u8>,
}

struct FilesPeer {
    files: HttpFiles,
    request: Vec<u8>,
    answer: Vec<u8>,
    answered: bool,
}

impl Peer for FilesPeer {
    fn receive(&mut self, data: &[u8]) {
        self.request.extend_from_slice(data);
        if self.answered || find(&self.request, END_OF_HEAD).is_none() {
            return;
        }
        self.answered = true;
        let head = String::from_utf8_lossy(&self.request).into_owned();
        let line = head.lines().next().unwrap_or_default().to_owned();
        let path = line.split(' ').nth(1).unwrap_or_default();
        let files = self.files.files.borrow();
        let (status, content_type, body) = match files.get(path) {
            Some(file) => ("200 OK", file.content_type.as_str(), file.body.as_slice()),
            None => ("404 Not Found", "text/plain", &b""[..]),
        };
        self.answer = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        self.answer.extend_from_slice(body);
        drop(files);
        self.files.requests.borrow_mut().push(line);
    }

    fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.answer)
    }

    fn closed(&self) -> bool {
        self.answered && self.answer.is_empty()
    }
}

// ANCHOR: client
/// An HTTP client in the test that dials the firmware: it sends one request,
/// keeps the response, and closes once the response is complete. A clone
/// shares the exchange, so the test keeps one to read the response.
#[derive(Clone)]
pub struct HttpRequest {
    state: Rc<RefCell<Exchange>>,
}

/// An HTTP response as the client received it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// Header names in lowercase, with their values.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// The first header called `name`, in lowercase.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}
// ANCHOR_END: client

struct Exchange {
    request: Vec<u8>,
    received: Vec<u8>,
    response: Option<HttpResponse>,
    ended: bool,
}

impl HttpRequest {
    fn new(request: String) -> Self {
        Self {
            state: Rc::new(RefCell::new(Exchange {
                request: request.into_bytes(),
                received: Vec::new(),
                response: None,
                ended: false,
            })),
        }
    }

    /// `GET path`.
    pub fn get(path: &str) -> Self {
        Self::new(format!(
            "GET {path} HTTP/1.1\r\nHost: lab-monitor\r\nConnection: close\r\n\r\n"
        ))
    }

    /// `POST path` with a form's fields, `body` already URL-encoded.
    pub fn post_form(path: &str, body: &str) -> Self {
        Self::new(format!(
            "POST {path} HTTP/1.1\r\nHost: lab-monitor\r\nConnection: close\r\n\
             Content-Type: application/x-www-form-urlencoded\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        ))
    }

    /// The response, once it is complete.
    pub fn response(&self) -> Option<HttpResponse> {
        self.state.borrow().response.clone()
    }

    /// Whether the firmware ended the connection.
    pub fn ended(&self) -> bool {
        self.state.borrow().ended
    }
}

/// The response in `received`, if it is complete: a head, and a body as long
/// as its `Content-Length`, or up to the end of the stream without one.
fn parse_response(received: &[u8], at_end: bool) -> Option<HttpResponse> {
    let head_end = find(received, END_OF_HEAD)?;
    let head = String::from_utf8_lossy(&received[..head_end]);
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_lowercase(), value.trim().to_owned()))
        .collect();
    let body = &received[head_end + END_OF_HEAD.len()..];
    let length = headers
        .iter()
        .find(|(key, _)| key == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok());
    let complete = match length {
        Some(length) => body.len() >= length,
        None => at_end,
    };
    complete.then(|| HttpResponse {
        status,
        body: body[..length.unwrap_or(body.len()).min(body.len())].to_vec(),
        headers,
    })
}

impl Peer for HttpRequest {
    fn receive(&mut self, data: &[u8]) {
        let mut state = self.state.borrow_mut();
        state.received.extend_from_slice(data);
        if state.response.is_none() {
            state.response = parse_response(&state.received, false);
        }
    }

    fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.state.borrow_mut().request)
    }

    fn closed(&self) -> bool {
        self.state.borrow().response.is_some()
    }

    fn ended(&mut self) {
        let mut state = self.state.borrow_mut();
        state.ended = true;
        if state.response.is_none() {
            state.response = parse_response(&state.received, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_response_is_complete_at_its_length() {
        let head =
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: text/plain\r\n\r\n";
        assert_eq!(parse_response(head, false), None);
        let full = [&head[..], b"hello"].concat();
        let response = parse_response(&full, false).unwrap();
        assert_eq!((response.status, response.text()), (200, "hello".into()));
        assert_eq!(response.header("content-type"), Some("text/plain"));
    }

    #[test]
    fn files_are_served_by_path() {
        let files = HttpFiles::new().file("/a.json", "application/json", b"{}");
        let mut peer = files.peer();
        peer.receive(b"GET /a.json HTTP/1.1\r\nHost: x\r\n\r\n");
        let answer = peer.take();
        assert!(peer.closed());
        let response = parse_response(&answer, true).unwrap();
        assert_eq!((response.status, response.body), (200, b"{}".to_vec()));
        let mut peer = files.peer();
        peer.receive(b"GET /b HTTP/1.1\r\n\r\n");
        assert_eq!(parse_response(&peer.take(), true).unwrap().status, 404);
        assert_eq!(
            files.requests(),
            ["GET /a.json HTTP/1.1", "GET /b HTTP/1.1"]
        );
    }
}
