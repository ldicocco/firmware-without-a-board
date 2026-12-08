//! What embedded-tls asks of the chip: random numbers, the time to check a
//! certificate's validity against, and the certificate the device trusts.

use core::sync::atomic::{AtomicU32, Ordering};

use embedded_tls::pki::CertVerifier;
use embedded_tls::{
    Aes128GcmSha256, Certificate, CryptoProvider, CryptoRngCore, TlsClock, TlsError,
    TlsVerifier,
};
use esp_hal::rng::Rng;

use ch18_wifi_logic::UnixTime;

// ANCHOR: anchor
/// The one certificate the device trusts: the lab's own CA, from
/// `code/host/certs/` (`cargo run -p lab-certs` makes them). A server's
/// certificate must be signed by it, for the name the device dialed.
pub const LAB_CA: &[u8] = include_bytes!("../../../host/certs/lab-ca.der");
// ANCHOR_END: anchor

// ANCHOR: rng
/// The chip's random number generator in the shape embedded-tls asks for.
/// Espressif documents its numbers as true random while the radio is on, and
/// the handshake happens only once the station has joined.
pub struct ChipRng(Rng);

impl ChipRng {
    pub fn new() -> Self {
        Self(Rng::new())
    }
}

impl Default for ChipRng {
    fn default() -> Self {
        Self::new()
    }
}

impl rand_core::RngCore for ChipRng {
    fn next_u32(&mut self) -> u32 {
        self.0.random()
    }

    fn next_u64(&mut self) -> u64 {
        u64::from(self.0.random()) << 32 | u64::from(self.0.random())
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        self.0.read(dest);
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

/// A promise to the compiler that these numbers are fit for keys.
impl rand_core::CryptoRng for ChipRng {}
// ANCHOR_END: rng

// ANCHOR: clock
/// The wall time in Unix seconds, 0 until SNTP has set it.
static UNIX_SECONDS: AtomicU32 = AtomicU32::new(0);

/// The time certificates are checked at. embedded-tls asks a type, not a
/// value, so the time lives in a static that SNTP's result sets.
pub struct WallTime;

impl WallTime {
    pub fn set(now: UnixTime) {
        let seconds = u32::try_from(now.as_secs()).unwrap_or(u32::MAX);
        UNIX_SECONDS.store(seconds, Ordering::Relaxed);
    }
}

impl TlsClock for WallTime {
    /// `None` before the time is known: embedded-tls then checks no validity
    /// at all, which a device must not settle for once it can know better.
    fn now() -> Option<u64> {
        match UNIX_SECONDS.load(Ordering::Relaxed) {
            0 => None,
            seconds => Some(u64::from(seconds)),
        }
    }
}
// ANCHOR_END: clock

// ANCHOR: provider
/// The largest certificate the verifier keeps while the handshake runs, in
/// bytes; the lab's server sends one of 405.
const CERT_SIZE: usize = 1024;

/// What the handshake asks of the device: random numbers, and a verifier that
/// trusts [`LAB_CA`] and checks validity at [`WallTime`].
pub struct LabTrust {
    rng: ChipRng,
    verifier: CertVerifier<'static, Aes128GcmSha256, WallTime, CERT_SIZE>,
}

impl LabTrust {
    pub fn new(rng: ChipRng) -> Self {
        Self {
            rng,
            verifier: CertVerifier::new(Certificate::X509(LAB_CA)),
        }
    }
}

impl CryptoProvider for LabTrust {
    type CipherSuite = Aes128GcmSha256;
    type Signature = &'static [u8];

    fn rng(&mut self) -> impl CryptoRngCore {
        &mut self.rng
    }

    fn verifier(
        &mut self,
    ) -> Result<&mut impl TlsVerifier<Self::CipherSuite>, TlsError> {
        Ok(&mut self.verifier)
    }
}
// ANCHOR_END: provider
