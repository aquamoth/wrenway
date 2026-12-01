//! Snapshots: a store, a certificate and its private key, in a directory next to the store, put in
//! place of the core's own when it starts (see "The configuration file" in
//! `docs/design/first-boot.md`, and `CONTEXT.md`). A restore writes one from a configuration file
//! and the core starts again; an install will carry one onto the box's disk the same way.
//!
//! **A power cut never leaves the core half restored.** A snapshot is written into [`DIR`] next to the
//! store, each file whole and on the disk, and its marker, [`MARKER`], last. Only a snapshot with its
//! marker is put in place: at its next start ([`put_in_place`]) the core moves each of its files over
//! its own, the store first, and deletes the marker last. A core that starts and finds the marker
//! still there finishes the move: a file moved already is no longer in the snapshot, and the rest
//! still are. A snapshot without its marker was cut off while it was written, and is thrown away.
//!
//! It is built as the factory reset's marker is ([`crate::factory_reset`]), with the same files.

use std::{io, path::PathBuf};

use crate::{factory_reset::Files, web::certificate};

/// The directory next to the store that a snapshot is written into.
pub const DIR: &str = "snapshot";

/// The file in [`DIR`] that says the snapshot is whole: written last, deleted last.
pub const MARKER: &str = "complete";

/// What a snapshot holds: what the configuration file holds, and what a restore puts in place.
#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// The whole store, as a SQLite database image.
    pub store: Vec<u8>,
    /// The appliance's certificate, as PEM text.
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
    /// The snapshot of the core whose files are `files`, read from them: its store as `store` gives it
    /// (the store is open, so the engine reads it), and its certificate and key.
    pub fn of(files: &Files, store: Vec<u8>) -> io::Result<Snapshot> {
        let read = |name: &str| std::fs::read_to_string(files.dir().join(name));
        Ok(Snapshot {
            store,
            certificate: read(certificate::CERTIFICATE_FILE)?,
            private_key: read(certificate::PRIVATE_KEY_FILE)?,
        })
    }

    /// Writes the snapshot next to the core's store, `files`, and then its marker: from then on it is
    /// put in place at the core's next start, even after a power cut. A snapshot left there without
    /// its marker is replaced.
    pub fn write(&self, files: &Files) -> io::Result<()> {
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
        certificate::write_pair(&dir, &self.certificate, &self.private_key).map_err(io::Error::other)?;
        sync(&dir)?;
        std::fs::File::create(dir.join(MARKER))?.sync_all()?;
        sync(&dir)?;
        files.sync_dir()
    }
}

/// Puts the snapshot next to the store in place, if there is a whole one: its store, certificate and
/// key over the core's own, then the marker is deleted, and the directory. Called as the core
/// starts, before it opens its store. Answers whether a snapshot was put in place. A snapshot without
/// its marker is thrown away, and the core starts as it was.
pub fn put_in_place(files: &Files) -> io::Result<bool> {
    let dir = snapshot_dir(files);
    if !dir.join(MARKER).exists() {
        match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => return Ok(false),
        }
    }
    // A journal of the old store would be played back into the new one: it goes first.
    for name in sqlite_sidecars(files) {
        remove(&files.dir().join(name))?;
    }
    for name in [store_name(files)].into_iter().chain(certificate::FILES.map(String::from)) {
        let from = dir.join(&name);
        if from.exists() {
            std::fs::rename(&from, files.dir().join(&name))?;
        }
    }
    files.sync_dir()?;
    remove(&dir.join(MARKER))?;
    sync(&dir)?;
    std::fs::remove_dir_all(&dir)?;
    files.sync_dir()?;
    Ok(true)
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
    files.store().file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "store.sqlite".into())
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

    /// A store's directory with the core's own store, a journal beside it, its certificate and key.
    fn place() -> (tempfile::TempDir, Files) {
        let dir = tempfile::tempdir().unwrap();
        for name in ["store.sqlite", "store.sqlite-journal", "certificate.pem", "private-key.pem"] {
            std::fs::write(dir.path().join(name), "the core's own").unwrap();
        }
        let files = Files::beside(&dir.path().join("store.sqlite"));
        (dir, files)
    }

    fn snapshot() -> Snapshot {
        Snapshot { store: b"the snapshot's store".to_vec(), certificate: CERTIFICATE.into(), private_key: KEY.into() }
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

    #[test]
    fn a_written_snapshot_is_put_in_place_of_the_cores_own_files_and_its_directory_goes() {
        let (dir, files) = place();
        snapshot().write(&files).unwrap();

        let waiting_before = waiting(&files);
        assert!(put_in_place(&files).unwrap());

        assert!(waiting_before);
        assert!(!waiting(&files));
        assert_eq!(read(&dir, "store.sqlite").as_deref(), Some("the snapshot's store"));
        assert_eq!(read(&dir, "certificate.pem").as_deref(), Some(CERTIFICATE));
        assert_eq!(read(&dir, "private-key.pem").as_deref(), Some(KEY));
        assert_eq!(
            left(&dir),
            ["certificate.pem", "private-key.pem", "store.sqlite"],
            "the old store's journal is gone"
        );
    }

    #[test]
    fn with_no_snapshot_nothing_changes() {
        let (dir, files) = place();

        assert!(!put_in_place(&files).unwrap());

        assert_eq!(read(&dir, "store.sqlite").as_deref(), Some("the core's own"));
        assert_eq!(left(&dir).len(), 4);
    }

    #[test]
    fn a_snapshot_cut_off_before_its_marker_is_thrown_away() {
        let (dir, files) = place();
        snapshot().write(&files).unwrap();
        std::fs::remove_file(dir.path().join(DIR).join(MARKER)).unwrap();

        assert!(!put_in_place(&files).unwrap());

        assert_eq!(read(&dir, "store.sqlite").as_deref(), Some("the core's own"));
        assert!(!dir.path().join(DIR).exists());
    }

    #[test]
    fn a_power_cut_at_each_step_of_putting_it_in_place_is_finished_at_the_next_start() {
        // After each file moved, the power goes: the marker is still there.
        for moved in 0..=3 {
            let (dir, files) = place();
            snapshot().write(&files).unwrap();
            for name in ["store.sqlite", "certificate.pem", "private-key.pem"].into_iter().take(moved) {
                std::fs::rename(dir.path().join(DIR).join(name), dir.path().join(name)).unwrap();
            }

            assert!(put_in_place(&files).unwrap(), "after {moved} moved");

            assert_eq!(read(&dir, "store.sqlite").as_deref(), Some("the snapshot's store"), "after {moved} moved");
            assert_eq!(read(&dir, "certificate.pem").as_deref(), Some(CERTIFICATE), "after {moved} moved");
            assert_eq!(read(&dir, "private-key.pem").as_deref(), Some(KEY), "after {moved} moved");
            assert!(!dir.path().join(DIR).exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_private_key_is_readable_by_the_cores_own_user_only_in_the_snapshot_and_once_in_place() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, files) = place();
        snapshot().write(&files).unwrap();
        let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;

        assert_eq!(mode(dir.path().join(DIR).join("private-key.pem")), 0o600);
        put_in_place(&files).unwrap();
        assert_eq!(mode(dir.path().join("private-key.pem")), 0o600);
    }

    #[test]
    fn a_snapshot_is_read_from_the_cores_files_with_the_store_it_is_given() {
        let (_dir, files) = place();

        let snapshot = Snapshot::of(&files, b"image".to_vec()).unwrap();

        assert_eq!(snapshot.store, b"image");
        assert_eq!(snapshot.certificate, "the core's own");
        assert_eq!(format!("{snapshot:?}"), "Snapshot { store: 5 bytes, .. }", "no key in a log");
    }
}
