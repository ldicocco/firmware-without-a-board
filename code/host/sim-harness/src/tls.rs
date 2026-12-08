//! TLS 1.3 servers inside the test (Chapter 19): rustls's server, which needs
//! no sockets, wrapped around any [`Peer`], so that the firmware's TLS meets a
//! real implementation in emulated time.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::rc::Rc;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection};

use crate::SimError;
use crate::lan::Peer;

// ANCHOR: tls_server
/// A TLS 1.3 server with one certificate and its key: each connection is a
/// TLS session around the peer the caller gives. A clone shares the log.
#[derive(Clone)]
pub struct TlsServer {
    config: Arc<ServerConfig>,
    log: Rc<RefCell<Vec<String>>>,
}

impl TlsServer {
    /// A server with `certificate` (DER) and its PKCS #8 `key` (DER).
    pub fn new(certificate: &[u8], key: &[u8]) -> Result<Self, SimError> {
        let setup = |error: rustls::Error| SimError::Setup(format!("TLS: {error}"));
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
        // ring has no post-quantum key exchange, which is why rustls deprecates
        // its provider; embedded-tls offers P-256 only, so it would go unused.
        #[expect(deprecated, reason = "ring, which builds without a C toolchain")]
        let provider = rustls::crypto::ring::default_provider();
        let config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(setup)?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(certificate.to_vec())], key)
            .map_err(setup)?;
        Ok(Self {
            config: Arc::new(config),
            log: Rc::default(),
        })
    }

    /// The server's end of one connection: TLS around `inner`.
    pub fn wrap(&self, inner: Box<dyn Peer>) -> Box<dyn Peer> {
        let connection = ServerConnection::new(Arc::clone(&self.config))
            .expect("a server connection from a valid configuration");
        Box::new(TlsPeer {
            connection,
            inner,
            log: Rc::clone(&self.log),
            failed: false,
            done: false,
            close_sent: false,
        })
    }

    /// What happened to each session: `handshake: TLSv1_3,
    /// Some(TLS13_AES_128_GCM_SHA256)`; `failed: ...` with rustls's reason; or
    /// `ended during the handshake` when the client closed without a word.
    pub fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }
}
// ANCHOR_END: tls_server

struct TlsPeer {
    connection: ServerConnection,
    inner: Box<dyn Peer>,
    log: Rc<RefCell<Vec<String>>>,
    failed: bool,
    /// The handshake has finished and been logged.
    done: bool,
    close_sent: bool,
}

impl TlsPeer {
    /// Moves what the inner peer has to say into TLS records, and closes the
    /// session once the inner peer has closed.
    fn pump(&mut self) {
        if self.failed || self.connection.is_handshaking() {
            return;
        }
        let plain = self.inner.take();
        if !plain.is_empty() {
            let _ = self.connection.writer().write_all(&plain);
        }
        if self.inner.closed() && !self.close_sent {
            self.connection.send_close_notify();
            self.close_sent = true;
        }
    }
}

impl Peer for TlsPeer {
    fn receive(&mut self, mut data: &[u8]) {
        while !data.is_empty() && !self.failed {
            if self.connection.read_tls(&mut data).is_err() {
                break;
            }
            if let Err(error) = self.connection.process_new_packets() {
                self.log.borrow_mut().push(format!("failed: {error}"));
                self.failed = true;
                return;
            }
        }
        if !self.done && !self.connection.is_handshaking() {
            self.done = true;
            let version = self.connection.protocol_version();
            let suite = self.connection.negotiated_cipher_suite();
            self.log.borrow_mut().push(format!(
                "handshake: {:?}, {:?}",
                version.unwrap_or(rustls::ProtocolVersion::Unknown(0)),
                suite.map(|suite| suite.suite())
            ));
        }
        // Until the client's close_notify, the reader ends with `WouldBlock`;
        // what it read before that is in `plain` either way.
        let mut plain = Vec::new();
        let _ = self.connection.reader().read_to_end(&mut plain);
        if !plain.is_empty() {
            self.inner.receive(&plain);
        }
        self.pump();
    }

    fn take(&mut self) -> Vec<u8> {
        self.pump();
        let mut records = Vec::new();
        while self.connection.wants_write() {
            if self.connection.write_tls(&mut records).is_err() {
                break;
            }
        }
        records
    }

    fn closed(&self) -> bool {
        (self.failed || self.close_sent) && !self.connection.wants_write()
    }

    fn ended(&mut self) {
        if self.connection.is_handshaking() && !self.failed {
            self.log
                .borrow_mut()
                .push("ended during the handshake".into());
        }
        self.inner.ended();
    }
}
