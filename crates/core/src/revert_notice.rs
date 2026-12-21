//! The revert notice as the core keeps it: a file of its own next to the store, [`FILE`], so that it
//! survives a restart of the core until someone dismisses it (`docs/design/interaction.md`: Revert
//! notice).
//!
//! **Beside the store, not in it.** It is this router's news, not its configuration: the configuration
//! file holds the store, and a file downloaded while a notice waits doesn't bring a stale one back
//! with a restore. A factory reset erases it with the store.
//!
//! The file is written whole and on the disk before the core goes on, so a power cut right after a
//! revert keeps it. A file that doesn't read is taken for none, and logged.

use std::io;

use crate::{factory_reset::Files, resources::RevertNotice};

/// The file next to the store that holds the revert notice, as JSON, while there is one.
pub const FILE: &str = "revert-notice.json";

/// The notice kept next to the store `files`, if there is one.
pub fn read(files: &Files) -> Option<RevertNotice> {
    let text = match std::fs::read(files.dir().join(FILE)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::error!("the revert notice couldn't be read: {e}");
            return None;
        }
    };
    serde_json::from_slice(&text).map_err(|e| tracing::error!("the revert notice doesn't read: {e}")).ok()
}

/// Keeps `notice` next to the store `files`, in place of any before it: written whole, then moved
/// over the old one, and on the disk before it returns.
pub fn write(files: &Files, notice: &RevertNotice) -> io::Result<()> {
    let written = files.dir().join(format!("{FILE}.new"));
    let mut file = std::fs::File::create(&written)?;
    io::Write::write_all(&mut file, &serde_json::to_vec(notice).map_err(io::Error::other)?)?;
    file.sync_all()?;
    std::fs::rename(&written, files.dir().join(FILE))?;
    files.sync_dir()
}

/// Removes the notice kept next to the store `files`. None there, nothing to do.
pub fn remove(files: &Files) -> io::Result<()> {
    match std::fs::remove_file(files.dir().join(FILE)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    files.sync_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::RevertNoticeStatus;

    fn notice(summary: &str) -> RevertNotice {
        RevertNotice {
            status: RevertNoticeStatus {
                confirm_seconds: 90,
                summary: summary.into(),
                reverted_at: "2030-01-01T00:01:30Z".parse().unwrap(),
                wifi_refused: None,
            },
        }
    }

    #[test]
    fn a_notice_written_reads_back_until_it_is_removed_and_a_newer_one_takes_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::beside(&dir.path().join("store.sqlite"));
        assert_eq!(read(&files), None, "none yet");

        write(&files, &notice("Rolled back to revision 1")).unwrap();
        write(&files, &notice("Restored a configuration")).unwrap();

        assert_eq!(read(&files), Some(notice("Restored a configuration")));
        remove(&files).unwrap();
        assert_eq!(read(&files), None);
        remove(&files).unwrap();
    }

    #[test]
    fn a_file_that_doesnt_read_is_taken_for_none() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::beside(&dir.path().join("store.sqlite"));
        std::fs::write(dir.path().join(FILE), "{ cut off").unwrap();

        assert_eq!(read(&files), None);
    }

    #[test]
    fn a_notice_saved_before_the_duration_was_recorded_still_reads() {
        let mut old = serde_json::to_value(notice("Rolled back")).unwrap();
        old["status"].as_object_mut().unwrap().remove("confirm_seconds");
        assert_eq!(serde_json::from_value::<RevertNotice>(old).unwrap(), notice("Rolled back"));
    }
}
