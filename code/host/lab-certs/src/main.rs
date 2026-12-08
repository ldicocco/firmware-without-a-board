//! Writes Chapter 19's test certificates to `code/host/certs/`: a CA of the
//! lab's own, a certificate for `localhost` that it signs, and an impostor's
//! certificate for the same name, signed by another CA. All keys are ECDSA on
//! P-256, which embedded-tls verifies without its `rsa` feature.
//!
//! The files are committed, so the firmware and the tests agree on them; run
//! `cargo run -p lab-certs` only to make new ones, then rebuild the firmware,
//! which carries the CA's certificate. The keys are for tests: never trust
//! this CA anywhere else.

use std::fs;
use std::path::{Path, PathBuf};

use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose,
    IsCa, Issuer, KeyPair, KeyUsagePurpose,
};
use time::OffsetDateTime;

// ANCHOR: certs
/// A CA: its own certificate, and what it signs with.
fn authority(
    name: &str,
) -> Result<(Certificate, Issuer<'static, KeyPair>), rcgen::Error> {
    let mut params = CertificateParams::new(Vec::new())?;
    params.distinguished_name.push(DnType::CommonName, name);
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    (params.not_before, params.not_after) = valid(2026, 2046);
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let certificate = params.self_signed(&key)?;
    Ok((certificate, Issuer::new(params, key)))
}

/// A server's certificate for `localhost`, signed by `issuer`, and its key.
fn server(
    issuer: &Issuer<'_, KeyPair>,
) -> Result<(Certificate, KeyPair), rcgen::Error> {
    let mut params = CertificateParams::new(vec!["localhost".into()])?;
    params
        .distinguished_name
        .push(DnType::CommonName, "localhost");
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.use_authority_key_identifier_extension = true;
    (params.not_before, params.not_after) = valid(2026, 2031);
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    Ok((params.signed_by(&key, issuer)?, key))
}
// ANCHOR_END: certs

/// From 1 January of `from` to 1 January of `to`, UTC.
fn valid(from: i32, to: i32) -> (OffsetDateTime, OffsetDateTime) {
    (
        rcgen::date_time_ymd(from, 1, 1),
        rcgen::date_time_ymd(to, 1, 1),
    )
}

/// Writes `name.der` and `name.pem` in `dir`.
fn write(dir: &Path, name: &str, der: &[u8], pem: &str) -> std::io::Result<()> {
    fs::write(dir.join(format!("{name}.der")), der)?;
    fs::write(dir.join(format!("{name}.pem")), pem)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../certs");
    fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;

    let (lab_ca, lab) = authority("Lab Monitor Test CA")?;
    let (localhost, key) = server(&lab)?;
    let (_, other) = authority("Someone Else's CA")?;
    let (impostor, impostor_key) = server(&other)?;

    write(&dir, "lab-ca", lab_ca.der(), &lab_ca.pem())?;
    write(&dir, "localhost", localhost.der(), &localhost.pem())?;
    write(
        &dir,
        "localhost-key",
        &key.serialize_der(),
        &key.serialize_pem(),
    )?;
    write(&dir, "impostor", impostor.der(), &impostor.pem())?;
    write(
        &dir,
        "impostor-key",
        &impostor_key.serialize_der(),
        &impostor_key.serialize_pem(),
    )?;
    println!("certs: written to {}", dir.display());
    Ok(())
}
