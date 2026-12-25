//! The lists of names a plugin has refused (#383), as their makers publish them: a folder laid out by
//! address, `<folder>/<host>/<path>`, as the core reads one instead of the internet
//! (`--name-lists-from`). Every name in them is made up.

use std::{
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
};

use wrenway_plugin_family_filter_hagezi as family_filter;

use crate::makers::file_of;

/// A name on the list of adult sites, one on that of ways around a filter, and a search engine without safe
/// search, as [`NameLists::family_filter`] has them.
pub const ADULT: &str = "adult.example.com";
pub const VPN: &str = "vpn.example.com";
pub const UNSAFE_SEARCH: &str = "search.example.com";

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

    /// Every list of the family filter's, with a name each, and `made_up` more adult sites.
    pub fn family_filter(&self, made_up: usize) -> io::Result<()> {
        let [adult, around, unsafe_search] = family_filter::lists();
        self.has(&adult.urls[0], &[ADULT], made_up)?;
        self.has(&around.urls[0], &[VPN], 0)?;
        self.has(&unsafe_search.urls[0], &[UNSAFE_SEARCH], 0)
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
