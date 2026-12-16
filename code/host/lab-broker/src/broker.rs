//! The broker's state: connections, sessions, retained messages, and the log
//! of what happened.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use crate::packet::{self, Connect, Packet, Publish, Will, kind, reason};

// ANCHOR: broker
/// An MQTT 5 broker for one lab: QoS 0 and 1, retained messages, wills,
/// sessions that outlive a connection, and `+` and `#` in filters. It keeps
/// no messages for a client while it is away, and it offers no QoS 2, no
/// topic aliases and no authentication. A clone shares the same broker.
#[derive(Clone, Default)]
pub struct Broker {
    state: Rc<RefCell<State>>,
}

/// An application message the broker accepted: from a client, from a will,
/// or from the broker's own [`Broker::publish`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The client that sent it, or `None` for the broker's own.
    pub from: Option<String>,
    pub topic: String,
    pub payload: Vec<u8>,
    pub qos: u8,
    pub retain: bool,
    /// Sent again after a reconnection: the client's DUP flag.
    pub dup: bool,
}
// ANCHOR_END: broker

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (QoS {}", self.topic, self.qos)?;
        if self.retain {
            f.write_str(", retained")?;
        }
        if self.dup {
            f.write_str(", again")?;
        }
        write!(f, "): {}", String::from_utf8_lossy(&self.payload))
    }
}

/// One network connection's end in the broker.
pub struct Connection {
    broker: Broker,
    id: usize,
}

#[derive(Default)]
struct State {
    links: BTreeMap<usize, Link>,
    sessions: BTreeMap<String, Session>,
    retained: BTreeMap<String, Vec<u8>>,
    messages: Vec<Message>,
    log: Vec<String>,
    next_link: usize,
    next_packet: u16,
    /// Topics whose next PUBLISH the broker takes without an answer, and then
    /// drops the connection.
    faults: Vec<String>,
}

/// A connection's state.
#[derive(Default)]
struct Link {
    received: Vec<u8>,
    out: Vec<u8>,
    /// The client, once it has connected.
    client: Option<String>,
    will: Option<Will>,
    /// The broker will close the connection once `out` is sent.
    closing: bool,
}

/// What the broker keeps of a client between its connections.
struct Session {
    /// Topic filters and the QoS granted for each.
    filters: Vec<(String, u8)>,
    /// Seconds the session outlives a connection; 0 ends it with the
    /// connection.
    expiry: u32,
    /// The connection the client is on now.
    link: Option<usize>,
}

impl Broker {
    pub fn new() -> Self {
        Self::default()
    }

    /// A new network connection to the broker.
    pub fn connect(&self) -> Connection {
        let mut state = self.state.borrow_mut();
        let id = state.next_link;
        state.next_link += 1;
        state.links.insert(id, Link::default());
        Connection {
            broker: self.clone(),
            id,
        }
    }

    /// Publishes `payload` on `topic` from the broker itself, at QoS 1: what
    /// a dashboard sends a device.
    pub fn publish(&self, topic: &str, payload: &[u8]) {
        let message = Message {
            from: None,
            topic: topic.to_owned(),
            payload: payload.to_vec(),
            qos: 1,
            retain: false,
            dup: false,
        };
        self.state.borrow_mut().accept("sent", message);
    }

    /// The message retained on `topic`.
    pub fn retained(&self, topic: &str) -> Option<Vec<u8>> {
        self.state.borrow().retained.get(topic).cloned()
    }

    /// Every message the broker accepted, in order.
    pub fn messages(&self) -> Vec<Message> {
        self.state.borrow().messages.clone()
    }

    /// What happened, one line an event, in order.
    pub fn log(&self) -> Vec<String> {
        self.state.borrow().log.clone()
    }

    /// A fault for tests: the next PUBLISH on `topic` gets no PUBACK, reaches
    /// nobody, and the broker drops the connection it came on.
    pub fn drop_next_publish(&self, topic: &str) {
        self.state.borrow_mut().faults.push(topic.to_owned());
    }
}

impl fmt::Debug for Broker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.state.borrow();
        f.debug_struct("Broker")
            .field("connections", &state.links.len())
            .field("sessions", &state.sessions.keys().collect::<Vec<_>>())
            .field("messages", &state.messages.len())
            .finish_non_exhaustive()
    }
}

impl Connection {
    /// Bytes from the client.
    pub fn receive(&mut self, data: &[u8]) {
        self.broker.state.borrow_mut().receive(self.id, data);
    }

    /// Bytes for the client.
    pub fn take(&mut self) -> Vec<u8> {
        let mut state = self.broker.state.borrow_mut();
        state
            .links
            .get_mut(&self.id)
            .map(|link| std::mem::take(&mut link.out))
            .unwrap_or_default()
    }

    /// Whether the broker has closed this connection and sent all it had.
    pub fn closed(&self) -> bool {
        let state = self.broker.state.borrow();
        state
            .links
            .get(&self.id)
            .is_none_or(|link| link.closing && link.out.is_empty())
    }

    /// The connection ended, closed by either side or broken.
    pub fn ended(&mut self) {
        self.broker.state.borrow_mut().ended(self.id);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.ended();
    }
}

impl State {
    fn note(&mut self, line: String) {
        self.log.push(line);
    }

    fn send(&mut self, id: usize, bytes: &[u8]) {
        if let Some(link) = self.links.get_mut(&id) {
            link.out.extend_from_slice(bytes);
        }
    }

    /// The client on connection `id`, for the log.
    fn who(&self, id: usize) -> String {
        self.links
            .get(&id)
            .and_then(|link| link.client.clone())
            .unwrap_or_else(|| format!("connection {id}"))
    }

    fn receive(&mut self, id: usize, data: &[u8]) {
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        link.received.extend_from_slice(data);
        // One packet at a time, as long as complete ones are waiting and the
        // connection is open.
        loop {
            let Some(link) = self.links.get_mut(&id).filter(|link| !link.closing)
            else {
                return;
            };
            let (first, start, len) = match packet::split(&link.received) {
                Ok(Some(found)) => found,
                Ok(None) => return,
                Err(error) => return self.close(id, format!("{error}")),
            };
            let bytes: Vec<u8> = link.received.drain(..start + len).collect();
            match Packet::decode(first, &bytes[start..]) {
                Ok(packet) => self.handle(id, packet),
                Err(error) => self.close(id, format!("{error}")),
            }
        }
    }

    fn handle(&mut self, id: usize, packet: Packet<'_>) {
        let connected = self
            .links
            .get(&id)
            .is_some_and(|link| link.client.is_some());
        match packet {
            Packet::Connect(connect) if !connected => self.connect(id, connect),
            Packet::Connect(_) => self.close(id, "a second CONNECT".into()),
            _ if !connected => self.close(id, "a packet before CONNECT".into()),
            Packet::Publish(publish) => self.publish(id, &publish),
            Packet::Puback => {}
            Packet::Subscribe(packet, filters) => self.subscribe(id, packet, &filters),
            Packet::Unsubscribe(packet, filters) => {
                let client = self.who(id);
                if let Some(session) = self.sessions.get_mut(&client) {
                    session
                        .filters
                        .retain(|(kept, _)| !filters.contains(&kept.as_str()));
                }
                let codes = vec![reason::SUCCESS; filters.len()];
                self.send(id, &packet::suback(kind::UNSUBACK << 4, packet, &codes));
            }
            Packet::Pingreq => {
                let client = self.who(id);
                self.note(format!("{client} pinged"));
                self.send(id, &packet::pingresp());
            }
            Packet::Disconnect(code) => {
                let client = self.who(id);
                let Some(link) = self.links.get_mut(&id) else {
                    return;
                };
                // Only a DISCONNECT that asks for it keeps the will.
                if code != reason::DISCONNECT_WITH_WILL {
                    link.will = None;
                }
                link.closing = true;
                self.note(format!("{client} disconnected"));
                self.leave(id);
            }
        }
    }

    // ANCHOR: connect
    fn connect(&mut self, id: usize, connect: Connect<'_>) {
        if connect.version != 5 || connect.client.is_empty() {
            self.send(id, &packet::connack(false, reason::UNSUPPORTED_VERSION));
            return self.close(id, "not an MQTT 5 client with a name".into());
        }
        let client = connect.client.to_owned();
        // A client that connects again takes its session over from the
        // connection it had, which the broker closes as if it had broken.
        let previous = self.sessions.get(&client).and_then(|session| session.link);
        if let Some(previous) = previous.filter(|&previous| previous != id) {
            self.send(previous, &packet::disconnect(reason::SESSION_TAKEN_OVER));
            self.close(previous, "taken over".into());
        }
        if connect.clean_start {
            self.sessions.remove(&client);
        }
        let present = self.sessions.contains_key(&client);
        let session = self.sessions.entry(client.clone()).or_insert(Session {
            filters: Vec::new(),
            expiry: 0,
            link: None,
        });
        session.expiry = connect.session_expiry;
        session.link = Some(id);
        let link = self.links.get_mut(&id).expect("an open connection");
        link.client = Some(client.clone());
        link.will = connect.will;
        let mut line = format!(
            "{client} connected: keep-alive {} s, session {}, ",
            connect.keep_alive,
            if present { "resumed" } else { "new" }
        );
        match &link.will {
            Some(will) => line += &format!("will on {}", will.topic),
            None => line += "no will",
        }
        self.note(line);
        self.send(id, &packet::connack(present, reason::SUCCESS));
    }
    // ANCHOR_END: connect

    fn publish(&mut self, id: usize, publish: &Publish<'_>) {
        let client = self.who(id);
        if publish.qos > 1 {
            self.send(id, &packet::disconnect(reason::QOS_NOT_SUPPORTED));
            return self.close(id, "QoS 2".into());
        }
        if let Some(fault) = self.faults.iter().position(|topic| topic == publish.topic)
        {
            self.faults.remove(fault);
            self.note(format!("{client}: lost a message on {}", publish.topic));
            return self.close(id, "dropped by the test".into());
        }
        if let Some(packet) = publish.packet {
            self.send(id, &packet::puback(packet));
        }
        let by = format!("{client} published");
        self.accept(
            &by,
            Message {
                from: Some(client),
                topic: publish.topic.to_owned(),
                payload: publish.payload.to_vec(),
                qos: publish.qos,
                retain: publish.retain,
                dup: publish.dup,
            },
        );
    }

    fn subscribe(&mut self, id: usize, packet: u16, filters: &[(&str, u8)]) {
        let client = self.who(id);
        let session = self
            .sessions
            .get_mut(&client)
            .expect("a connected client's session");
        // The broker grants QoS 1 at most.
        let granted: Vec<u8> = filters.iter().map(|&(_, qos)| qos.min(1)).collect();
        for (&(filter, _), &qos) in filters.iter().zip(&granted) {
            session.filters.retain(|(kept, _)| kept != filter);
            session.filters.push((filter.to_owned(), qos));
        }
        for &(filter, _) in filters {
            self.note(format!("{client} subscribed to {filter}"));
        }
        self.send(id, &packet::suback(kind::SUBACK << 4, packet, &granted));
        // The retained messages the new filters match, flagged as retained.
        let retained: Vec<(String, Vec<u8>)> = self
            .retained
            .iter()
            .filter(|(topic, _)| {
                filters
                    .iter()
                    .any(|&(filter, _)| packet::matches(filter, topic))
            })
            .map(|(topic, payload)| (topic.clone(), payload.clone()))
            .collect();
        for (topic, payload) in retained {
            let packet = self.packet_id();
            self.send(id, &packet::publish(&topic, Some(packet), true, &payload));
        }
    }

    fn packet_id(&mut self) -> u16 {
        self.next_packet = self.next_packet.checked_add(1).unwrap_or(1);
        self.next_packet
    }

    // ANCHOR: accept
    /// Keeps a message if it is retained, and sends it to every connected
    /// client with a matching filter, at the lower of the two QoS levels.
    fn accept(&mut self, by: &str, message: Message) {
        self.note(format!("{by} {message}"));
        if message.retain {
            if message.payload.is_empty() {
                self.retained.remove(&message.topic);
            } else {
                self.retained
                    .insert(message.topic.clone(), message.payload.clone());
            }
        }
        let deliveries: Vec<(usize, u8)> = self
            .sessions
            .values()
            .filter_map(|session| {
                let qos = session
                    .filters
                    .iter()
                    .filter(|(filter, _)| packet::matches(filter, &message.topic))
                    .map(|&(_, qos)| qos)
                    .max()?;
                Some((session.link?, qos.min(message.qos)))
            })
            .collect();
        for (link, qos) in deliveries {
            let packet = (qos > 0).then(|| self.packet_id());
            // Retained is set only on messages sent because of a subscription.
            let bytes =
                packet::publish(&message.topic, packet, false, &message.payload);
            self.send(link, &bytes);
        }
        self.messages.push(message);
    }
    // ANCHOR_END: accept

    /// Closes connection `id` for `why`, publishing its will.
    fn close(&mut self, id: usize, why: String) {
        let client = self.who(id);
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        if link.closing {
            return;
        }
        link.closing = true;
        self.note(format!("closed {client}'s connection: {why}"));
        self.leave(id);
    }

    /// The client on `id` is gone: its will, if it left one, and its session,
    /// unless it outlives the connection.
    fn leave(&mut self, id: usize) {
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        let will = link.will.take();
        let Some(client) = link.client.clone() else {
            return;
        };
        if let Some(will) = will {
            let by = format!("{client}'s will published");
            self.accept(
                &by,
                Message {
                    from: Some(client.clone()),
                    topic: will.topic,
                    payload: will.payload,
                    qos: will.qos.min(1),
                    retain: will.retain,
                    dup: false,
                },
            );
        }
        if let Some(session) = self.sessions.get_mut(&client)
            && session.link == Some(id)
        {
            session.link = None;
            if session.expiry == 0 {
                self.sessions.remove(&client);
            }
        }
    }

    fn ended(&mut self, id: usize) {
        let Some(link) = self.links.get(&id) else {
            return;
        };
        if !link.closing {
            let client = self.who(id);
            self.note(format!("{client}'s connection ended"));
            self.leave(id);
        }
        self.links.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::{encode, put_string, split};

    /// A CONNECT from `client`: MQTT 5, a session of 300 s, and a will.
    fn connect(client: &str, clean: bool) -> Vec<u8> {
        let mut body = Vec::new();
        put_string(&mut body, "MQTT");
        // Version 5; flags: will retained at QoS 1, will, clean start.
        body.extend_from_slice(&[5, 0x20 | 0x08 | 0x04 | u8::from(clean) << 1, 0, 10]);
        // Properties: the session expiry interval, 300 s.
        body.extend_from_slice(&[5, 0x11, 0, 0, 1, 44]);
        put_string(&mut body, client);
        // The will: no properties, a topic, a payload.
        body.push(0);
        put_string(&mut body, "lab/b/status");
        put_string(&mut body, "offline");
        encode(0x10, &body)
    }

    fn publish(topic: &str, packet: u16, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        put_string(&mut body, topic);
        body.extend_from_slice(&packet.to_be_bytes());
        body.push(0);
        body.extend_from_slice(payload);
        encode(0x32, &body)
    }

    fn subscribe(filter: &str) -> Vec<u8> {
        let mut body = vec![0, 1, 0];
        put_string(&mut body, filter);
        body.push(1);
        encode(0x82, &body)
    }

    /// The first bytes of each packet in `bytes`.
    fn kinds(bytes: &[u8]) -> Vec<u8> {
        let mut rest = bytes;
        let mut kinds = Vec::new();
        while let Ok(Some((first, start, len))) = split(rest) {
            kinds.push(first);
            rest = &rest[start + len..];
        }
        kinds
    }

    #[test]
    fn a_publish_reaches_subscribers_and_is_retained() {
        let broker = Broker::new();
        let mut device = broker.connect();
        device.receive(&connect("b", true));
        assert_eq!(kinds(&device.take()), [0x20]);
        let mut dashboard = broker.connect();
        dashboard.receive(&connect("d", true));
        dashboard.receive(&subscribe("lab/+/readings"));
        assert_eq!(kinds(&dashboard.take()), [0x20, 0x90]);

        device.receive(&publish("lab/b/readings", 7, b"{}"));
        assert_eq!(kinds(&device.take()), [0x40]);
        assert_eq!(kinds(&dashboard.take()), [0x32]);
        assert_eq!(broker.messages().len(), 1);
    }

    #[test]
    fn a_broken_connection_publishes_the_will_and_keeps_the_session() {
        let broker = Broker::new();
        let mut device = broker.connect();
        device.receive(&connect("b", true));
        device.receive(&subscribe("lab/b/set/+"));
        device.ended();
        assert_eq!(broker.retained("lab/b/status"), Some(b"offline".to_vec()));

        let mut again = broker.connect();
        again.receive(&connect("b", false));
        let answer = again.take();
        // CONNACK with the session present.
        assert_eq!(&answer[..4], [0x20, 5, 1, 0]);
        broker.publish("lab/b/set/limit", b"29");
        assert_eq!(kinds(&again.take()), [0x32]);
    }

    #[test]
    fn a_fault_drops_the_message_and_the_connection() {
        let broker = Broker::new();
        let mut device = broker.connect();
        device.receive(&connect("b", true));
        device.take();
        broker.drop_next_publish("lab/b/readings");
        device.receive(&publish("lab/b/readings", 7, b"{}"));
        assert!(device.take().is_empty());
        assert!(device.closed());
        assert_eq!(broker.messages()[0].topic, "lab/b/status");
    }
}
