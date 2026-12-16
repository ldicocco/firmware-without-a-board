//! Chapter 19's broker on a real port: the Lab Monitor connects to it from
//! esp32sim (`--net nat`) or from a board, and it prints everything that
//! happens. A line typed as `TOPIC PAYLOAD` publishes PAYLOAD on TOPIC, which
//! is how you send the device a command:
//!
//!     cargo run -p lab-broker [-- ADDRESS]
//!     lab/bench-3/set/limit 29.5
//!
//! It listens on 127.0.0.1:1883 unless given another address, such as
//! 0.0.0.0:1883 for a board on your network.

// ANCHOR: main
use std::io::{self, BufRead, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use lab_broker::{Broker, Connection};

fn main() -> io::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:1883".to_owned());
    let listener = TcpListener::bind(&address)?;
    listener.set_nonblocking(true)?;
    println!("broker: listening on {address}");

    // The broker is single-threaded: the console's lines come to it.
    let (typed, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if typed.send(line).is_err() {
                break;
            }
        }
    });

    let broker = Broker::new();
    let mut clients: Vec<(TcpStream, Connection)> = Vec::new();
    let mut printed = 0;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(true)?;
                clients.push((stream, broker.connect()));
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
        }
        for line in lines.try_iter() {
            match line.split_once(' ') {
                Some((topic, payload)) => broker.publish(topic, payload.as_bytes()),
                None => println!("broker: type a topic, a space and a payload"),
            }
        }
        // Each connection's bytes in, the broker's answers out; a connection
        // that ended, on either side, leaves the list.
        clients.retain_mut(|(stream, connection)| exchange(stream, connection));
        let log = broker.log();
        for line in &log[printed..] {
            println!("broker: {line}");
        }
        printed = log.len();
        thread::sleep(Duration::from_millis(5));
    }
}

/// Moves one connection's waiting bytes both ways; false once it has ended.
fn exchange(stream: &mut TcpStream, connection: &mut Connection) -> bool {
    let mut buffer = [0; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => return false,
            Ok(len) => connection.receive(&buffer[..len]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
            Err(_) => return false,
        }
    }
    let out = connection.take();
    if !out.is_empty() && stream.write_all(&out).is_err() {
        return false;
    }
    !connection.closed()
}
// ANCHOR_END: main
