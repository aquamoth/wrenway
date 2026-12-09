//! The fake internet's certificates, made once per run with `rcgen`: a test CA, which each box's
//! trust store holds (never the shipped image's), a certificate for the internet check's host
//! signed by it, and one for the same host that no trust store knows, as a captive upstream serves.

use std::sync::OnceLock;

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose,
};

/// The host the HAL's internet check opens HTTPS to, which the fake internet answers for.
pub const CHECK_HOST: &str = "github.com";

/// The run's certificates, as PEM.
#[derive(Debug)]
pub struct Certificates {
    /// The test CA's certificate, for a box's trust store.
    pub ca: String,
    /// The check host's certificate signed by the test CA, then its private key.
    pub trusted: String,
    /// A self-signed certificate for the check host, then its private key.
    pub unknown: String,
}

/// The run's certificates, made on first use.
pub fn certificates() -> &'static Certificates {
    static MADE: OnceLock<Certificates> = OnceLock::new();
    MADE.get_or_init(|| make().unwrap_or_else(|e| panic!("can't make the fake internet's certificates: {e}")))
}

fn make() -> Result<Certificates, rcgen::Error> {
    let ca_key = KeyPair::generate()?;
    let mut ca = CertificateParams::new(Vec::<String>::new())?;
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.distinguished_name.push(DnType::CommonName, "Wrenway behaviour suite test CA");
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
    let ca_certificate = ca.self_signed(&ca_key)?;
    let issuer = Issuer::new(ca, ca_key);

    let host = || -> Result<(CertificateParams, KeyPair), rcgen::Error> {
        let mut params = CertificateParams::new(vec![CHECK_HOST.to_string()])?;
        params.distinguished_name.push(DnType::CommonName, CHECK_HOST);
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        Ok((params, KeyPair::generate()?))
    };
    let (params, key) = host()?;
    let trusted = format!("{}{}", params.signed_by(&key, &issuer)?.pem(), key.serialize_pem());
    let (params, key) = host()?;
    let unknown = format!("{}{}", params.self_signed(&key)?.pem(), key.serialize_pem());
    Ok(Certificates { ca: ca_certificate.pem(), trusted, unknown })
}
