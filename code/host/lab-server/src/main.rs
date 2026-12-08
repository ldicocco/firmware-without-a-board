//! The lab's server for Chapter 19's `ch19_fetch`: one JSON document, the lab's
//! profile, over HTTP on 127.0.0.1:8080 and over HTTPS on 127.0.0.1:8443, with
//! the certificate for `localhost` that the lab's test CA signed. Each
//! connection gets one answer and is closed.
//!
//! `cargo run -p lab-server`, then run the firmware with esp32sim's NAT.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

/// The profile the server gives.
const PROFILE: &str =
    r#"{"name":"Bench 3","timezone":"Europe/Berlin","utc_offset_minutes":60}"#;

/// The certificate and its key, made by `cargo run -p lab-certs`.
const CERTIFICATE: &[u8] = include_bytes!("../../certs/localhost.der");
const KEY: &[u8] = include_bytes!("../../certs/localhost-key.der");

// ANCHOR: answer
/// Reads one request's head and answers it: the profile for `GET
/// /profile.json`, 404 for anything else.
fn answer(stream: &mut (impl Read + Write)) -> io::Result<String> {
    let mut reader = BufReader::new(&mut *stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    // The rest of the head, up to the blank line.
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        line.clear();
    }
    let request_line = request_line.trim_end().to_owned();
    let (status, body) = if request_line.starts_with("GET /profile.json ") {
        ("200 OK", PROFILE)
    } else {
        ("404 Not Found", "")
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()?;
    Ok(request_line)
}
// ANCHOR_END: answer

fn serve_http(listener: &TcpListener) {
    for stream in listener.incoming() {
        let result = stream.and_then(|mut stream| {
            let peer = stream.peer_addr()?;
            answer(&mut stream).map(|request| (peer, request))
        });
        match result {
            Ok((peer, request)) => println!("server: http  {peer} {request:?}"),
            Err(error) => println!("server: http: {error}"),
        }
    }
}

// ANCHOR: https
fn serve_https(listener: &TcpListener, config: &Arc<ServerConfig>) {
    for stream in listener.incoming() {
        let result = stream.and_then(|stream: TcpStream| {
            let peer = stream.peer_addr()?;
            let connection =
                ServerConnection::new(Arc::clone(config)).map_err(io::Error::other)?;
            let mut tls = StreamOwned::new(connection, stream);
            let request = answer(&mut tls)?;
            let suite = tls.conn.negotiated_cipher_suite();
            let version = tls.conn.protocol_version();
            tls.conn.send_close_notify();
            tls.flush()?;
            Ok((peer, request, suite, version))
        });
        match result {
            Ok((peer, request, Some(suite), Some(version))) => println!(
                "server: https {peer} {request:?} ({version:?}, {:?})",
                suite.suite()
            ),
            Ok((peer, request, ..)) => println!("server: https {peer} {request:?}"),
            Err(error) => println!("server: https: {error}"),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY.to_vec()));
    // ring has no post-quantum key exchange, which is why rustls deprecates its
    // provider; embedded-tls offers P-256 only, so it would go unused anyway.
    #[expect(deprecated, reason = "ring, which builds without a C toolchain")]
    let provider = rustls::crypto::ring::default_provider();
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(CERTIFICATE.to_vec())], key)?;
    // ANCHOR_END: https
    let config = Arc::new(config);

    let http = TcpListener::bind("127.0.0.1:8080")?;
    let https = TcpListener::bind("127.0.0.1:8443")?;
    println!("server: http on 127.0.0.1:8080, https on 127.0.0.1:8443");
    thread::spawn(move || serve_http(&http));
    serve_https(&https, &config);
    Ok(())
}
