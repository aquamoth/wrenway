//! A factory reset, as the core carries it out (see "Factory reset" in `docs/design/first-boot.md`
//! and `CONTEXT.md`).
//!
//! The owner asks for it with the admin password again ([`crate::engine::Engine::factory_reset`]).
//! Then the core stops serving, so its store is closed and every connection with it, and finishes
//! it ([`finish`]): the HAL erases what the OS keeps of the household (the DHCP server's leases, the
//! logs), the core erases its own files (the store and the certificate, [`Files`]), and the HAL
//! powers the box off. On its next start the box is at first boot, with a new certificate.
//!
//! **A power cut never leaves the box half erased.** Before anything is erased, the core writes a
//! marker next to the store, [`MARKER`], and deletes it only once everything is erased. A core that
//! starts and finds it finishes the factory reset before it opens the store, and the box powers off
//! as the owner asked. So a store without its certificate, or a certificate without its private
//! key (which the core would refuse to start with), never stands at a start.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use wrenway_hal::{Hal, HalError};

use crate::web::certificate;

/// The file next to the store that says a factory reset is under way.
pub const MARKER: &str = "factory-reset";

/// The core's files a factory reset erases: the store, with the files SQLite keeps beside it, and
/// the certificate and its private key, which are kept next to it too, the revert notice
/// ([`crate::revert_notice`]), the usage ([`crate::usage`]), the sites ([`crate::sites`]), the floor plans
/// ([`crate::floor_plans`]), the lists of names ([`crate::name_lists`]), and the admin password a debug
/// image keeps readable ([`crate::kept_password`]). Anything else in the directory (a log, say) is left
/// alone.
#[derive(Debug, Clone)]
pub struct Files {
    store: PathBuf,
    /// The directory the usage and the sites are kept in, where that isn't the store's.
    usage: Option<PathBuf>,
}

impl Files {
    /// The files of a core whose store is `store`.
    pub fn beside(store: &Path) -> Self {
        Files { store: store.to_path_buf(), usage: None }
    }

    /// With the usage and the sites kept in the directory `usage`.
    pub fn with_usage_in(self, usage: PathBuf) -> Self {
        Files { usage: Some(usage), ..self }
    }

    /// The directory they are in: the store's.
    pub(crate) fn dir(&self) -> &Path {
        self.store.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."))
    }

    /// The store's own file.
    pub(crate) fn store(&self) -> &Path {
        &self.store
    }

    /// The usage's own file ([`crate::usage`]).
    pub fn usage(&self) -> PathBuf {
        self.usage_dir().join(crate::usage::FILE)
    }

    /// The sites' own file ([`crate::sites`]).
    pub fn sites(&self) -> PathBuf {
        self.usage_dir().join(crate::sites::FILE)
    }

    /// The floor plans' own file ([`crate::floor_plans`]).
    pub fn floor_plans(&self) -> PathBuf {
        self.dir().join(crate::floor_plans::FILE)
    }

    /// The folder of the lists of names ([`crate::name_lists`]).
    pub fn name_lists(&self) -> PathBuf {
        self.dir().join(crate::name_lists::DIR)
    }

    /// Where the file `name` of [`crate::backup`] is.
    pub(crate) fn beside_store(&self, name: &str) -> PathBuf {
        [self.usage(), self.sites()]
            .into_iter()
            .find(|path| path.file_name().is_some_and(|own| own == name))
            .unwrap_or_else(|| self.dir().join(name))
    }

    fn usage_dir(&self) -> &Path {
        self.usage.as_deref().unwrap_or_else(|| self.dir())
    }

    fn marker(&self) -> PathBuf {
        self.dir().join(MARKER)
    }

    /// Whether a factory reset was asked for and isn't finished.
    pub fn under_way(&self) -> bool {
        self.marker().exists()
    }

    /// Writes the marker, on the disk before it returns: from now on the factory reset is finished
    /// even after a power cut.
    pub fn begin(&self) -> io::Result<()> {
        let marker = std::fs::File::create(self.marker())?;
        marker.sync_all()?;
        self.sync_dir()
    }

    /// Erases each of the files that is there, the store first.
    pub fn erase(&self) -> io::Result<()> {
        let store = self.store.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let sqlite = ["", "-wal", "-shm", "-journal"].map(|suffix| format!("{store}{suffix}"));
        // The revert notice is of the old owner's setup too, and so is the admin password a debug
        // image keeps readable (ADR 0008).
        let others = certificate::FILES.into_iter().chain([crate::revert_notice::FILE, crate::kept_password::FILE]);
        let plans: Vec<String> = crate::floor_plans::files().collect();
        let names = sqlite.iter().chain(&plans).map(String::as_str).chain(others);
        let beside = names.map(|name| self.dir().join(name));
        let used = crate::usage::files().chain(crate::sites::files()).map(|name| self.usage_dir().join(name));
        for file in beside.chain(used) {
            match std::fs::remove_file(&file) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", file.display()))),
            }
        }
        // A restore that wasn't put in place yet holds the old owner's setup too, what a plugin keeps with
        // it, and which lists are here tells what they had refused.
        for (_, file) in crate::backup::plugins_in(self.dir()) {
            std::fs::remove_file(file)?;
        }
        let folders = [crate::snapshot::DIR, crate::snapshot::HELD, crate::backup::DIR].map(|dir| self.dir().join(dir));
        for folder in folders.into_iter().chain([self.name_lists()]) {
            match std::fs::remove_dir_all(folder) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        self.sync_dir()
    }

    /// Deletes the marker: the factory reset is over.
    pub fn end(&self) -> io::Result<()> {
        match std::fs::remove_file(self.marker()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => self.sync_dir(),
        }
    }

    /// Puts the directory's entries on the disk: a file created or deleted is only there for good
    /// once its directory is. Windows has no such call for a directory, and needs none.
    pub(crate) fn sync_dir(&self) -> io::Result<()> {
        #[cfg(unix)]
        std::fs::File::open(self.dir())?.sync_all()?;
        Ok(())
    }
}

/// Why a factory reset couldn't be finished.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the core's files couldn't be erased: {0}")]
    Files(#[from] io::Error),
    #[error("the box didn't power off: {0}")]
    PowerOff(HalError),
}

/// Finishes the factory reset that `files` say is under way, with the core's store closed: the HAL
/// erases what the OS keeps of the household, the core erases its files and then the marker, and
/// the HAL powers the box off. While the HAL can't be reached, it tries again every `retry`.
///
/// A HAL that can't erase its part doesn't keep the box from powering off: that is logged, and a box
/// that powers off is better than one that tries again at each start. A box that doesn't power off
/// is an error: on the appliance the core's exit then reboots it, into first boot.
pub async fn finish(files: &Files, hal: &dyn Hal, retry: Duration) -> Result<(), Error> {
    if let Err(e) = reached(retry, "erase what the OS keeps", || hal.factory_reset()).await {
        tracing::error!("the HAL couldn't erase what the OS keeps of the household: {e}");
    }
    files.erase()?;
    files.end()?;
    tracing::info!("factory reset: everything is erased; powering the box off");
    reached(retry, "power the box off", || hal.power_off()).await.map_err(Error::PowerOff)
}

/// `call`, made again every `retry` while the HAL can't be reached: on the appliance systemd starts
/// it on the first connection, and again after it stops. `what` is for the log.
async fn reached<F: Future<Output = Result<(), HalError>>>(
    retry: Duration,
    what: &str,
    call: impl Fn() -> F,
) -> Result<(), HalError> {
    let mut said = false;
    loop {
        match call().await {
            Err(HalError::Unreachable(e)) => {
                if !said {
                    tracing::info!("waiting for the HAL to {what}: {e}");
                    said = true;
                }
                tokio::time::sleep(retry).await;
            }
            done => return done,
        }
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::mock::{Call, MockHal};

    use super::*;

    /// A store's directory with a store, SQLite's files, the certificate and its key, the usage
    /// and one set aside, the floor plans, a list of names, a revert notice, and a log.
    fn place() -> (tempfile::TempDir, Files) {
        let dir = tempfile::tempdir().unwrap();
        let files = ["store.sqlite", "store.sqlite-wal", "store.sqlite-shm", "certificate.pem", "private-key.pem"];
        let usage =
            ["traffic.sqlite", "traffic.sqlite-wal", "traffic.sqlite.unreadable", "traffic.sqlite.unreadable-wal"];
        let plans = ["floor-plans.sqlite", "floor-plans.sqlite-wal", "floor-plans.sqlite.unreadable"];
        for name in files.into_iter().chain(usage).chain(plans).chain([crate::revert_notice::FILE]) {
            std::fs::write(dir.path().join(name), "of the old owner").unwrap();
        }
        std::fs::write(dir.path().join("plugin-data-example.tar"), "the old owner's sign-in").unwrap();
        for folder in ["snapshot", "restored", "backup"] {
            std::fs::create_dir_all(dir.path().join(folder).join("0")).unwrap();
        }
        std::fs::create_dir(dir.path().join("name-lists")).unwrap();
        std::fs::write(dir.path().join("name-lists/a"), "of the old owner").unwrap();
        std::fs::write(dir.path().join("core.log"), "a log").unwrap();
        let files = Files::beside(&dir.path().join("store.sqlite"));
        (dir, files)
    }

    fn left(dir: &tempfile::TempDir) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_factory_reset_is_under_way_from_its_beginning_to_its_end() {
        let (_dir, files) = place();

        let before = files.under_way();
        files.begin().unwrap();
        let begun = files.under_way();
        files.end().unwrap();

        assert_eq!((before, begun, files.under_way()), (false, true, false));
    }

    #[tokio::test]
    async fn finishing_has_the_hal_erase_its_part_erases_the_cores_files_and_the_marker_then_powers_the_box_off() {
        let (dir, files) = place();
        files.begin().unwrap();
        let hal = MockHal::new();

        finish(&files, hal.as_ref(), Duration::from_millis(10)).await.unwrap();

        assert_eq!(hal.calls(), vec![Call::FactoryReset, Call::PowerOff]);
        assert_eq!(left(&dir), vec!["core.log"], "only what isn't the core's own is left");
    }

    #[test]
    fn a_usage_kept_elsewhere_is_erased_there() {
        let (dir, files) = place();
        let usage = tempfile::tempdir().unwrap();
        let files = files.with_usage_in(usage.path().to_path_buf());
        std::fs::write(files.usage(), "of the old owner").unwrap();
        std::fs::write(files.sites(), "of the old owner's children").unwrap();

        files.erase().unwrap();

        assert_eq!(files.usage(), usage.path().join("traffic.sqlite"));
        assert_eq!(files.sites(), usage.path().join("sites.sqlite"));
        assert_eq!(left(&usage), Vec::<String>::new());
        assert!(!left(&dir).contains(&"store.sqlite".to_string()));
    }

    #[tokio::test]
    async fn a_box_that_doesnt_power_off_is_an_error_but_everything_is_erased_already() {
        let (dir, files) = place();
        files.begin().unwrap();
        let hal = MockHal::new();
        hal.set_failing(true);

        let finished = finish(&files, hal.as_ref(), Duration::from_millis(10)).await;

        assert!(matches!(finished, Err(Error::PowerOff(_))), "{finished:?}");
        assert_eq!(hal.calls(), vec![Call::FactoryReset, Call::PowerOff]);
        assert_eq!(left(&dir), vec!["core.log"]);
    }

    #[tokio::test]
    async fn finishing_again_after_a_power_cut_erases_what_is_left_and_powers_off() {
        let (dir, files) = place();
        files.begin().unwrap();
        // The power went before the certificate's key was erased.
        for name in ["store.sqlite", "store.sqlite-wal", "store.sqlite-shm", "certificate.pem"] {
            std::fs::remove_file(dir.path().join(name)).unwrap();
        }
        let hal = MockHal::new();

        let under_way = files.under_way();
        finish(&files, hal.as_ref(), Duration::from_millis(10)).await.unwrap();

        assert!(under_way, "the marker says it is under way");
        assert_eq!(hal.calls(), vec![Call::FactoryReset, Call::PowerOff]);
        assert_eq!(left(&dir), vec!["core.log"]);
    }
}
