//! Snapshots: a store, and for an install the certificate and its private key too, in a directory
//! next to the store, put in place of the core's own when it starts (see "The configuration file" in
//! `docs/design/first-boot.md`, and `CONTEXT.md`). A restore on a router without History yet (first
//! boot) writes one from a configuration file and the core starts again on it, kept at once; an
//! install carries one onto the box's disk the same way. On a router with History a restore is a
//! revision instead, and writes none.
//!
//! **A restore's snapshot holds the store alone.** The certificate belongs to the box, not to the
//! configuration file, so a restore never replaces it: the core's certificate and key stay where they
//! are.
//!
//! **A power cut never leaves the core half restored.** A snapshot is written into [`DIR`] next to the
//! store, each file whole and on the disk, and its marker, [`MARKER`], last. Only a snapshot with its
//! marker is put in place: at its next start ([`put_in_place`]) the core moves each of its files over
//! its own, the store first, and deletes the marker last. A core that starts and finds the marker
//! still there finishes the move: a file moved already is no longer in the snapshot, and the rest
//! still are. A snapshot without its marker was cut off while it was written, and is thrown away.
//!
//! **What a file with everything holds beside the store** ([`crate::backup`]) comes with the store, each
//! file under its own name. On a router with History it isn't put in place at once: it waits in [`HELD`] for
//! the restore's confirm window ([`hold`]), and nothing of the router's own is touched before. Confirmed,
//! the core starts again and puts it in place ([`put_held_in_place`]); reverted, it is thrown away first
//! ([`let_go`]). So what is held with no window open was confirmed, whatever stopped the core.
//!
//! **An install carries one** onto the box's disk ([`Snapshot::carry`]): the same snapshot, with the
//! live box's certificate and key, and one more marker, [`CARRIED`], written before [`MARKER`]. The
//! installed core puts it in place at its first start as it does a restore's, but keeps nothing of
//! its own (there is nothing: it starts on an empty `/var`).
//!
//! It is built as the factory reset's marker is ([`crate::factory_reset`]), with the same files.

use std::{
    io,
    path::{Path, PathBuf},
};

use crate::{
    backup::{self, Scratch},
    factory_reset::Files,
    own_file,
    state::PluginId,
    web::certificate,
};

/// The directory next to the store that a snapshot is written into.
pub const DIR: &str = "snapshot";

/// The file in [`DIR`] that says the snapshot is whole: written last, deleted last.
pub const MARKER: &str = "complete";

/// The file in [`DIR`] that says an install carried the snapshot, rather than a restore: written
/// before [`MARKER`].
pub const CARRIED: &str = "carried";

/// The directory next to the store in which what a restore brought beside the store waits until its
/// confirm window is confirmed.
pub const HELD: &str = "restored";

/// What a snapshot holds: what a restore or an install puts in place.
pub struct Snapshot {
    /// The whole store, as a SQLite database image.
    pub store: Vec<u8>,
    /// The box's certificate and its private key, which an install carries onto the box's disk. A
    /// restore's snapshot has none: the box keeps its own.
    pub certificate: Option<CertificatePair>,
    /// What else goes in place ([`crate::backup`]): the router keeps its own of whatever isn't there.
    pub beside: Option<Scratch>,
}

/// The appliance's certificate and its private key, as they are kept next to the store.
#[derive(Clone, PartialEq, Eq)]
pub struct CertificatePair {
    /// The certificate, as PEM text.
    pub certificate: String,
    /// Its private key, as PEM text.
    pub private_key: String,
}

impl std::fmt::Debug for Snapshot {
    /// Never the private key, nor the store's password hashes: a snapshot may be logged by mistake.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot").field("store", &format_args!("{} bytes", self.store.len())).finish_non_exhaustive()
    }
}

impl Snapshot {
    /// The snapshot a restore puts in place: the store `store`, and no certificate, since the box
    /// keeps its own.
    pub fn restoring(store: Vec<u8>, beside: Option<Scratch>) -> Snapshot {
        Snapshot { store, certificate: None, beside }
    }

    /// The snapshot of the core whose files are `files`, as an install carries it: its store as
    /// `store` gives it (the store is open, so the engine reads it), its certificate and key, read
    /// from its files, and `beside`.
    pub fn of(files: &Files, store: Vec<u8>, beside: Option<Scratch>) -> io::Result<Snapshot> {
        let read = |name: &str| std::fs::read_to_string(files.dir().join(name));
        let certificate = CertificatePair {
            certificate: read(certificate::CERTIFICATE_FILE)?,
            private_key: read(certificate::PRIVATE_KEY_FILE)?,
        };
        Ok(Snapshot { store, certificate: Some(certificate), beside })
    }

    /// Writes the snapshot next to the core's store, `files`, and then its marker: from then on it is
    /// put in place at the core's next start, even after a power cut. A snapshot left there without
    /// its marker is replaced.
    pub fn write(&self, files: &Files) -> io::Result<()> {
        self.write_as(files, false)
    }

    /// Writes the snapshot next to the core's store, `files`, as an install carries it onto the box's
    /// disk ([`CARRIED`]), and gives the directory it is in, which the HAL copies to the same place on
    /// the new `/var`. Left on the live box, as after an install that failed, it would be put in place
    /// at the core's next start: [`discard`] it.
    pub fn carry(&self, files: &Files) -> io::Result<PathBuf> {
        self.write_as(files, true)?;
        Ok(snapshot_dir(files))
    }

    fn write_as(&self, files: &Files, carried: bool) -> io::Result<()> {
        let dir = snapshot_dir(files);
        match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        std::fs::create_dir_all(&dir)?;
        let store = dir.join(store_name(files));
        let mut file = std::fs::File::create(&store)?;
        io::Write::write_all(&mut file, &self.store)?;
        file.sync_all()?;
        if let Some(pair) = &self.certificate {
            certificate::write_pair(&dir, &pair.certificate, &pair.private_key).map_err(io::Error::other)?;
        }
        if let Some(beside) = &self.beside {
            bring(beside, &dir)?;
        }
        sync(&dir)?;
        if carried {
            std::fs::File::create(dir.join(CARRIED))?.sync_all()?;
        }
        std::fs::File::create(dir.join(MARKER))?.sync_all()?;
        sync(&dir)?;
        files.sync_dir()
    }
}

/// What [`put_in_place`] did as the core started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    /// Nothing: the core starts on its own files.
    Nothing,
    /// A restored snapshot is in place: the core starts on the configuration file's store.
    Restored,
    /// The snapshot an install carried is in place: the core starts on the setup it had on the
    /// install stick.
    Carried,
}

/// Puts a whole snapshot that waits next to the store in place, as the core starts, before it opens
/// its store: its store goes in place of the core's own, and so do the certificate and key an
/// install's holds, and whatever it holds beside the store. A restore's snapshot holds no certificate, so the core's own stays in place.
/// Nothing of what it replaces is kept: a restore is kept at once, and an install's starts on an
/// empty `/var`.
///
/// Each step is a rename, and the marker goes last, so a power cut anywhere is finished at the next
/// start. A snapshot without its marker is thrown away, and the core starts as it was.
pub fn put_in_place(files: &Files) -> io::Result<Placed> {
    let dir = snapshot_dir(files);
    if !dir.join(MARKER).exists() {
        remove_dir(&dir)?;
        return Ok(Placed::Nothing);
    }
    let carried = dir.join(CARRIED).exists();
    let names: Vec<String> = [store_name(files)].into_iter().chain(certificate::FILES.map(String::from)).collect();
    move_in(files, &dir, &names)?;
    move_beside_in(files, &dir)?;
    remove(&dir.join(MARKER))?;
    sync(&dir)?;
    remove_dir(&dir)?;
    files.sync_dir()?;
    Ok(if carried { Placed::Carried } else { Placed::Restored })
}

/// Moves each of `names` that `from` still holds in place of the core's own, the journal of the
/// store it replaces gone first, and puts the moves on the disk.
fn move_in(files: &Files, from: &std::path::Path, names: &[String]) -> io::Result<()> {
    sidecars_away(files)?;
    for name in names {
        move_if_there(&from.join(name), &files.dir().join(name))?;
    }
    files.sync_dir()
}

/// Puts what waits in [`HELD`] in place, as the core starts, once its store is open and before it opens
/// any of the files: what is there with no confirm window `pending` was confirmed. What was cut off while it
/// was written is thrown away. Whether anything was put in place.
pub fn put_held_in_place(files: &Files, pending: bool) -> io::Result<bool> {
    let dir = files.dir().join(HELD);
    if !dir.join(MARKER).exists() {
        remove_dir(&dir)?;
        return Ok(false);
    }
    if pending {
        return Ok(false);
    }
    move_beside_in(files, &dir)?;
    remove(&dir.join(MARKER))?;
    sync(&dir)?;
    let_go(files)?;
    Ok(true)
}

/// Writes `beside` into [`HELD`], in place of whatever waited there. It counts for nothing until
/// [`held_whole`] says that its confirm window is open.
pub fn hold(files: &Files, beside: &Scratch) -> io::Result<()> {
    let_go(files)?;
    let dir = files.dir().join(HELD);
    std::fs::create_dir_all(&dir)?;
    bring(beside, &dir)?;
    sync(&dir)
}

/// What [`hold`] wrote waits for the confirm window that is open now.
pub fn held_whole(files: &Files) -> io::Result<()> {
    let dir = files.dir().join(HELD);
    std::fs::File::create(dir.join(MARKER))?.sync_all()?;
    sync(&dir)?;
    files.sync_dir()
}

/// Throws away what is held: its confirm window reverts.
pub fn let_go(files: &Files) -> io::Result<()> {
    remove_dir(&files.dir().join(HELD))?;
    files.sync_dir()
}

/// Whether anything waits for the confirm window.
pub fn holds(files: &Files) -> bool {
    files.dir().join(HELD).join(MARKER).exists()
}

/// The plugins whose data waits for the confirm window.
pub fn held_plugins(files: &Files) -> Vec<PluginId> {
    backup::plugins_in(&files.dir().join(HELD)).into_iter().map(|(id, _)| id).collect()
}

/// Moves the files of `beside` into `dir`, each on the disk before it is there.
fn bring(beside: &Scratch, dir: &Path) -> io::Result<()> {
    for name in backup::all_in(beside.path()) {
        let from = beside.path().join(&name);
        std::fs::File::options().write(true).open(&from)?.sync_all()?;
        std::fs::rename(&from, dir.join(&name))?;
    }
    Ok(())
}

/// Moves what `from` holds beside the store in place of the core's own. The usage and the sites may be on
/// another disk, where each is copied beside its place first.
fn move_beside_in(files: &Files, from: &Path) -> io::Result<()> {
    for name in backup::all_in(from) {
        let (from, to) = (from.join(&name), files.beside_store(&name));
        own_file::sidecars_away(&to)?;
        match std::fs::rename(&from, &to) {
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                let copy = to.with_extension("new");
                std::fs::copy(&from, &copy)?;
                std::fs::File::options().write(true).open(&copy)?.sync_all()?;
                std::fs::rename(&copy, &to)?;
                std::fs::remove_file(&from)?;
            }
            moved => moved?,
        }
    }
    files.sync_dir()
}

fn sidecars_away(files: &Files) -> io::Result<()> {
    for name in sqlite_sidecars(files) {
        remove(&files.dir().join(name))?;
    }
    Ok(())
}

fn move_if_there(from: &std::path::Path, to: &std::path::Path) -> io::Result<()> {
    match std::fs::rename(from, to) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn remove_dir(dir: &std::path::Path) -> io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Throws away a snapshot written next to the store that wasn't put in place: an install's, once it
/// failed or the HAL has carried it. Nothing there, nothing to do.
pub fn discard(files: &Files) -> io::Result<()> {
    remove_dir(&snapshot_dir(files))?;
    files.sync_dir()
}

/// Whether a whole snapshot waits to be put in place.
pub fn waiting(files: &Files) -> bool {
    snapshot_dir(files).join(MARKER).exists()
}

fn snapshot_dir(files: &Files) -> PathBuf {
    files.dir().join(DIR)
}

/// The store's file name, which its copy in the snapshot has too.
fn store_name(files: &Files) -> String {
    files
        .store()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| crate::configuration::STORE.into())
}

/// The files SQLite may keep beside the store: its journal, or its write-ahead log.
pub(crate) fn sqlite_sidecars(files: &Files) -> [String; 3] {
    let store = store_name(files);
    ["-wal", "-shm", "-journal"].map(|suffix| format!("{store}{suffix}"))
}

fn remove(path: &std::path::Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Puts a directory's entries on the disk. Windows has no such call for a directory, and needs none.
fn sync(dir: &std::path::Path) -> io::Result<()> {
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----\nof the snapshot\n-----END CERTIFICATE-----\n";
    const KEY: &str = "-----BEGIN PRIVATE KEY-----\nof the snapshot\n-----END PRIVATE KEY-----\n";
    const NAMES: [&str; 3] = ["store.sqlite", "certificate.pem", "private-key.pem"];

    /// A store's directory with the core's own store, a journal beside it, its certificate and key.
    fn place() -> (tempfile::TempDir, Files) {
        let dir = tempfile::tempdir().unwrap();
        for name in ["store.sqlite", "store.sqlite-journal", "certificate.pem", "private-key.pem"] {
            std::fs::write(dir.path().join(name), "the core's own").unwrap();
        }
        let files = Files::beside(&dir.path().join("store.sqlite"));
        (dir, files)
    }

    /// A restore's snapshot: a store, and no certificate.
    fn snapshot() -> Snapshot {
        Snapshot::restoring(b"the snapshot's store".to_vec(), None)
    }

    /// An install's snapshot: a store, with the live box's certificate and key.
    fn carried() -> Snapshot {
        let certificate = CertificatePair { certificate: CERTIFICATE.into(), private_key: KEY.into() };
        Snapshot { store: b"the snapshot's store".to_vec(), certificate: Some(certificate), beside: None }
    }

    fn read(dir: &tempfile::TempDir, name: &str) -> Option<String> {
        std::fs::read_to_string(dir.path().join(name)).ok()
    }

    fn left(dir: &tempfile::TempDir) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
        names.sort();
        names
    }

    /// Whether the core's store is the snapshot's, and its certificate and key its own still.
    fn restored(dir: &tempfile::TempDir) -> bool {
        read(dir, "store.sqlite").as_deref() == Some("the snapshot's store")
            && read(dir, "certificate.pem").as_deref() == Some("the core's own")
            && read(dir, "private-key.pem").as_deref() == Some("the core's own")
    }

    /// Whether the core's files are the carried snapshot's, its certificate and key included.
    fn carried_in(dir: &tempfile::TempDir) -> bool {
        read(dir, "store.sqlite").as_deref() == Some("the snapshot's store")
            && read(dir, "certificate.pem").as_deref() == Some(CERTIFICATE)
            && read(dir, "private-key.pem").as_deref() == Some(KEY)
    }

    /// Whether the core's files are its own, as before the restore.
    fn its_own(dir: &tempfile::TempDir) -> bool {
        NAMES.iter().all(|name| read(dir, name).as_deref() == Some("the core's own"))
    }

    #[test]
    fn a_written_snapshot_is_put_in_place_at_once_keeping_nothing_of_what_it_replaces() {
        let (dir, files) = place();
        snapshot().write(&files).unwrap();

        let waiting_before = waiting(&files);
        assert_eq!(put_in_place(&files).unwrap(), Placed::Restored);

        assert!(waiting_before);
        assert!(!waiting(&files));
        assert!(restored(&dir), "the store is the snapshot's, the certificate the box's own");
        assert_eq!(left(&dir), ["certificate.pem", "private-key.pem", "store.sqlite"], "the old journal is gone too");
        assert_eq!(put_in_place(&files).unwrap(), Placed::Nothing, "and stays so at the next start");
        assert!(restored(&dir));
    }

    #[test]
    fn with_no_snapshot_nothing_changes() {
        let (dir, files) = place();

        assert_eq!(put_in_place(&files).unwrap(), Placed::Nothing);

        assert!(its_own(&dir));
        assert_eq!(left(&dir).len(), 4);
    }

    /// A fresh `/var` on the box's disk, which an install put the carried snapshot on: no store of its
    /// own, no certificate.
    fn fresh() -> (tempfile::TempDir, Files) {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::beside(&dir.path().join("store.sqlite"));
        (dir, files)
    }

    #[test]
    fn a_carried_snapshot_is_put_in_place_at_the_first_start_keeping_nothing() {
        let (live, on_the_stick) = place();
        let carried = carried().carry(&on_the_stick).unwrap();
        assert_eq!(carried, live.path().join(DIR));
        // The HAL copies the directory to the same place on the new /var.
        let (disk, files) = fresh();
        std::fs::create_dir(disk.path().join(DIR)).unwrap();
        for entry in std::fs::read_dir(&carried).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), disk.path().join(DIR).join(entry.file_name())).unwrap();
        }

        assert_eq!(put_in_place(&files).unwrap(), Placed::Carried);

        assert!(carried_in(&disk), "the store, and the live box's certificate and key");
        assert_eq!(left(&disk), ["certificate.pem", "private-key.pem", "store.sqlite"]);
        assert_eq!(put_in_place(&files).unwrap(), Placed::Nothing, "and stays so at the next start");
    }

    #[test]
    fn a_power_cut_while_a_carried_snapshot_is_put_in_place_is_finished_at_the_next_start() {
        for moved in 0..=3 {
            let (disk, files) = fresh();
            carried().carry(&files).unwrap();
            for name in NAMES.into_iter().take(moved) {
                std::fs::rename(disk.path().join(DIR).join(name), disk.path().join(name)).unwrap();
            }

            assert_eq!(put_in_place(&files).unwrap(), Placed::Carried, "{moved} moved");

            assert!(carried_in(&disk), "{moved} moved");
            assert!(!disk.path().join(DIR).exists());
        }
    }

    #[test]
    fn a_carried_snapshot_left_on_the_live_box_is_discarded() {
        let (dir, files) = place();
        carried().carry(&files).unwrap();

        discard(&files).unwrap();

        assert!(!waiting(&files));
        assert_eq!(put_in_place(&files).unwrap(), Placed::Nothing);
        assert!(its_own(&dir));
        discard(&files).unwrap();
    }

    #[test]
    fn a_snapshot_cut_off_before_its_marker_is_thrown_away() {
        let (dir, files) = place();
        snapshot().write(&files).unwrap();
        std::fs::remove_file(dir.path().join(DIR).join(MARKER)).unwrap();

        assert_eq!(put_in_place(&files).unwrap(), Placed::Nothing);

        assert!(its_own(&dir));
        assert!(!dir.path().join(DIR).exists());
    }

    /// What a restore brought beside the store: the traffic and what a plugin keeps, each with `text`.
    fn beside(files: &Files, text: &str) -> Scratch {
        let scratch = Scratch::new(Some(files)).unwrap();
        for name in ["traffic.sqlite", "plugin-data-example.tar"] {
            std::fs::write(scratch.path().join(name), text).unwrap();
        }
        scratch
    }

    #[test]
    fn what_comes_beside_the_store_replaces_the_cores_own_and_the_rest_stays() {
        let (dir, files) = place();
        for name in ["traffic.sqlite", "traffic.sqlite-wal", "floor-plans.sqlite"] {
            std::fs::write(dir.path().join(name), "the core's own").unwrap();
        }
        let store = b"the snapshot's store".to_vec();
        Snapshot::restoring(store, Some(beside(&files, "restored"))).write(&files).unwrap();

        // The power goes once one of them is moved in.
        std::fs::rename(dir.path().join(DIR).join("traffic.sqlite"), dir.path().join("traffic.sqlite")).unwrap();
        std::fs::remove_file(dir.path().join("traffic.sqlite-wal")).unwrap();
        assert_eq!(put_in_place(&files).unwrap(), Placed::Restored);

        assert!(restored(&dir));
        assert_eq!(read(&dir, "traffic.sqlite").as_deref(), Some("restored"));
        assert_eq!(read(&dir, "plugin-data-example.tar").as_deref(), Some("restored"));
        assert_eq!(read(&dir, "floor-plans.sqlite").as_deref(), Some("the core's own"));
    }

    #[test]
    fn what_is_held_goes_in_place_only_once_its_window_is_confirmed() {
        let (dir, files) = place();
        std::fs::write(dir.path().join("traffic.sqlite"), "the core's own").unwrap();
        let usage = tempfile::tempdir().unwrap();

        // Cut off before its window was open.
        hold(&files, &beside(&files, "restored")).unwrap();
        assert!(!holds(&files));
        assert!(!put_held_in_place(&files, false).unwrap());
        assert!(!dir.path().join(HELD).exists());

        // Reverted.
        hold(&files, &beside(&files, "restored")).unwrap();
        held_whole(&files).unwrap();
        assert!(holds(&files) && held_plugins(&files) == ["example".parse().unwrap()]);
        assert!(!put_held_in_place(&files, true).unwrap(), "its window is still open");
        let_go(&files).unwrap();
        assert!(!put_held_in_place(&files, false).unwrap());
        assert_eq!(read(&dir, "traffic.sqlite").as_deref(), Some("the core's own"));

        // Confirmed, with the usage kept elsewhere.
        let files = files.with_usage_in(usage.path().into());
        hold(&files, &beside(&files, "restored")).unwrap();
        held_whole(&files).unwrap();
        assert!(put_held_in_place(&files, false).unwrap());
        assert_eq!(std::fs::read_to_string(usage.path().join("traffic.sqlite")).unwrap(), "restored");
        assert_eq!(read(&dir, "plugin-data-example.tar").as_deref(), Some("restored"));
        assert!(!dir.path().join(HELD).exists() && its_own(&dir));
    }

    #[test]
    fn a_power_cut_at_each_step_of_putting_it_in_place_is_finished_at_the_next_start() {
        // The power goes after the core's journal went, then after the snapshot's store was moved in.
        for moved in [false, true] {
            let (dir, files) = place();
            snapshot().write(&files).unwrap();
            std::fs::remove_file(dir.path().join("store.sqlite-journal")).unwrap();
            if moved {
                std::fs::rename(dir.path().join(DIR).join("store.sqlite"), dir.path().join("store.sqlite")).unwrap();
            }

            assert_eq!(put_in_place(&files).unwrap(), Placed::Restored, "moved {moved}");

            assert!(restored(&dir), "moved {moved}");
            assert!(!dir.path().join(DIR).exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_private_key_is_readable_by_the_cores_own_user_only_in_the_carried_snapshot_and_once_in_place() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, files) = fresh();
        carried().carry(&files).unwrap();
        let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;

        assert_eq!(mode(dir.path().join(DIR).join("private-key.pem")), 0o600);
        put_in_place(&files).unwrap();
        assert_eq!(mode(dir.path().join("private-key.pem")), 0o600);
    }

    #[test]
    fn a_restores_snapshot_writes_no_certificate() {
        let (dir, files) = place();

        snapshot().write(&files).unwrap();

        let mut written: Vec<String> = std::fs::read_dir(dir.path().join(DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into())
            .collect();
        written.sort();
        assert_eq!(written, [MARKER, "store.sqlite"]);
    }

    #[test]
    fn an_installs_snapshot_is_read_from_the_cores_files_with_the_store_it_is_given() {
        let (_dir, files) = place();

        let snapshot = Snapshot::of(&files, b"image".to_vec(), None).unwrap();

        assert_eq!(snapshot.store, b"image");
        let pair = snapshot.certificate.as_ref().unwrap();
        assert_eq!((pair.certificate.as_str(), pair.private_key.as_str()), ("the core's own", "the core's own"));
        assert_eq!(format!("{snapshot:?}"), "Snapshot { store: 5 bytes, .. }", "no key in a log");
    }
}
