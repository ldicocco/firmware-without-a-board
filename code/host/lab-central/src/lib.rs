//! Bluetooth LE without a radio, for Chapter 20's host tests.
//!
//! A BLE host such as trouble-host talks to its controller over HCI: commands
//! go down, events and data come back up. On the ESP32-S3 the controller is
//! esp-radio's `BleConnector`, which implements bt-hci's `Transport`. Here a
//! [`VirtualController`] implements the same trait on your computer. It answers
//! the commands a peripheral sends, keeps what it was asked to advertise, and
//! connects to a [`Central`] that a test drives: the test sees the
//! advertisement, connects, and exchanges ATT PDUs with the peripheral's GATT
//! server, as a phone would over the air.
//!
//! What it leaves out is the radio: no channels, no timing, no lost packets, one
//! connection, no pairing. What it keeps is every byte above the link layer.

pub mod advertisement;
mod client;
pub mod trace;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::future::poll_fn;
use std::rc::Rc;
use std::task::{Poll, Waker};

use bt_hci::transport::{Transport, WithIndicator};
use bt_hci::{
    ControllerToHostPacket, FromHciBytes, FromHciBytesError, HostToControllerPacket,
    WriteHci,
};

pub use advertisement::{AdField, Advertisement};
pub use client::{
    AttError, Characteristic, Client, Notification, Service, Uuid, properties,
};
pub use trace::{Entry, Sender};

/// The handle of the one connection the controller makes.
pub const HANDLE: u16 = 0x0040;
/// The L2CAP channel that carries ATT.
const ATT_CHANNEL: u16 = 0x0004;
/// The longest ACL payload the controller takes, and how many it buffers.
const ACL_LEN: u16 = 251;
const ACL_PACKETS: u8 = 4;

// ANCHOR: opcodes
/// The HCI commands the controller understands, by opcode: the group (OGF) in
/// the top six bits, the command (OCF) in the rest.
pub mod opcode {
    pub const DISCONNECT: u16 = 0x0406;
    pub const SET_EVENT_MASK: u16 = 0x0c01;
    pub const RESET: u16 = 0x0c03;
    pub const HOST_BUFFER_SIZE: u16 = 0x0c33;
    pub const HOST_NUMBER_OF_COMPLETED_PACKETS: u16 = 0x0c35;
    pub const SET_EVENT_MASK_PAGE_2: u16 = 0x0c63;
    pub const READ_BD_ADDR: u16 = 0x1009;
    pub const LE_SET_EVENT_MASK: u16 = 0x2001;
    pub const LE_READ_BUFFER_SIZE: u16 = 0x2002;
    pub const LE_READ_LOCAL_SUPPORTED_FEATURES: u16 = 0x2003;
    pub const LE_SET_RANDOM_ADDRESS: u16 = 0x2005;
    pub const LE_SET_ADVERTISING_PARAMETERS: u16 = 0x2006;
    pub const LE_SET_ADVERTISING_DATA: u16 = 0x2008;
    pub const LE_SET_SCAN_RESPONSE_DATA: u16 = 0x2009;
    pub const LE_SET_ADVERTISING_ENABLE: u16 = 0x200a;
    pub const LE_READ_FILTER_ACCEPT_LIST_SIZE: u16 = 0x200f;
    pub const LE_CLEAR_FILTER_ACCEPT_LIST: u16 = 0x2010;
}
// ANCHOR_END: opcodes

/// HCI status codes the controller uses.
pub mod status {
    pub const SUCCESS: u8 = 0x00;
    pub const UNKNOWN_COMMAND: u8 = 0x01;
    pub const COMMAND_DISALLOWED: u8 = 0x0c;
    pub const REMOTE_USER_TERMINATED: u8 = 0x13;
    pub const LOCAL_HOST_TERMINATED: u8 = 0x16;
}

/// What the controller and the central share: the link between them.
#[derive(Default)]
struct Link {
    /// The controller's public address, which Read BD_ADDR returns.
    public_address: [u8; 6],
    /// The address the host set with LE Set Random Address, if any.
    random_address: Option<[u8; 6]>,
    advertising_data: Vec<u8>,
    scan_response: Vec<u8>,
    advertising: bool,
    connected: bool,
    /// Why the last connection ended, and who ended it.
    disconnected: Option<Disconnected>,
    /// HCI packets for the host, with their H4 indicator byte.
    to_host: VecDeque<Vec<u8>>,
    host_waker: Option<Waker>,
    /// ATT PDUs from the peripheral, for the central.
    to_central: VecDeque<Vec<u8>>,
    central_waker: Option<Waker>,
    /// An L2CAP frame that arrives in more than one ACL packet.
    partial: Vec<u8>,
    /// Every command the host sent, by opcode, in order.
    commands: Vec<u16>,
    /// Every ATT PDU, both ways, and the test's notes.
    trace: Vec<Entry>,
}

/// How a connection ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disconnected {
    /// The peripheral's host asked its controller to disconnect.
    ByPeripheral { reason: u8 },
    /// The central went away.
    ByCentral,
}

/// The controller's side of the link, given to the BLE host as its transport.
pub struct VirtualController(Rc<RefCell<Link>>);

/// The other side: a central that a test drives.
pub struct Central(Rc<RefCell<Link>>);

/// A controller whose public address is `address` (least significant byte
/// first, as HCI sends it), and the central at the other end of its link.
#[must_use]
pub fn link(address: [u8; 6]) -> (VirtualController, Central) {
    let link = Rc::new(RefCell::new(Link {
        public_address: address,
        ..Link::default()
    }));
    (VirtualController(Rc::clone(&link)), Central(link))
}

/// Something the central cannot do in the link's present state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// Connecting needs a peripheral that advertises.
    NotAdvertising,
    /// Sending needs a connection.
    NotConnected,
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAdvertising => "the peripheral is not advertising",
            Self::NotConnected => "the central is not connected",
        })
    }
}

impl std::error::Error for LinkError {}

/// A packet the controller could not parse: a bug in the controller, since
/// it writes every packet it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MalformedHci(pub FromHciBytesError);

impl From<FromHciBytesError> for MalformedHci {
    fn from(error: FromHciBytesError) -> Self {
        Self(error)
    }
}

impl fmt::Display for MalformedHci {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a malformed HCI packet: {:?}", self.0)
    }
}

impl std::error::Error for MalformedHci {}

impl embedded_io::Error for MalformedHci {
    fn kind(&self) -> embedded_io::ErrorKind {
        embedded_io::ErrorKind::InvalidData
    }
}

// ANCHOR: transport
impl embedded_io::ErrorType for VirtualController {
    type Error = MalformedHci;
}

impl Transport for VirtualController {
    /// The next packet for the host: an event or ACL data, once there is one.
    async fn read<'a>(
        &self,
        rx: &'a mut [u8],
    ) -> Result<ControllerToHostPacket<'a>, MalformedHci> {
        let packet = poll_fn(|cx| {
            let mut link = self.0.borrow_mut();
            match link.to_host.pop_front() {
                Some(packet) => Poll::Ready(packet),
                None => {
                    link.host_waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        })
        .await;
        // A host whose buffer is too small for the packet cannot read it.
        let (filled, _) = rx
            .split_at_mut_checked(packet.len())
            .ok_or(MalformedHci(FromHciBytesError::InvalidSize))?;
        filled.copy_from_slice(&packet);
        let (packet, _) = ControllerToHostPacket::from_hci_bytes(filled)?;
        Ok(packet)
    }

    /// A command or ACL data from the host, as the bytes HCI's UART transport
    /// would carry.
    async fn write<T: HostToControllerPacket>(
        &self,
        packet: &T,
    ) -> Result<(), MalformedHci> {
        let mut bytes = Vec::with_capacity(packet.size() + 1);
        // Writing to a Vec cannot fail.
        let Ok(()) = WithIndicator::new(packet).write_hci(&mut bytes);
        let mut link = self.0.borrow_mut();
        match bytes.split_first() {
            Some((1, command)) => link.command(command),
            Some((2, acl)) => link.acl_from_host(acl),
            _ => {}
        }
        Ok(())
    }
}
// ANCHOR_END: transport

impl Link {
    // ANCHOR: command
    /// Answers an HCI command: opcode (2 bytes), length (1), parameters.
    fn command(&mut self, bytes: &[u8]) {
        let [lo, hi, _len, params @ ..] = bytes else {
            return;
        };
        let opcode = u16::from_le_bytes([*lo, *hi]);
        self.commands.push(opcode);
        match opcode {
            opcode::RESET => {
                self.advertising = false;
                self.complete(opcode, status::SUCCESS, &[]);
            }
            opcode::READ_BD_ADDR => {
                let address = self.public_address;
                self.complete(opcode, status::SUCCESS, &address);
            }
            opcode::LE_READ_BUFFER_SIZE => {
                let [len_lo, len_hi] = ACL_LEN.to_le_bytes();
                self.complete(opcode, status::SUCCESS, &[len_lo, len_hi, ACL_PACKETS]);
            }
            opcode::LE_READ_FILTER_ACCEPT_LIST_SIZE => {
                self.complete(opcode, status::SUCCESS, &[8]);
            }
            opcode::LE_READ_LOCAL_SUPPORTED_FEATURES => {
                self.complete(opcode, status::SUCCESS, &[0; 8]);
            }
            opcode::LE_SET_RANDOM_ADDRESS => {
                self.random_address = params.try_into().ok();
                self.complete(opcode, status::SUCCESS, &[]);
            }
            opcode::LE_SET_ADVERTISING_DATA | opcode::LE_SET_SCAN_RESPONSE_DATA => {
                let data = match params.split_first() {
                    Some((&len, data)) => data.get(..usize::from(len)).unwrap_or(data),
                    None => &[],
                };
                if opcode == opcode::LE_SET_ADVERTISING_DATA {
                    self.advertising_data = data.to_vec();
                } else {
                    self.scan_response = data.to_vec();
                }
                self.complete(opcode, status::SUCCESS, &[]);
            }
            opcode::LE_SET_ADVERTISING_ENABLE => {
                self.advertising = params.first() == Some(&1);
                self.wake_central();
                self.complete(opcode, status::SUCCESS, &[]);
            }
            opcode::DISCONNECT => self.disconnect_command(opcode),
            // The controller keeps no buffers for the host to count.
            opcode::HOST_NUMBER_OF_COMPLETED_PACKETS => {}
            opcode::SET_EVENT_MASK
            | opcode::SET_EVENT_MASK_PAGE_2
            | opcode::LE_SET_EVENT_MASK
            | opcode::HOST_BUFFER_SIZE
            | opcode::LE_SET_ADVERTISING_PARAMETERS
            | opcode::LE_CLEAR_FILTER_ACCEPT_LIST => {
                self.complete(opcode, status::SUCCESS, &[]);
            }
            // What a controller says about a command it does not have.
            _ => self.complete(opcode, status::UNKNOWN_COMMAND, &[]),
        }
    }

    /// Command Complete: one more command may be sent, this one's opcode, its
    /// status, and what it returns.
    fn complete(&mut self, opcode: u16, status: u8, returns: &[u8]) {
        let [lo, hi] = opcode.to_le_bytes();
        let mut params = vec![1, lo, hi, status];
        params.extend_from_slice(returns);
        self.event(0x0e, &params);
    }
    // ANCHOR_END: command

    /// Command Status, for a command whose result comes later as an event.
    fn status(&mut self, opcode: u16, status: u8) {
        let [lo, hi] = opcode.to_le_bytes();
        self.event(0x0f, &[status, 1, lo, hi]);
    }

    fn disconnect_command(&mut self, opcode: u16) {
        if self.connected {
            self.status(opcode, status::SUCCESS);
            self.end_connection(status::LOCAL_HOST_TERMINATED);
            self.disconnected = Some(Disconnected::ByPeripheral {
                reason: status::LOCAL_HOST_TERMINATED,
            });
            self.wake_central();
        } else {
            self.status(opcode, status::COMMAND_DISALLOWED);
        }
    }

    /// Disconnection Complete for the one connection.
    fn end_connection(&mut self, reason: u8) {
        self.connected = false;
        self.partial.clear();
        let [lo, hi] = HANDLE.to_le_bytes();
        self.event(0x05, &[status::SUCCESS, lo, hi, reason]);
    }

    /// An HCI event: its code, the length of its parameters, the parameters.
    fn event(&mut self, code: u8, params: &[u8]) {
        let len = u8::try_from(params.len())
            .expect("an HCI event's parameters fit 255 bytes");
        let mut packet = vec![4, code, len];
        packet.extend_from_slice(params);
        self.to_host.push_back(packet);
        if let Some(waker) = self.host_waker.take() {
            waker.wake();
        }
    }

    // ANCHOR: acl
    /// ACL data from the host: handle and flags (2 bytes), length (2), data.
    /// The data is an L2CAP frame, or a piece of one: its length (2), its
    /// channel (2), its payload, which on channel 4 is an ATT PDU.
    fn acl_from_host(&mut self, bytes: &[u8]) {
        let [handle_lo, handle_hi, _, _, data @ ..] = bytes else {
            return;
        };
        let continuing = handle_hi >> 4 & 0b11 == 0b01;
        if !continuing {
            self.partial.clear();
        }
        self.partial.extend_from_slice(data);
        // The controller has sent the packet: the host may use its buffer again.
        let handle = [*handle_lo, handle_hi & 0x0f];
        self.event(0x13, &[1, handle[0], handle[1], 1, 0]);

        let [len_lo, len_hi, cid_lo, cid_hi, payload @ ..] = self.partial.as_slice()
        else {
            return;
        };
        if payload.len() < usize::from(u16::from_le_bytes([*len_lo, *len_hi])) {
            return;
        }
        if u16::from_le_bytes([*cid_lo, *cid_hi]) == ATT_CHANNEL {
            let pdu = payload.to_vec();
            self.trace.push(Entry::Pdu {
                sender: Sender::Peripheral,
                bytes: pdu.clone(),
            });
            self.to_central.push_back(pdu);
            self.wake_central();
        }
        self.partial.clear();
    }

    /// An ATT PDU from the central, as one ACL packet to the host.
    fn acl_to_host(&mut self, pdu: &[u8]) {
        let l2cap_len = u16::try_from(pdu.len()).expect("an ATT PDU is short");
        let acl_len = l2cap_len + 4;
        assert!(
            acl_len <= ACL_LEN,
            "the central sends PDUs that fit one packet"
        );
        // Packet boundary 0b10: the first, automatically flushable, piece.
        let [handle_lo, handle_hi] = (HANDLE | 0b10 << 12).to_le_bytes();
        let mut packet = vec![2, handle_lo, handle_hi];
        packet.extend_from_slice(&acl_len.to_le_bytes());
        packet.extend_from_slice(&l2cap_len.to_le_bytes());
        packet.extend_from_slice(&ATT_CHANNEL.to_le_bytes());
        packet.extend_from_slice(pdu);
        self.to_host.push_back(packet);
        if let Some(waker) = self.host_waker.take() {
            waker.wake();
        }
    }
    // ANCHOR_END: acl

    fn wake_central(&mut self) {
        if let Some(waker) = self.central_waker.take() {
            waker.wake();
        }
    }
}

impl Central {
    // ANCHOR: central
    /// What the peripheral advertises, once it does.
    pub async fn advertisement(&self) -> Advertisement {
        poll_fn(|cx| {
            let mut link = self.0.borrow_mut();
            if link.advertising {
                Poll::Ready(Advertisement {
                    address: link.random_address.unwrap_or(link.public_address),
                    random: link.random_address.is_some(),
                    data: link.advertising_data.clone(),
                    scan_response: link.scan_response.clone(),
                })
            } else {
                link.central_waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }

    /// Connects to the advertising peripheral: its controller stops
    /// advertising and tells its host, with LE Connection Complete, that a
    /// central connected.
    pub fn connect(&self) -> Result<(), LinkError> {
        let mut link = self.0.borrow_mut();
        if !link.advertising {
            return Err(LinkError::NotAdvertising);
        }
        link.advertising = false;
        link.connected = true;
        link.disconnected = None;
        link.to_central.clear();
        let [handle_lo, handle_hi] = HANDLE.to_le_bytes();
        let mut params = vec![0x01, status::SUCCESS, handle_lo, handle_hi];
        // The peripheral's role, the central's random address.
        params.extend_from_slice(&[0x01, 0x01, 0x11, 0x22, 0x33, 0x44, 0x55, 0xc6]);
        // A 30 ms interval (24 × 1.25 ms), no latency, a 4 s supervision
        // timeout (400 × 10 ms), and the central's clock accuracy.
        params.extend_from_slice(&[24, 0, 0, 0, 0x90, 0x01, 0]);
        link.event(0x3e, &params);
        Ok(())
    }
    // ANCHOR_END: central

    /// Sends an ATT PDU to the peripheral.
    pub fn send(&self, pdu: &[u8]) -> Result<(), LinkError> {
        let mut link = self.0.borrow_mut();
        if !link.connected {
            return Err(LinkError::NotConnected);
        }
        link.trace.push(Entry::Pdu {
            sender: Sender::Central,
            bytes: pdu.to_vec(),
        });
        link.acl_to_host(pdu);
        Ok(())
    }

    /// The next ATT PDU from the peripheral, or `None` once the connection
    /// has ended and nothing is left to receive.
    pub async fn receive(&self) -> Option<Vec<u8>> {
        poll_fn(|cx| {
            let mut link = self.0.borrow_mut();
            match link.to_central.pop_front() {
                Some(pdu) => Poll::Ready(Some(pdu)),
                None if !link.connected => Poll::Ready(None),
                None => {
                    link.central_waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        })
        .await
    }

    /// Leaves: the peripheral's host hears Disconnection Complete.
    pub fn disconnect(&self) {
        let mut link = self.0.borrow_mut();
        if link.connected {
            link.end_connection(status::REMOTE_USER_TERMINATED);
            link.disconnected = Some(Disconnected::ByCentral);
        }
    }

    /// The opcodes of every command the peripheral's host has sent its
    /// controller so far, in order.
    #[must_use]
    pub fn commands(&self) -> Vec<u16> {
        self.0.borrow().commands.clone()
    }

    /// Adds a note to the trace, before what comes next.
    pub fn note(&self, note: impl Into<String>) {
        self.0.borrow_mut().trace.push(Entry::Note(note.into()));
    }

    /// Every ATT PDU the link carried so far, both ways, with the notes.
    #[must_use]
    pub fn trace(&self) -> Vec<Entry> {
        self.0.borrow().trace.clone()
    }

    /// How the last connection ended, if it has.
    #[must_use]
    pub fn disconnected(&self) -> Option<Disconnected> {
        self.0.borrow().disconnected
    }
}
