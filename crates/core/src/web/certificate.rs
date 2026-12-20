//! The appliance's own certificate: self-signed, made on the core's first start and kept ever
//! after, so a browser that accepted it once, and a CLI that pinned it, keep trusting it. The one
//! exception: a certificate that lacks one of the appliance's names, as every one made before
//! `wrenway.local` and `wrenway.home.arpa` named it (#317), is replaced once, at the next start.
//!
//! It is kept as two PEM files next to the store, so whatever wipes the store's directory (a factory
//! reset) takes the certificate with it. It belongs to the box: the configuration file holds none,
//! so a restore keeps it, and only an install carries it, onto the box's disk. Development tools
//! read the same files: the Vite dev server serves the web UI with them, and the end-to-end tests
//! pin the browser to this certificate.

use std::{
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::Arc,
};

use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose,
    date_time_ymd,
};
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use x509_parser::extensions::GeneralName;

/// The file the certificate is kept in, next to the store.
pub const CERTIFICATE_FILE: &str = "certificate.pem";
/// The file its private key is kept in, readable only by the core's own user.
pub const PRIVATE_KEY_FILE: &str = "private-key.pem";
/// Both files, the certificate first: what a factory reset erases, in that order, since a private key
/// left without its certificate is replaced at the next start, but not the other way round.
pub const FILES: [&str; 2] = [CERTIFICATE_FILE, PRIVATE_KEY_FILE];

/// The appliance's name in its own DNS (RFC 8375's `home.arpa`), which every device on the LAN
/// side resolves, whatever its system: the name that works everywhere (#202).
pub(super) const NAME: &str = "router.home.arpa";

/// The appliance's name over mDNS: shorter, but only for a system that resolves `.local` over
/// mDNS, which a sandboxed browser or an Android phone may not.
pub(super) const MDNS_NAME: &str = "router.local";

/// The appliance's names: [`MDNS_NAME`] and [`NAME`], and the same two by the project's name,
/// `wrenway.local` and `wrenway.home.arpa`, which its mDNS responder and its DNS answer as well
/// (#317). A browser that came by any of them stays on it.
pub(super) const APPLIANCE_NAMES: [&str; 4] = [MDNS_NAME, NAME, "wrenway.local", "wrenway.home.arpa"];

/// The names the certificate covers: all of [`APPLIANCE_NAMES`]. `localhost` and the loopback
/// addresses are for a browser or tool on the same computer, as in development. No LAN address:
/// the LAN subnet may move, and the certificate stays.
pub(super) const NAMES: [&str; 7] = [
    APPLIANCE_NAMES[0],
    APPLIANCE_NAMES[1],
    APPLIANCE_NAMES[2],
    APPLIANCE_NAMES[3],
    "localhost",
    "127.0.0.1",
    "::1",
];

#[derive(Debug, thiserror::Error)]
#[error("the certificate in {dir}: {reason}")]
pub struct CertificateError {
    dir: PathBuf,
    reason: String,
}

/// The certificate, ready to serve HTTPS with.
#[derive(Debug)]
pub struct Certificate {
    path: PathBuf,
    pem: String,
    tls: Arc<ServerConfig>,
}

impl Certificate {
    /// The certificate kept in `dir`, made there first when it has none.
    ///
    /// A certificate whose private key is missing or doesn't match is refused, never replaced:
    /// a new certificate would break the trust of every browser and CLI that accepted the old one.
    /// A private key without its certificate is replaced: it was left by a first start that was
    /// cut off before the certificate was written, so nobody can have trusted it.
    ///
    /// A certificate that doesn't cover every one of [`NAMES`] is replaced, with its key, once:
    /// a browser opening the appliance by a name it lacks would be refused outright. The key is
    /// written first, so a replacement cut off in between leaves the old certificate, which is
    /// replaced again at the next start.
    pub fn load_or_create(dir: &Path) -> Result<Self, CertificateError> {
        let error = |reason: String| CertificateError { dir: dir.to_path_buf(), reason };
        let path = dir.join(CERTIFICATE_FILE);
        let pem = match std::fs::read_to_string(&path) {
            Ok(pem) => match lacks(&pem) {
                Some(name) => {
                    tracing::info!("the certificate doesn't name {name}: making a new one");
                    create(dir).map_err(error)?
                }
                None => pem,
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => create(dir).map_err(error)?,
            Err(e) => return Err(error(format!("{CERTIFICATE_FILE}: {e}"))),
        };
        let private_key = std::fs::read_to_string(dir.join(PRIVATE_KEY_FILE))
            .map_err(|e| error(format!("{PRIVATE_KEY_FILE}: {e}")))?;
        let tls = tls_config(&pem, &private_key).map_err(error)?;
        Ok(Certificate { path, pem, tls: Arc::new(tls) })
    }

    /// The file the certificate is kept in.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The certificate as PEM text, as it is kept and served.
    pub fn pem(&self) -> &str {
        &self.pem
    }

    /// What the HTTPS server needs: the certificate, its key, and the protocols it offers.
    pub(super) fn tls(&self) -> Arc<ServerConfig> {
        self.tls.clone()
    }
}

/// Writes a certificate and its private key into `dir`, as they are kept next to the store: the key
/// readable by the core's own user only. Each file is written whole or not at all.
pub(crate) fn write_pair(dir: &Path, pem: &str, private_key: &str) -> Result<(), String> {
    write(&dir.join(PRIVATE_KEY_FILE), private_key, Readable::ByOwnerOnly)?;
    write(&dir.join(CERTIFICATE_FILE), pem, Readable::ByAnyone)
}

/// The first of [`NAMES`] the certificate in `pem` doesn't cover, if any. None for text that isn't
/// a certificate, which loading refuses anyway.
fn lacks(pem: &str) -> Option<&'static str> {
    let (_, pem) = x509_parser::pem::parse_x509_pem(pem.as_bytes()).ok()?;
    let certificate = pem.parse_x509().ok()?;
    let covered: Vec<String> = match certificate.subject_alternative_name() {
        Ok(Some(names)) => names
            .value
            .general_names
            .iter()
            .filter_map(|name| match name {
                GeneralName::DNSName(dns) => Some(dns.to_ascii_lowercase()),
                GeneralName::IPAddress(b) if b.len() == 4 => <[u8; 4]>::try_from(*b).ok().map(|a| IpAddr::from(a).to_string()),
                GeneralName::IPAddress(b) if b.len() == 16 => <[u8; 16]>::try_from(*b).ok().map(|a| IpAddr::from(a).to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    NAMES.into_iter().find(|name| !covered.iter().any(|c| c == name))
}

/// Makes a new key and certificate in `dir`, and gives the certificate's PEM text.
fn create(dir: &Path) -> Result<String, String> {
    // ECDSA P-256 with SHA-256, rcgen's default: every browser and TLS library takes it.
    let key = KeyPair::generate().map_err(|e| format!("can't make a key: {e}"))?;
    let mut params = CertificateParams::new(NAMES.map(String::from)).map_err(|e| e.to_string())?;
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, NAMES[0]);
    // A leaf, saying so (CA:FALSE): Codex refuses a certificate that could sign others, even one it
    // was told to trust. And one for a web server, which Apple requires.
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    // Fixed dates, not the day it is made. The core reads no clock from its OS, and the appliance
    // may not know the time at first boot anyway. A computer whose clock runs behind (a dual-booted
    // Windows often does) rejects a certificate that starts later than its own today. Starting
    // before 1 July 2019 also keeps Apple's limit of 825 days away, which applies only to
    // certificates issued from then on. It never runs out; a factory reset replaces it.
    params.not_before = date_time_ymd(2000, 1, 1);
    params.not_after = date_time_ymd(9999, 12, 31);
    let certificate = params.self_signed(&key).map_err(|e| format!("can't make the certificate: {e}"))?;

    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // The certificate is written last: once it is there, both are.
    write(&dir.join(PRIVATE_KEY_FILE), &key.serialize_pem(), Readable::ByOwnerOnly)?;
    write(&dir.join(CERTIFICATE_FILE), &certificate.pem(), Readable::ByAnyone)?;
    Ok(certificate.pem())
}

/// Who may read a file the core writes.
enum Readable {
    /// The core's own user only, as for a private key.
    ByOwnerOnly,
    /// Whoever the OS lets by default.
    ByAnyone,
}

/// Writes a file whole or not at all: to a new file first, then renamed over the old name.
fn write(path: &Path, text: &str, readable: Readable) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let new = path.with_extension("pem.new");
    // A new file left by a write that was cut off is thrown away; there is usually none, so a
    // failure to remove it means nothing.
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    // The key is never readable by others, not even for a moment: on Unix the file is made with its
    // permissions, and on Windows they are set while it is still empty (a renamed file keeps them).
    #[cfg(unix)]
    if let Readable::ByOwnerOnly = readable {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(windows)]
    if let Readable::ByOwnerOnly = readable {
        std::os::windows::fs::OpenOptionsExt::access_mode(&mut options, super::owner_only::WRITE_AND_SET_PERMISSIONS);
    }
    let mut file = options.open(&new).map_err(fail)?;
    #[cfg(windows)]
    if let Readable::ByOwnerOnly = readable {
        super::owner_only::restrict(&file).map_err(fail)?;
    }
    #[cfg(not(any(unix, windows)))]
    let _ = readable;
    file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).map_err(fail)?;
    std::fs::rename(&new, path).map_err(fail)
}

fn tls_config(pem: &str, private_key: &str) -> Result<ServerConfig, String> {
    let certificate =
        CertificateDer::from_pem_slice(pem.as_bytes()).map_err(|e| format!("{CERTIFICATE_FILE} doesn't read: {e}"))?;
    let key = PrivateKeyDer::from_pem_slice(private_key.as_bytes())
        .map_err(|e| format!("{PRIVATE_KEY_FILE} doesn't read: {e}"))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .map_err(|e| match e {
            rustls::Error::InconsistentKeys(_) => format!("{PRIVATE_KEY_FILE} doesn't match {CERTIFICATE_FILE}"),
            e => format!("{PRIVATE_KEY_FILE}: {e}"),
        })?;
    // HTTP/2 when the browser offers it, HTTP/1.1 otherwise (WebSockets use HTTP/1.1).
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use x509_parser::{
        extensions::{GeneralName, ParsedExtension},
        prelude::{FromDer, X509Certificate},
    };

    use super::*;

    /// A certificate made in a fresh directory, as DER bytes for `X509Certificate::from_der`.
    fn made() -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let certificate = Certificate::load_or_create(dir.path()).unwrap();
        let (_, pem) = x509_parser::pem::parse_x509_pem(certificate.pem().as_bytes()).unwrap();
        pem.contents
    }

    #[test]
    fn the_first_start_makes_a_certificate_and_every_later_start_keeps_it() {
        let dir = tempfile::tempdir().unwrap();

        let first = Certificate::load_or_create(dir.path()).unwrap();
        let again = Certificate::load_or_create(dir.path()).unwrap();

        assert_eq!(again.pem(), first.pem());
        assert_eq!(first.path(), dir.path().join(CERTIFICATE_FILE));
        assert_eq!(std::fs::read_to_string(first.path()).unwrap(), first.pem());
    }

    #[test]
    fn every_appliance_gets_a_certificate_of_its_own() {
        let (one, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());

        let one = Certificate::load_or_create(one.path()).unwrap();
        let other = Certificate::load_or_create(other.path()).unwrap();

        assert_ne!(one.pem(), other.pem());
    }

    #[test]
    fn the_certificate_covers_the_appliances_names_and_this_computer_and_no_lan_address() {
        // Names only, so a new LAN subnet never brings a new certificate: the appliance's address on
        // the LAN is in no certificate, and nothing here depends on the subnet.
        let der = made();
        let (_, parsed) = X509Certificate::from_der(&der).unwrap();

        let names = parsed.subject_alternative_name().unwrap().unwrap().value;
        let dns: Vec<&str> = names
            .general_names
            .iter()
            .filter_map(|n| if let GeneralName::DNSName(d) = n { Some(*d) } else { None })
            .collect();
        let ips: Vec<IpAddr> = names
            .general_names
            .iter()
            .filter_map(|n| match n {
                GeneralName::IPAddress(b) if b.len() == 4 => Some(IpAddr::from(<[u8; 4]>::try_from(*b).unwrap())),
                GeneralName::IPAddress(b) if b.len() == 16 => Some(IpAddr::from(<[u8; 16]>::try_from(*b).unwrap())),
                _ => None,
            })
            .collect();

        assert_eq!(dns, ["router.local", "router.home.arpa", "wrenway.local", "wrenway.home.arpa", "localhost"]);
        assert_eq!(ips, ["127.0.0.1".parse::<IpAddr>().unwrap(), "::1".parse().unwrap()]);
    }

    #[test]
    fn the_certificate_is_a_leaf_for_a_web_server_not_an_authority() {
        let der = made();
        let (_, parsed) = X509Certificate::from_der(&der).unwrap();

        let constraints = parsed.basic_constraints().unwrap().expect("basic constraints, saying CA:FALSE");
        assert!(!constraints.value.ca);
        let usage = parsed.extended_key_usage().unwrap().expect("an extended key usage");
        assert!(usage.value.server_auth);
        assert!(
            parsed
                .extensions()
                .iter()
                .all(|e| !matches!(e.parsed_extension(), ParsedExtension::UnsupportedExtension { .. })),
            "only extensions every client knows"
        );
    }

    #[test]
    fn the_certificate_starts_long_before_it_was_made_and_never_runs_out() {
        let der = made();
        let (_, parsed) = X509Certificate::from_der(&der).unwrap();

        // Before 1 July 2019: Apple limits certificates issued from then on to 825 days.
        assert!(parsed.validity().not_before.to_datetime().year() < 2019);
        assert_eq!(parsed.validity().not_after.to_datetime().year(), 9999);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_cores_own_user_can_read_the_private_key() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();

        Certificate::load_or_create(dir.path()).unwrap();

        let mode = std::fs::metadata(dir.path().join(PRIVATE_KEY_FILE)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[cfg(windows)]
    #[test]
    fn only_the_cores_own_user_can_open_the_private_key_whatever_its_directory_allows() {
        use crate::web::owner_only::tests::{Access, current_user_sid, who_may_open};
        let dir = tempfile::tempdir().unwrap();

        Certificate::load_or_create(dir.path()).unwrap();

        assert_eq!(
            who_may_open(&dir.path().join(PRIVATE_KEY_FILE)),
            Access { inherits: false, accounts: vec![current_user_sid()] }
        );
    }

    #[test]
    fn a_certificate_whose_private_key_is_missing_is_refused_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let made = Certificate::load_or_create(dir.path()).unwrap();
        std::fs::remove_file(dir.path().join(PRIVATE_KEY_FILE)).unwrap();

        let error = Certificate::load_or_create(dir.path()).unwrap_err();

        assert!(error.to_string().contains(PRIVATE_KEY_FILE), "{error}");
        assert_eq!(std::fs::read_to_string(dir.path().join(CERTIFICATE_FILE)).unwrap(), made.pem());
    }

    #[test]
    fn a_private_key_that_is_not_the_certificates_is_refused() {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        Certificate::load_or_create(dir.path()).unwrap();
        Certificate::load_or_create(other.path()).unwrap();
        std::fs::copy(other.path().join(PRIVATE_KEY_FILE), dir.path().join(PRIVATE_KEY_FILE)).unwrap();

        let error = Certificate::load_or_create(dir.path()).unwrap_err();

        assert!(error.to_string().contains("doesn't match"), "{error}");
    }

    /// A certificate as the core made them before `wrenway.local` and `wrenway.home.arpa` (#317),
    /// with its key, kept in `dir`: its PEM text.
    fn made_before_the_wrenway_names(dir: &Path) -> String {
        let key = KeyPair::generate().unwrap();
        let old = ["router.local", "router.home.arpa", "localhost", "127.0.0.1", "::1"].map(String::from);
        let certificate = CertificateParams::new(old).unwrap().self_signed(&key).unwrap();
        write_pair(dir, &certificate.pem(), &key.serialize_pem()).unwrap();
        certificate.pem()
    }

    #[test]
    fn a_certificate_that_lacks_the_wrenway_names_is_replaced_once_by_one_that_names_all_four() {
        let dir = tempfile::tempdir().unwrap();
        let old = made_before_the_wrenway_names(dir.path());
        assert_eq!(lacks(&old), Some("wrenway.local"));

        let new = Certificate::load_or_create(dir.path()).unwrap();
        let again = Certificate::load_or_create(dir.path()).unwrap();

        assert_ne!(new.pem(), old);
        assert_eq!(lacks(new.pem()), None, "it names every one");
        assert_eq!(std::fs::read_to_string(new.path()).unwrap(), new.pem());
        assert_eq!(again.pem(), new.pem(), "kept from then on");
    }

    #[test]
    fn a_replacement_cut_off_after_its_new_key_is_made_again_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        made_before_the_wrenway_names(dir.path());
        // The new key written, and not yet its certificate.
        let key = KeyPair::generate().unwrap();
        write(&dir.path().join(PRIVATE_KEY_FILE), &key.serialize_pem(), Readable::ByOwnerOnly).unwrap();

        let made = Certificate::load_or_create(dir.path()).unwrap();

        assert_eq!(lacks(made.pem()), None);
        assert!(Certificate::load_or_create(dir.path()).is_ok(), "the new key and certificate match");
    }

    #[test]
    fn a_private_key_left_without_its_certificate_is_replaced_by_a_new_pair() {
        let dir = tempfile::tempdir().unwrap();
        Certificate::load_or_create(dir.path()).unwrap();
        std::fs::remove_file(dir.path().join(CERTIFICATE_FILE)).unwrap();

        let made = Certificate::load_or_create(dir.path()).unwrap();

        assert_eq!(std::fs::read_to_string(made.path()).unwrap(), made.pem());
        assert!(Certificate::load_or_create(dir.path()).is_ok(), "the new key and certificate match");
    }
}
