//! The lists of names a plugin has refused (#383), as their makers publish them: a folder laid out by
//! address, `<folder>/<host>/<path>`, as the core reads one instead of the internet
//! (`--name-lists-from`). Every name in them is made up.

use std::{
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
};

use crate::makers::file_of;

/// The folder.
#[derive(Debug, Clone)]
pub struct NameLists(PathBuf);

impl NameLists {
    /// An empty one at `folder`. What a run before left there goes.
    pub fn in_folder(folder: &Path) -> io::Result<NameLists> {
        if folder.exists() {
            fs::remove_dir_all(folder)?;
        }
        fs::create_dir_all(folder)?;
        Ok(NameLists(folder.into()))
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    /// The list at `address` has `names` from now on, and as many made-up ones more as `made_up` says.
    pub fn has(&self, address: &str, names: &[&str], made_up: usize) -> io::Result<()> {
        let mut text = String::from("# Title: A made-up list\n#\n");
        for name in names {
            let _ = writeln!(text, "{name}");
        }
        for number in 1..=made_up {
            let _ = writeln!(text, "site-{number}.adult.example");
        }
        self.says(address, &text)
    }

    /// The file at `address` is `text`, whatever that is.
    pub fn says(&self, address: &str, text: &str) -> io::Result<()> {
        let file = self.0.join(file_of(address));
        fs::create_dir_all(file.parent().expect("a file in the folder"))?;
        fs::write(file, text)
    }

    /// No list is there any more: none can be fetched.
    pub fn none(&self) -> io::Result<()> {
        NameLists::in_folder(&self.0).map(drop)
    }
}
