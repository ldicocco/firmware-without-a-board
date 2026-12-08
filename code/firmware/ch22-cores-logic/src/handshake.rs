//! The computation of a TLS 1.3 handshake without its network. What makes a
//! handshake slow on a microcontroller is arithmetic on the P-256 curve, done
//! in software: embedded-tls uses the same `p256` crate. Chapter 22 needs that
//! cost, not a server, so this is the cost alone, and the same on every run.

use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::{PublicKey, SecretKey, ecdh};

/// Fixed keys: nothing here is secret, and a run must repeat exactly.
const CLIENT: [u8; 32] = [0x11; 32];
const SERVER: [u8; 32] = [0x22; 32];
const AUTHORITY: [u8; 32] = [0x33; 32];

// ANCHOR: handshake
/// The keys of both sides, made once; each [`Handshake::run`] then does a
/// handshake's elliptic-curve work.
pub struct Handshake {
    client: SecretKey,
    server: PublicKey,
    authority: VerifyingKey,
    transcript: [u8; 32],
    signature: Signature,
}

impl Handshake {
    /// The keys, and a signature for the client to check.
    pub fn new() -> Result<Self, p256::elliptic_curve::Error> {
        let signing = SigningKey::from(SecretKey::from_slice(&AUTHORITY)?);
        let transcript = *b"ClientHello..ServerHello..Finish";
        Ok(Self {
            client: SecretKey::from_slice(&CLIENT)?,
            server: SecretKey::from_slice(&SERVER)?.public_key(),
            authority: *signing.verifying_key(),
            signature: signing.sign(&transcript),
            transcript,
        })
    }

    /// What the client computes in a handshake: its key share (one point
    /// multiplication), the shared secret with the server's share (one more),
    /// and two signatures checked, the certificate's and the handshake's (two
    /// double multiplications). Returns the shared secret.
    pub fn run(&self) -> Result<[u8; 32], p256::ecdsa::Error> {
        let _share = self.client.public_key();
        let shared = ecdh::diffie_hellman(
            self.client.to_nonzero_scalar(),
            self.server.as_affine(),
        );
        for _ in 0..2 {
            self.authority.verify(&self.transcript, &self.signature)?;
        }
        Ok((*shared.raw_secret_bytes()).into())
    }
}
// ANCHOR_END: handshake

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_agree_on_the_secret() {
        let handshake = Handshake::new().unwrap();
        let ours = handshake.run().unwrap();
        let server = SecretKey::from_slice(&SERVER).unwrap();
        let theirs = ecdh::diffie_hellman(
            server.to_nonzero_scalar(),
            handshake.client.public_key().as_affine(),
        );
        assert_eq!(ours, <[u8; 32]>::from(*theirs.raw_secret_bytes()));
    }

    #[test]
    fn a_handshake_repeats_exactly() {
        let handshake = Handshake::new().unwrap();
        assert_eq!(handshake.run().unwrap(), handshake.run().unwrap());
    }

    #[test]
    fn a_forged_signature_is_refused() {
        let mut handshake = Handshake::new().unwrap();
        handshake.transcript[0] ^= 1;
        assert!(handshake.run().is_err());
    }
}
