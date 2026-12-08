//! Chapter 18's collector: takes the Lab Monitor's TCP connections, one at a
//! time, and prints every line of telemetry they carry.
//!
//!     cargo run -p lab-collector [-- ADDRESS]
//!
//! It listens on 127.0.0.1:7878 unless given another address, such as
//! 0.0.0.0:7878 for a board on your network.

// ANCHOR: collector
use std::io::{self, BufRead, BufReader};
use std::net::TcpListener;

fn main() -> io::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:7878".to_owned());
    let listener = TcpListener::bind(&address)?;
    println!("collector: listening on {address}");
    for stream in listener.incoming() {
        let stream = stream?;
        let peer = stream.peer_addr()?;
        println!("collector: {peer} connected");
        for line in BufReader::new(stream).lines() {
            match line {
                Ok(line) => println!("{line}"),
                Err(error) => {
                    println!("collector: {peer}: {error}");
                    break;
                }
            }
        }
        println!("collector: {peer} closed");
    }
    Ok(())
}
// ANCHOR_END: collector
