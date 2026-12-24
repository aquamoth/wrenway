//! How the core fetches what the project publishes, the plugins and the versions of Wrenway: over
//! HTTPS, or in development and in the lab from a folder.
//!
//! **A download** stays on HTTPS, redirects included, stops at the size it was said to have, and is
//! given up once a while (`stalled`) brings no more than a trickle, or once it has taken as long as its
//! size does at the lowest rate that is of use ([`SLOWEST`]), so that no server can hold up what is
//! fetched after it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::Instant,
};
use wrenway_upgrade_file::{Sha256, Trust};

/// How much a download must bring in the time it may stall, unless less is left.
const TRICKLE: u64 = 64 * 1024;

/// How much a whole download must bring in each the time it may stall on average,
/// after a first one to spare: 4 MiB a minute, about half a megabit per second. So 30 MB may take 8
/// minutes, and the largest index a minute and a half.
const SLOWEST: u64 = 4 * 1024 * 1024;

/// How many times a server may send the core on to another address.
const MOST_REDIRECTS: usize = 5;

/// A place files are fetched from.
pub struct Place(From);

enum From {
    /// The address that a file's name is put behind.
    Web {
        client: reqwest::Client,
        base: String,
    },
    Folder(PathBuf),
}

/// Why something couldn't be had from the source.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Trouble {
    /// It couldn't be fetched whole: there is no internet, the server has no such file, or it stalled.
    /// It may work later.
    #[error("{0}")]
    Unreachable(String),
    /// What came isn't what it should be: another try would bring the same.
    #[error("{0}")]
    Refused(String),
    /// The index is of a format this Wrenway doesn't know.
    #[error("{0}")]
    TooNew(String),
    /// The router failed at it: its disk.
    #[error("{0}")]
    Failed(String),
}

impl Place {
    /// The place `text` names: the address of a folder on the web, over HTTPS, checked with the
    /// certificate authorities the box trusts, or the absolute path of one on this computer.
    pub fn named(text: &str) -> Result<Place, String> {
        if text.contains("://") {
            let mut roots = rustls::RootCertStore::empty();
            let found = rustls_native_certs::load_native_certs();
            let (_, unread) = roots.add_parsable_certificates(found.certs);
            if roots.is_empty() || unread > 0 {
                tracing::warn!("the certificate authorities read: {}, not read: {unread}", roots.len());
            }
            return Place::web(text, roots);
        }
        let folder = PathBuf::from(text);
        match folder.is_absolute() {
            true => Ok(Place(From::Folder(folder))),
            false => Err(format!("{text} is neither an https:// address nor an absolute path")),
        }
    }

    /// The folder on the web at `base`, whose server shows a certificate one of `roots` stands for.
    pub fn web(base: &str, roots: rustls::RootCertStore) -> Result<Place, String> {
        if !base.starts_with("https://") {
            return Err(format!("{base} isn't an https:// address"));
        }
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let redirects = reqwest::redirect::Policy::custom(|attempt| match attempt.url().scheme() {
            "https" if attempt.previous().len() <= MOST_REDIRECTS => attempt.follow(),
            "https" => attempt.error("it sends the router on without end"),
            _ => attempt.error("it leads away from https"),
        });
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(tls)
            .https_only(true)
            .redirect(redirects)
            .no_proxy()
            // Nothing of this router: not even its version.
            .user_agent("Wrenway")
            .connect_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Place(From::Web { client, base: format!("{}/", base.trim_end_matches('/')) }))
    }

    /// Whether it is on the web, and not a folder on this computer.
    pub fn is_web(&self) -> bool {
        matches!(self.0, From::Web { .. })
    }

    /// Whose signatures are taken on what comes from here: `trust`'s, and of a folder on this computer
    /// also the keys beside its files, laid out as the image's are (`upgrade-keys/`), so development
    /// needs no key of anyone's.
    pub fn trust(&self, trust: &Trust) -> Trust {
        let mut trust = trust.clone();
        if let From::Folder(folder) = &self.0 {
            trust.keys.extend(Trust::read(folder).keys);
        }
        trust
    }

    /// The file `name`, whole: at most `most` bytes.
    pub async fn bytes(&self, name: &str, most: u64, stalled: Duration) -> Result<Vec<u8>, Trouble> {
        let mut reading = self.read(name, most, stalled).await?;
        let mut bytes = Vec::new();
        while let Some(piece) = reading.next().await? {
            bytes.extend_from_slice(&piece);
        }
        Ok(bytes)
    }

    /// Fetches the file `name`, of `size` bytes, to the file `to`, and answers its SHA-256.
    /// `progress` hears how much of it is here, in percent. What is there of one that didn't come
    /// whole is the caller's to delete.
    pub async fn file(
        &self,
        name: &str,
        size: u64,
        to: &Path,
        stalled: Duration,
        mut progress: impl FnMut(u32),
    ) -> Result<String, Trouble> {
        let mut file = tokio::fs::File::create(to).await.map_err(|e| failed(to, &e))?;
        let mut reading = self.read(name, size, stalled).await?;
        let mut sha256 = Sha256::default();
        while let Some(piece) = reading.next().await? {
            sha256.update(&piece);
            file.write_all(&piece).await.map_err(|e| failed(to, &e))?;
            progress(percent(reading.here, size));
        }
        file.flush().await.map_err(|e| failed(to, &e))?;
        if reading.here != size {
            return Err(Trouble::Unreachable(format!("{name}: only {} bytes of {size} came", reading.here)));
        }
        Ok(sha256.finish())
    }

    /// Begins to read the file `name`, of which at most `most` bytes are taken. On the web `name` may
    /// be a whole https:// address too, as a list there names its files.
    async fn read(&self, name: &str, most: u64, stalled: Duration) -> Result<Reading, Trouble> {
        let unreachable = |e: String| Trouble::Unreachable(format!("{name}: {e}"));
        let until = Instant::now() + allowed(most, stalled);
        let from = match &self.0 {
            From::Web { client, base } => {
                let address = match name.starts_with("https://") {
                    true => name.to_owned(),
                    false => format!("{base}{name}"),
                };
                let asked = tokio::time::timeout(stalled, client.get(address).send()).await;
                let answer = asked.map_err(|_| unreachable("no answer".into()))?.map_err(|e| unreachable(whole(&e)))?;
                if answer.status() != reqwest::StatusCode::OK {
                    return Err(unreachable(format!("the server answered {}", answer.status())));
                }
                Pieces::Web(answer)
            }
            From::Folder(folder) => {
                let file = tokio::fs::File::open(folder.join(name)).await;
                Pieces::File(file.map_err(|e| unreachable(e.to_string()))?)
            }
        };
        Ok(Reading { name: name.into(), from, most, until, stalled, here: 0, since: Instant::now(), lately: 0 })
    }
}

/// A file being read.
struct Reading {
    name: String,
    from: Pieces,
    /// How large it may be.
    most: u64,
    /// When it is given up, however it goes.
    until: Instant,
    stalled: Duration,
    /// How much of it is here.
    here: u64,
    /// How much came lately, and since when: a server that sends a byte now and then doesn't hold the
    /// router up either.
    since: Instant,
    lately: u64,
}

impl Reading {
    /// The next piece of it, or `None` at its end.
    async fn next(&mut self) -> Result<Option<Vec<u8>>, Trouble> {
        let Reading { name, from, most, until, stalled, here, since, lately } = self;
        let unreachable = |e: String| Trouble::Unreachable(format!("{name}: {e}"));
        let piece = tokio::time::timeout_at((*since + *stalled).min(*until), from.next()).await;
        let piece = piece.map_err(|_| unreachable("it is too slow".into()))?.map_err(unreachable)?;
        let Some(piece) = piece else { return Ok(None) };
        *here += piece.len() as u64;
        *lately += piece.len() as u64;
        if *here > *most {
            return Err(Trouble::Refused(format!("{name}: it is larger than the {most} bytes it may be")));
        }
        if *lately >= TRICKLE {
            (*since, *lately) = (Instant::now(), 0);
        }
        Ok(Some(piece))
    }
}

/// What is being read, piece by piece.
enum Pieces {
    Web(reqwest::Response),
    File(tokio::fs::File),
}

impl Pieces {
    async fn next(&mut self) -> Result<Option<Vec<u8>>, String> {
        match self {
            Pieces::Web(answer) => Ok(answer.chunk().await.map_err(|e| whole(&e))?.map(|bytes| bytes.to_vec())),
            Pieces::File(file) => {
                let mut piece = vec![0; 64 * 1024];
                let read = file.read(&mut piece).await.map_err(|e| e.to_string())?;
                piece.truncate(read);
                Ok(Some(piece).filter(|piece| !piece.is_empty()))
            }
        }
    }
}

/// How long a download of `most` bytes may take in all.
fn allowed(most: u64, stalled: Duration) -> Duration {
    stalled + stalled.mul_f64(most as f64 / SLOWEST as f64)
}

/// The router's own disk failed at `at`.
pub fn failed(at: &Path, e: &std::io::Error) -> Trouble {
    Trouble::Failed(format!("{}: {e}", at.display()))
}

/// `e` with every reason behind it: reqwest's own words say only that a request failed.
fn whole(e: &reqwest::Error) -> String {
    let mut text = e.to_string();
    let mut cause = std::error::Error::source(e);
    while let Some(e) = cause {
        text += &format!(": {e}");
        cause = e.source();
    }
    text
}

fn percent(here: u64, of: u64) -> u32 {
    u32::try_from(here.min(of) * 100 / of.max(1)).unwrap_or(100)
}

/// A server to fetch from, for the tests of what is fetched.
#[cfg(test)]
pub(crate) mod served {
    use std::collections::BTreeMap;

    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio::net::TcpListener;

    use super::*;

    /// What a server answers for one path.
    #[derive(Clone)]
    pub(crate) enum Answer {
        File(Vec<u8>),
        /// Sent on to there.
        To(String),
        /// So many bytes of it, and then nothing more, without an end.
        Stalls(Vec<u8>, usize),
        /// So many bytes, and a pause, for ever.
        Drips(usize, Duration),
        Gone,
    }

    /// A server on a free port of the loopback, over HTTPS with a certificate of its own, and the
    /// certificate authorities that a client trusting it alone has. Its address ends with a slash.
    pub(crate) async fn serve(answers: impl Fn(&str) -> BTreeMap<String, Answer>) -> (String, rustls::RootCertStore) {
        let made = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(made.cert.der().clone()).unwrap();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![made.cert.der().clone()], key)
            .unwrap();
        let tls = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("https://localhost:{}/", listener.local_addr().unwrap().port());
        let answers = answers(&base);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (tls, answers) = (tls.clone(), answers.clone());
                tokio::spawn(async move {
                    let Ok(mut stream) = tls.accept(stream).await else { return };
                    let mut asked = vec![0; 4096];
                    let read = stream.read(&mut asked).await.unwrap_or(0);
                    let asked = String::from_utf8_lossy(&asked[..read]).into_owned();
                    let path = asked.split(' ').nth(1).unwrap_or_default().trim_start_matches('/');
                    let answer = answers.get(path).cloned().unwrap_or(Answer::Gone);
                    let ok = |length: usize| {
                        format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n")
                    };
                    let (head, body) = match &answer {
                        Answer::File(bytes) => (ok(bytes.len()), &bytes[..]),
                        Answer::Stalls(bytes, sent) => (ok(bytes.len()), &bytes[..*sent]),
                        Answer::Drips(..) => (ok(1 << 30), &b""[..]),
                        Answer::To(to) => (
                            format!(
                                "HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n"
                            ),
                            &b""[..],
                        ),
                        Answer::Gone => (
                            "HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".into(),
                            &b""[..],
                        ),
                    };
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                    let _ = stream.flush().await;
                    if let Answer::Drips(bytes, pause) = answer {
                        while stream.write_all(&vec![b'x'; bytes]).await.is_ok() {
                            let _ = stream.flush().await;
                            tokio::time::sleep(pause).await;
                        }
                    }
                    // It holds the connection open until the client goes.
                    let _ = stream.read(&mut [0; 1]).await;
                });
            }
        });
        (base, roots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_may_take_as_long_as_a_slow_connection_needs() {
        let minute = Duration::from_secs(60);
        assert_eq!(allowed(2 << 20, minute), minute * 3 / 2);
        assert_eq!(allowed(30 << 20, minute), minute * 17 / 2);
    }
}
