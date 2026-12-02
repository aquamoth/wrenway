//! Snapshots: a store, and for an install the certificate and its private key too, in a directory
//! next to the store, put in place of the core's own when it starts (see "The configuration file" in
//! `docs/design/first-boot.md`, and `CONTEXT.md`). A restore on a router without History yet (first
//! boot) writes one from a configuration file and the core starts again; an install carries one onto
//! the box's disk the same way. On a router with History a restore is a revision instead, and writes
//! none.
//!
//! **A restore's snapshot holds the store alone.** The certificate belongs to the box, not to the
//! configuration file, so a restore never replaces it: the core's certificate and key stay where they
//! are, and a revert leaves them so too.
//!
//! **A power cut never leaves the core half restored.** A snapshot is written into [`DIR`] next to the
//! store, each file whole and on the disk, and its marker, [`MARKER`], last. Only a snapshot with its
//! marker is put in place: at its next start ([`put_in_place`]) the core moves each of its files over
//! its own, the store first, and deletes the marker last. A core that starts and finds the marker
//! still there finishes the move: a file moved already is no longer in the snapshot, and the rest
//! still are. A snapshot without its marker was cut off while it was written, and is thrown away.
//!
//! **An install carries one** onto the box's disk ([`Snapshot::carry`]): the same snapshot, with the
//! live box's certificate and key, and one more marker, [`CARRIED`], written before [`MARKER`]. The
//! installed core puts it in place at its first start as it does a restore's, but keeps nothing of
//! its own (there is nothing: it starts on an empty `/var`), and it is no restore: it opens no confirm
//! window, since the setup is the one the owner had all along.
//!
//! It is built as the factory reset's marker is ([`crate::factory_reset`]), with the same files.

use std::{io, path::PathBuf};

use crate::{factory_reset::Files, web::certificate};

/// The directory next to the store that a snapshot is written into.
pub const DIR: &str = "snapshot";

/// The file in [`DIR`] that says the snapshot is whole: written last, deleted last.
pub const MARKER: &str = "complete";

/// The file in [`DIR`] that says an install carried the snapshot, rather than a restore: written
/// before [`MARKER`].
pub const CARRIED: &str = "carried";

/// The directory next to the store where what the core had before a restore is kept, until the restore
/// is confirmed or reverted.
pub const BEFORE: &str = "before-restore";

/// The file in [`BEFORE`] that says it holds every file the core had before the restore.
const KEPT: &str = "kept";

/// The file in [`BEFORE`] that says the restore is reverted: at the next start, what it holds goes back.
const REVERT: &str = "revert";

/// What a snapshot holds: what a restore or an install puts in place.
#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// The whole store, as a SQLite database image.
    pub store: Vec<u8>,
    /// The box's certificate and its private key, which an install carries onto the box's disk. A
    /// restore's snapshot has none: the box keeps its own.
    pub certificate: Option<CertificatePair>,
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
    pub fn restoring(store: Vec<u8>) -> Snapshot {
        Snapshot { store, certificate: None }
    }

    /// The snapshot of the core whose files are `files`, as an install carries it: its store as
    /// `store` gives it (the store is open, so the engine reads it), and its certificate and key, read
    /// from its files.
    pub fn of(files: &Files, store: Vec<u8>) -> io::Result<Snapshot> {
        let read = |name: &str| std::fs::read_to_string(files.dir().join(name));
        let certificate = CertificatePair {
            certificate: read(certificate::CERTIFICATE_FILE)?,
            private_key: read(certificate::PRIVATE_KEY_FILE)?,
        };
        Ok(Snapshot { store, certificate: Some(certificate) })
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
    /// A restored snapshot is in place, and what the core had before is kept in [`BEFORE`] until the
    /// restore is confirmed ([`keep`]) or reverted ([`revert`]).
    Restored,
    /// A restore that wasn't confirmed was reverted: what the core had before it is back in place.
    Reverted,
    /// The snapshot an install carried is in place: the core starts on the setup it had on the
    /// install stick.
    Carried,
}

/// Puts what waits next to the store in place, as the core starts, before it opens its store:
///
/// - a restore that wasn't confirmed ([`revert`]): what the core had before the restore goes back in
///   place of the restored files;
/// - a whole snapshot: its store goes in place of the core's own, and so do the certificate and key an
///   install's holds. What it replaces is kept in [`BEFORE`] until the restore is confirmed. When a
///   restore is pending already, what was before that one is kept instead: the restored files it
///   replaces were never confirmed. A restore's snapshot holds no certificate, so the core's own
///   stays in place, and is neither kept nor put back.
///
/// Each step is a rename, and a marker says how far it got, so a power cut anywhere is finished at
/// the next start. A snapshot without its marker is thrown away, and the core starts as it was.
pub fn put_in_place(files: &Files) -> io::Result<Placed> {
    let (dir, before) = (snapshot_dir(files), files.dir().join(BEFORE));
    let names: Vec<String> = [store_name(files)].into_iter().chain(certificate::FILES.map(String::from)).collect();
    if before.join(REVERT).exists() {
        remove_dir(&dir)?;
        move_in(files, &before, &names)?;
        remove_dir(&before)?;
        files.sync_dir()?;
        return Ok(Placed::Reverted);
    }
    if !dir.join(MARKER).exists() {
        remove_dir(&dir)?;
        return Ok(Placed::Nothing);
    }
    // A carried snapshot: nothing of the core's own to keep, and no restore to confirm.
    let carried = dir.join(CARRIED).exists();
    if !carried && !before.join(KEPT).exists() {
        // A journal of the old store would be played back into the new one: it goes first.
        sidecars_away(files)?;
        std::fs::create_dir_all(&before)?;
        // Each of the core's files that the snapshot still holds one for is the core's own: kept.
        for name in &names {
            if dir.join(name).exists() {
                move_if_there(&files.dir().join(name), &before.join(name))?;
            }
        }
        sync(&before)?;
        std::fs::File::create(before.join(KEPT))?.sync_all()?;
        sync(&before)?;
    }
    move_in(files, &dir, &names)?;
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

/// Whether a restore is pending: it is in place, and what the core had before it is kept, until it
/// is confirmed or reverted.
pub fn pending(files: &Files) -> bool {
    let before = files.dir().join(BEFORE);
    before.join(KEPT).exists() && !before.join(REVERT).exists()
}

/// The restore is confirmed: what the core had before it is erased.
pub fn keep(files: &Files) -> io::Result<()> {
    remove_dir(&files.dir().join(BEFORE))?;
    files.sync_dir()
}

/// The restore isn't confirmed: at its next start the core puts back what it had before it
/// ([`put_in_place`]). Nothing pending, nothing to do.
pub fn revert(files: &Files) -> io::Result<()> {
    let before = files.dir().join(BEFORE);
    if !before.join(KEPT).exists() {
        return Ok(());
    }
    std::fs::File::create(before.join(REVERT))?.sync_all()?;
    sync(&before)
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
        Snapshot::restoring(b"the snapshot's store".to_vec())
    }

    /// An install's snapshot: a store, with the live box's certificate and key.
    fn carried() -> Snapshot {
        let certificate = CertificatePair { certificate: CERTIFICATE.into(), private_key: KEY.into() };
        Snapshot { store: b"the snapshot's store".to_vec(), certificate: Some(certificate) }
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
    fn a_written_snapshot_is_put_in_place_and_what_the_core_had_is_kept_until_the_restore_is_confirmed() {
        let (dir, files) = place();
        snapshot().write(&files).unwrap();

        let waiting_before = waiting(&files);
        assert_eq!(put_in_place(&files).unwrap(), Placed::Restored);

        assert!(waiting_before);
        assert!(!waiting(&files));
        assert!(restored(&dir), "the store is the snapshot's, the certificate the box's own");
        assert!(pending(&files));
        assert_eq!(read(&dir, "before-restore/store.sqlite").as_deref(), Some("the core's own"));
        assert!(!dir.path().join("before-restore/certificate.pem").exists(), "the certificate never moved");
        keep(&files).unwrap();
        assert!(!pending(&files));
        assert_eq!(left(&dir), ["certificate.pem", "private-key.pem", "store.sqlite"], "the old journal is gone too");
        assert!(restored(&dir));
        assert_eq!(put_in_place(&files).unwrap(), Placed::Nothing, "and stays so at the next start");
    }

    #[test]
    fn a_restore_that_isnt_confirmed_puts_back_what_the_core_had_at_the_next_start() {
        let (dir, files) = place();
        snapshot().write(&files).unwrap();
        put_in_place(&files).unwrap();

        revert(&files).unwrap();

        assert!(!pending(&files), "reverted, it is no longer pending");
        assert_eq!(put_in_place(&files).unwrap(), Placed::Reverted);
        assert!(its_own(&dir));
        assert_eq!(left(&dir), ["certificate.pem", "private-key.pem", "store.sqlite"]);
    }

    #[test]
    fn a_restore_made_while_another_is_pending_goes_back_to_what_was_before_both() {
        let (dir, files) = place();
        snapshot().write(&files).unwrap();
        put_in_place(&files).unwrap();
        let second = Snapshot::restoring(b"the second store".to_vec());
        second.write(&files).unwrap();

        assert_eq!(put_in_place(&files).unwrap(), Placed::Restored);
        assert_eq!(read(&dir, "store.sqlite").as_deref(), Some("the second store"));
        revert(&files).unwrap();
        put_in_place(&files).unwrap();
        assert!(its_own(&dir));
    }

    #[test]
    fn with_no_snapshot_nothing_changes() {
        let (dir, files) = place();

        assert_eq!(put_in_place(&files).unwrap(), Placed::Nothing);

        assert!(its_own(&dir));
        assert_eq!(left(&dir).len(), 4);
        assert!(!pending(&files));
        revert(&files).unwrap();
        assert_eq!(put_in_place(&files).unwrap(), Placed::Nothing, "nothing pending, nothing to revert");
    }

    /// A fresh `/var` on the box's disk, which an install put the carried snapshot on: no store of its
    /// own, no certificate.
    fn fresh() -> (tempfile::TempDir, Files) {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::beside(&dir.path().join("store.sqlite"));
        (dir, files)
    }

    #[test]
    fn a_carried_snapshot_is_put_in_place_at_the_first_start_keeping_nothing_and_pending_nothing() {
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
        assert!(!pending(&files), "no confirm window: it is the owner's own setup");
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
            assert!(!pending(&files));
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

    #[test]
    fn a_power_cut_at_each_step_of_putting_it_in_place_is_finished_at_the_next_start() {
        // The power goes after the core's store was moved aside or not, then after the snapshot's
        // was moved in or not (once it is kept, as the marker says).
        for (kept, moved) in [(false, false), (true, false), (true, true)] {
            let (dir, files) = place();
            snapshot().write(&files).unwrap();
            let before = dir.path().join(BEFORE);
            std::fs::create_dir_all(&before).unwrap();
            if kept {
                std::fs::rename(dir.path().join("store.sqlite"), before.join("store.sqlite")).unwrap();
                std::fs::write(before.join(KEPT), "").unwrap();
            }
            if moved {
                std::fs::rename(dir.path().join(DIR).join("store.sqlite"), dir.path().join("store.sqlite")).unwrap();
            }

            assert_eq!(put_in_place(&files).unwrap(), Placed::Restored, "kept {kept}, moved {moved}");

            assert!(restored(&dir), "kept {kept}, moved {moved}");
            assert!(!dir.path().join(DIR).exists());
            revert(&files).unwrap();
            put_in_place(&files).unwrap();
            assert!(its_own(&dir), "kept {kept}, moved {moved}: what it had is kept whole");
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

        let snapshot = Snapshot::of(&files, b"image".to_vec()).unwrap();

        assert_eq!(snapshot.store, b"image");
        let pair = snapshot.certificate.as_ref().unwrap();
        assert_eq!((pair.certificate.as_str(), pair.private_key.as_str()), ("the core's own", "the core's own"));
        assert_eq!(format!("{snapshot:?}"), "Snapshot { store: 5 bytes, .. }", "no key in a log");
    }
}
