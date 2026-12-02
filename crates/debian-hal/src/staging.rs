//! Copying a directory tree as it is, for the install's staging tree (`wrenway-install`, `src/bin/`):
//! directories, files and symbolic links, each with its owner and mode. Anything else (a socket, a
//! FIFO, a device) can't be copied, and fails the copy, naming it: a snapshot that arrives on the new
//! `/var` without part of it would be worse than an install that says it failed.

use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};

/// Makes the directory `to` with `from`'s owner and mode; a directory already there gets them too.
pub fn make_like(from: &Path, to: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(from).map_err(|e| format!("{}: {e}", from.display()))?;
    match std::fs::create_dir(to) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(format!("{}: {e}", to.display())),
        _ => {}
    }
    own_like(&meta, to)
}

/// Copies the directory `from` to `to`: its directories, files and symbolic links (the link itself,
/// not what it points to), with their owners and modes. Anything else fails the copy.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    make_like(from, to)?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        // Of the entry itself: a link is not followed.
        let meta = std::fs::symlink_metadata(&source).map_err(|e| format!("{}: {e}", source.display()))?;
        let kind = meta.file_type();
        if kind.is_dir() {
            copy_tree(&source, &target)?;
        } else if kind.is_file() {
            std::fs::copy(&source, &target).map_err(|e| format!("{}: {e}", source.display()))?;
            own_like(&meta, &target)?;
        } else if kind.is_symlink() {
            let points_to = std::fs::read_link(&source).map_err(|e| format!("{}: {e}", source.display()))?;
            std::os::unix::fs::symlink(&points_to, &target).map_err(|e| format!("{}: {e}", target.display()))?;
            // A link's own mode means nothing on Linux; its owner is kept.
            std::os::unix::fs::lchown(&target, Some(meta.uid()), Some(meta.gid()))
                .map_err(|e| format!("{}: {e}", target.display()))?;
        } else {
            return Err(format!("{} can't be copied: it is neither a file, a directory nor a link", source.display()));
        }
    }
    Ok(())
}

/// Gives `to` the owner and the mode `meta` says.
fn own_like(meta: &std::fs::Metadata, to: &Path) -> Result<(), String> {
    std::os::unix::fs::chown(to, Some(meta.uid()), Some(meta.gid())).map_err(|e| format!("{}: {e}", to.display()))?;
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(meta.mode() & 0o7777))
        .map_err(|e| format!("{}: {e}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_directories_and_links_are_copied_with_their_modes() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        std::fs::create_dir_all(from.join("inner")).unwrap();
        std::fs::write(from.join("inner/store.sqlite"), "the store").unwrap();
        std::fs::set_permissions(from.join("inner/store.sqlite"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(from.join("inner"), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink("inner/store.sqlite", from.join("link")).unwrap();
        std::os::unix::fs::symlink("/nowhere", from.join("dangling")).unwrap();
        let to = dir.path().join("to");

        copy_tree(&from, &to).unwrap();

        assert_eq!(std::fs::read_to_string(to.join("inner/store.sqlite")).unwrap(), "the store");
        assert_eq!(std::fs::metadata(to.join("inner/store.sqlite")).unwrap().mode() & 0o7777, 0o600);
        assert_eq!(std::fs::metadata(to.join("inner")).unwrap().mode() & 0o7777, 0o700);
        assert_eq!(std::fs::read_link(to.join("link")).unwrap(), Path::new("inner/store.sqlite"));
        assert_eq!(std::fs::read_link(to.join("dangling")).unwrap(), Path::new("/nowhere"), "a link isn't followed");
    }

    #[test]
    fn anything_else_fails_the_copy_and_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        std::fs::create_dir(&from).unwrap();
        let socket = std::os::unix::net::UnixListener::bind(from.join("socket")).unwrap();

        let copied = copy_tree(&from, &dir.path().join("to"));

        assert!(matches!(&copied, Err(why) if why.contains("socket") && why.contains("can't be copied")), "{copied:?}");
        drop(socket);
    }
}
