//! Where the plugin index and the plugin files come from: over HTTPS, or in development and in the lab
//! from a folder. Nothing here is trusted for where it came from: the index and each file are checked
//! by their own signatures, and the HAL checks a file's again.
//!
//! **A download** stays on HTTPS, redirects included, stops at the size it was said to have, and is
//! given up once a while brings no more than a trickle ([`Timing::stalled`](super::Timing::stalled)), or
//! once it has taken as long as its size does at the lowest rate that is of use ([`SLOWEST`]), so that no
//! server can hold up the plugins after it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::Instant,
};
use wrenway_plugin_file::{INDEX_FILE, Index, ListedVersion, MOST_INDEX_FILE, PluginId, Refusal};
use wrenway_upgrade_file::{Sha256, Trust};

/// Where the project publishes its plugins: the assets of one permanent release.
pub const DEFAULT_SOURCE: &str = "https://github.com/aquamoth/wrenway/releases/download/plugins/";

/// How much a download must bring in [`Timing::stalled`](super::Timing::stalled), unless less is left.
const TRICKLE: u64 = 64 * 1024;

/// How much a whole download must bring in each [`Timing::stalled`](super::Timing::stalled) on average,
/// after a first one to spare: 4 MiB a minute, about half a megabit per second. So 30 MB may take 8
/// minutes, and the largest index a minute and a half.
const SLOWEST: u64 = 4 * 1024 * 1024;

/// How many times a server may send the core on to another address.
const MOST_REDIRECTS: usize = 5;

/// Where plugins come from, and whose signature is trusted.
pub struct Source {
    from: From,
    trust: Trust,
}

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

impl Source {
    /// The source `text` names: the address of a folder on the web, over HTTPS, checked with the
    /// certificate authorities the box trusts, or the absolute path of one on this computer. `trust` is
    /// whose signatures are taken; from a folder on this computer the keys beside its files are too,
    /// laid out as the image's are (`upgrade-keys/`), so development needs no key of anyone's.
    pub fn named(text: &str, trust: Trust) -> Result<Source, String> {
        if text.contains("://") {
            let mut roots = rustls::RootCertStore::empty();
            let found = rustls_native_certs::load_native_certs();
            let (_, unread) = roots.add_parsable_certificates(found.certs);
            if roots.is_empty() || unread > 0 {
                tracing::warn!("the certificate authorities read: {}, not read: {unread}", roots.len());
            }
            return Source::web(text, roots, trust);
        }
        let folder = PathBuf::from(text);
        match folder.is_absolute() {
            true => Ok(Source { from: From::Folder(folder), trust }),
            false => Err(format!("{text} is neither an https:// address nor an absolute path")),
        }
    }

    /// The folder on the web at `base`, whose server shows a certificate one of `roots` stands for.
    pub fn web(base: &str, roots: rustls::RootCertStore, trust: Trust) -> Result<Source, String> {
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
        Ok(Source { from: From::Web { client, base: format!("{}/", base.trim_end_matches('/')) }, trust })
    }

    /// Whether it is on the web, and not a folder on this computer.
    pub fn is_web(&self) -> bool {
        matches!(self.from, From::Web { .. })
    }

    /// Whose signatures are taken.
    fn trust(&self) -> Trust {
        let mut trust = self.trust.clone();
        if let From::Folder(folder) = &self.from {
            trust.keys.extend(Trust::read(folder).keys);
        }
        trust
    }

    /// The plugin index, signed and by its format's rules. Whether it is older than one seen before is
    /// the caller's to check.
    pub async fn index(&self, stalled: Duration) -> Result<Index, Trouble> {
        let mut reading = self.read(INDEX_FILE, MOST_INDEX_FILE, stalled).await?;
        let mut bytes = Vec::new();
        while let Some(piece) = reading.next().await? {
            bytes.extend_from_slice(&piece);
        }
        wrenway_plugin_file::read_index(&bytes[..], &self.trust()).map_err(|e| {
            let why = format!("{INDEX_FILE}: it {e}");
            match e {
                Refusal::AnotherFormat(_) => Trouble::TooNew(why),
                _ => Trouble::Refused(why),
            }
        })
    }

    /// Fetches the file of `listed`, a version of plugin `id`, into the folder `cache`, checks it, and
    /// answers where it is. `progress` hears how much of it is here, in percent. A file that isn't
    /// whole and signed never has a plugin file's name there.
    pub async fn file(
        &self,
        id: &PluginId,
        listed: &ListedVersion,
        cache: &Path,
        stalled: Duration,
        progress: impl FnMut(u32),
    ) -> Result<PathBuf, Trouble> {
        let to = cache.join(&listed.file);
        let part = cache.join(format!("{}.part", listed.file));
        let fetched = self.whole(id, listed, &part, stalled, progress).await;
        let named = match fetched {
            Ok(()) => tokio::fs::rename(&part, &to).await.map_err(|e| failed(&to, &e)),
            Err(e) => Err(e),
        };
        if named.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        named.map(|()| to)
    }

    /// Fetches the file of `listed` to `part`, whole, and checks it.
    async fn whole(
        &self,
        id: &PluginId,
        listed: &ListedVersion,
        part: &Path,
        stalled: Duration,
        mut progress: impl FnMut(u32),
    ) -> Result<(), Trouble> {
        let mut file = tokio::fs::File::create(part).await.map_err(|e| failed(part, &e))?;
        let mut reading = self.read(&listed.file, listed.size, stalled).await?;
        let mut sha256 = Sha256::default();
        while let Some(piece) = reading.next().await? {
            sha256.update(&piece);
            file.write_all(&piece).await.map_err(|e| failed(part, &e))?;
            progress(percent(reading.here, listed.size));
        }
        file.flush().await.map_err(|e| failed(part, &e))?;
        if reading.here != listed.size {
            return Err(Trouble::Unreachable(format!(
                "{}: only {} bytes of {} came",
                listed.file, reading.here, listed.size
            )));
        }
        if sha256.finish() != listed.sha256 {
            return Err(Trouble::Refused(format!("{}: it isn't the file the index lists", listed.file)));
        }
        // Its manifest says whose it is and that it is signed; the HAL checks what it unpacks against it.
        let (at, id, version, trust) = (part.to_owned(), id.clone(), listed.version.clone(), self.trust());
        let opened = tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(at).map_err(|e| Refusal::Failed(e.to_string()))?;
            wrenway_plugin_file::open(std::io::BufReader::new(file), &id, &version, &trust).map(|_| ())
        });
        match opened.await.unwrap_or_else(|e| Err(Refusal::Failed(e.to_string()))) {
            Ok(()) => Ok(()),
            Err(Refusal::Failed(e)) => Err(Trouble::Failed(format!("{}: {e}", listed.file))),
            Err(e) => Err(Trouble::Refused(format!("{}: it {e}", listed.file))),
        }
    }

    /// Begins to read the file `name`, of which at most `most` bytes are taken.
    async fn read(&self, name: &str, most: u64, stalled: Duration) -> Result<Reading, Trouble> {
        let unreachable = |e: String| Trouble::Unreachable(format!("{name}: {e}"));
        let until = Instant::now() + allowed(most, stalled);
        let from = match &self.from {
            From::Web { client, base } => {
                let asked = tokio::time::timeout(stalled, client.get(format!("{base}{name}")).send()).await;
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
fn failed(at: &Path, e: &std::io::Error) -> Trouble {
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio::net::TcpListener;
    use wrenway_fakes::plugins::Published;

    use super::*;

    const SOON: Duration = Duration::from_millis(300);

    /// What a server answers for one path.
    #[derive(Clone)]
    enum Answer {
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
    async fn serve(answers: impl Fn(&str) -> BTreeMap<String, Answer>) -> (String, rustls::RootCertStore) {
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

    struct Fixture {
        folder: tempfile::TempDir,
        published: Published,
        listed: ListedVersion,
    }

    fn published() -> Fixture {
        let folder = tempfile::tempdir().unwrap();
        let published = Published::in_folder(&folder.path().join("published")).unwrap();
        let index = wrenway_plugin_file::read_index(&published.index().unwrap()[..], &published.trust()).unwrap();
        let listed = index.plugins[0].versions[0].clone();
        std::fs::create_dir(folder.path().join("cache")).unwrap();
        Fixture { folder, published, listed }
    }

    impl Fixture {
        fn bytes(&self) -> Vec<u8> {
            std::fs::read(self.published.folder().join(&self.listed.file)).unwrap()
        }

        fn cache(&self) -> PathBuf {
            self.folder.path().join("cache")
        }

        /// What fetching the plugin comes to, from a server that answers it with `answer`, and whether
        /// nothing of it is left in the cache.
        async fn fetched(&self, answer: Answer) -> (Result<PathBuf, Trouble>, bool) {
            let (base, roots) = serve(|_| BTreeMap::from([(self.listed.file.clone(), answer.clone())])).await;
            let source = Source::web(&base, roots, self.published.trust()).unwrap();
            let id = "example".parse().unwrap();
            let fetched = source.file(&id, &self.listed, &self.cache(), SOON, |_| {}).await;
            (fetched, std::fs::read_dir(self.cache()).unwrap().next().is_none())
        }
    }

    #[test]
    fn a_source_is_an_https_address_or_an_absolute_path() {
        for text in ["http://example.com/plugins/", "ftp://example.com/", "plugins", "./plugins"] {
            assert!(Source::named(text, Trust::default()).is_err(), "{text}");
        }
        assert!(Source::named("https://example.com/plugins", Trust::default()).is_ok());
        assert!(Source::named(std::env::temp_dir().to_str().unwrap(), Trust::default()).is_ok());
    }

    #[tokio::test]
    async fn the_index_and_a_file_come_over_https_and_by_a_redirect() {
        let plugin = published();
        let (index, bytes, name) = (plugin.published.index().unwrap(), plugin.bytes(), plugin.listed.file.clone());
        let (base, roots) = serve(|base| {
            BTreeMap::from([
                ("index.tar".to_string(), Answer::To(format!("{base}elsewhere"))),
                ("elsewhere".to_string(), Answer::File(index.clone())),
                (name.clone(), Answer::File(bytes.clone())),
            ])
        })
        .await;
        let source = Source::web(&base, roots, plugin.published.trust()).unwrap();

        assert_eq!(source.index(SOON).await.unwrap().plugins.len(), 1);
        let mut percents = vec![];
        let id = "example".parse().unwrap();
        let file = source.file(&id, &plugin.listed, &plugin.cache(), SOON, |p| percents.push(p)).await.unwrap();
        assert_eq!(std::fs::read(file).unwrap(), bytes);
        assert_eq!(percents.last(), Some(&100));
    }

    #[tokio::test]
    async fn a_redirect_away_from_https_or_without_end_is_not_followed() {
        let plugin = published();
        for to in ["http://localhost/index.tar", "{base}index.tar"] {
            let answers = |base: &str| BTreeMap::from([("index.tar".into(), Answer::To(to.replace("{base}", base)))]);
            let (base, roots) = serve(answers).await;
            let source = Source::web(&base, roots, plugin.published.trust()).unwrap();
            assert!(matches!(source.index(SOON).await, Err(Trouble::Unreachable(_))), "{to}");
        }
    }

    #[tokio::test]
    async fn a_server_whose_certificate_nobody_stands_for_is_not_asked() {
        let plugin = published();
        let index = plugin.published.index().unwrap();
        let (base, _) = serve(|_| BTreeMap::from([("index.tar".into(), Answer::File(index.clone()))])).await;
        let (_, others) = serve(|_| BTreeMap::new()).await;
        let source = Source::web(&base, others, plugin.published.trust()).unwrap();
        assert!(matches!(source.index(SOON).await, Err(Trouble::Unreachable(_))));
    }

    #[tokio::test]
    async fn a_download_that_stalls_or_trickles_or_breaks_off_is_given_up() {
        let mut plugin = published();
        let bytes = plugin.bytes();
        // As large as a trickle would take for ever to bring.
        for answer in [Answer::Stalls(bytes.clone(), 100), Answer::Drips(1, SOON / 10), Answer::Gone] {
            if matches!(answer, Answer::Drips(..)) {
                plugin.listed.size = 1 << 30;
            }
            let begun = Instant::now();
            let (fetched, clean) = plugin.fetched(answer).await;
            assert!(matches!(fetched, Err(Trouble::Unreachable(_))), "{fetched:?}");
            assert!(clean, "nothing of it is left");
            assert!(begun.elapsed() < SOON * 10);
        }
    }

    #[tokio::test]
    async fn a_download_that_never_stalls_but_would_take_for_ever_is_given_up_too() {
        let mut plugin = published();
        // Never a trickle, and still 25 times too slow for its size.
        plugin.listed.size = 4 << 20;
        let begun = Instant::now();

        let (fetched, clean) = plugin.fetched(Answer::Drips(65 * 1024, SOON * 4 / 10)).await;

        assert!(matches!(fetched, Err(Trouble::Unreachable(_))), "{fetched:?}");
        assert!(clean, "nothing of it is left");
        assert!(begun.elapsed() < SOON * 6, "{:?}", begun.elapsed());
    }

    #[test]
    fn a_download_may_take_as_long_as_a_slow_connection_needs() {
        let minute = Duration::from_secs(60);
        assert_eq!(allowed(MOST_INDEX_FILE, minute), minute * 3 / 2);
        assert_eq!(allowed(30 << 20, minute), minute * 17 / 2);
    }

    #[tokio::test]
    async fn a_file_that_isnt_the_one_listed_or_isnt_signed_is_refused() {
        let mut plugin = published();
        let mut damaged = plugin.bytes();
        damaged[200] ^= 1;
        let (fetched, clean) = plugin.fetched(Answer::File(damaged)).await;
        assert!(matches!(fetched, Err(Trouble::Refused(_))), "{fetched:?}");
        assert!(clean);

        let larger = [plugin.bytes(), vec![0; 100]].concat();
        let (fetched, _) = plugin.fetched(Answer::File(larger)).await;
        assert!(matches!(fetched, Err(Trouble::Refused(_))), "{fetched:?}");

        // Listed as it is, by an index that was signed, but signed by another.
        let other = published();
        plugin.listed = other.listed.clone();
        let (fetched, _) = plugin.fetched(Answer::File(other.bytes())).await;
        assert!(matches!(fetched, Err(Trouble::Refused(_))), "{fetched:?}");
    }

    #[tokio::test]
    async fn an_index_signed_by_another_is_refused_and_a_folder_brings_its_own_key() {
        let plugin = published();
        let index = plugin.published.index().unwrap();
        let (base, roots) = serve(|_| BTreeMap::from([("index.tar".into(), Answer::File(index.clone()))])).await;
        let source = Source::web(&base, roots, Trust::default()).unwrap();
        assert!(matches!(source.index(SOON).await, Err(Trouble::Refused(_))));

        let folder = Source::named(plugin.published.folder().to_str().unwrap(), Trust::default()).unwrap();
        assert!(folder.index(SOON).await.is_ok());
    }
}
