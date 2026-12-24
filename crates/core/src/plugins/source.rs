//! Where the plugin index and the plugin files come from: over HTTPS, or in development and in the lab
//! from a folder. Nothing here is trusted for where it came from: the index and each file are checked
//! by their own signatures, and the HAL checks a file's again.
//!
//! How each is fetched is [`crate::fetching`]'s.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use wrenway_plugin_file::{INDEX_FILE, Index, ListedVersion, MOST_INDEX_FILE, PluginId, Refusal};
use wrenway_upgrade_file::Trust;

pub use crate::fetching::Trouble;
use crate::fetching::{Place, failed};

/// Where the project publishes its plugins: the assets of one permanent release.
pub const DEFAULT_SOURCE: &str = "https://github.com/aquamoth/wrenway/releases/download/plugins/";

/// Where plugins come from, and whose signature is trusted.
pub struct Source {
    from: Place,
    trust: Trust,
}

impl Source {
    /// The source `text` names: the address of a folder on the web, over HTTPS, or the absolute path of
    /// one on this computer ([`Place::named`]). `trust` is whose signatures are taken; from a folder on
    /// this computer the keys beside its files are too ([`Place::trust`]).
    pub fn named(text: &str, trust: Trust) -> Result<Source, String> {
        Ok(Source { from: Place::named(text)?, trust })
    }

    /// The folder on the web at `base`, whose server shows a certificate one of `roots` stands for.
    pub fn web(base: &str, roots: rustls::RootCertStore, trust: Trust) -> Result<Source, String> {
        Ok(Source { from: Place::web(base, roots)?, trust })
    }

    /// Whether it is on the web, and not a folder on this computer.
    pub fn is_web(&self) -> bool {
        self.from.is_web()
    }

    /// The plugin index, signed and by its format's rules. Whether it is older than one seen before is
    /// the caller's to check.
    pub async fn index(&self, stalled: Duration) -> Result<Index, Trouble> {
        let bytes = self.from.bytes(INDEX_FILE, MOST_INDEX_FILE, stalled).await?;
        wrenway_plugin_file::read_index(&bytes[..], &self.from.trust(&self.trust)).map_err(|e| {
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
        progress: impl FnMut(u32),
    ) -> Result<(), Trouble> {
        let sha256 = self.from.file(&listed.file, listed.size, part, stalled, progress).await?;
        if sha256 != listed.sha256 {
            return Err(Trouble::Refused(format!("{}: it isn't the file the index lists", listed.file)));
        }
        // Its manifest says whose it is and that it is signed; the HAL checks what it unpacks against it.
        let (at, id, version, trust) =
            (part.to_owned(), id.clone(), listed.version.clone(), self.from.trust(&self.trust));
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
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use tokio::time::Instant;
    use wrenway_fakes::plugins::Published;

    use super::*;
    use crate::fetching::served::{Answer, serve};

    const SOON: Duration = Duration::from_millis(300);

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
