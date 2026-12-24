//! Releases of Wrenway as the project would publish them, for a box of the simulator's: small upgrade
//! files that hold nothing but their manifest, and the list of them in the form GitHub's API gives.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use wrenway_upgrade_file::{
    FORMAT, KEYS, MANIFEST_AT, Manifest, SHIPPED, Sha256, Trust, box_name, file_name_for, manifest_block, new_key,
    public_key, sign,
};

/// The list, in the folder.
const LIST: &str = "releases.json";

/// The platform the files are for: no real one.
pub const PLATFORM: &str = "sim";

/// A folder of releases, signed by a key made for it, whose public half is in it as in a development
/// image (`upgrade-keys/`).
pub struct Published {
    folder: PathBuf,
    key: Vec<u8>,
}

impl std::fmt::Debug for Published {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Published").field("folder", &self.folder).finish()
    }
}

impl Published {
    /// Makes `folder` with an empty list. What a run before left there goes.
    pub fn in_folder(folder: &Path) -> io::Result<Published> {
        fs::create_dir_all(folder)?;
        let keys = folder.join(KEYS);
        if keys.exists() {
            fs::remove_dir_all(&keys)?;
        }
        for left in fs::read_dir(folder)?.flatten() {
            if left.file_name().to_string_lossy().starts_with("wrenway-") {
                fs::remove_file(left.path())?;
            }
        }
        fs::create_dir(&keys)?;
        let key = new_key();
        fs::write(keys.join("releases"), public_key(&key).map_err(io::Error::other)?)?;
        let published = Published { folder: folder.into(), key };
        published.lists(&[])?;
        Ok(published)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whom to trust, to take these files.
    pub fn trust(&self) -> Trust {
        Trust::read(&self.folder)
    }

    /// What a box of these releases is called in their files' names.
    pub fn takes() -> String {
        box_name(PLATFORM, SHIPPED)
    }

    /// Publishes `version`, as at `published_at` (RFC 3339): last in the list.
    pub fn publishes(&self, version: &str, published_at: &str) -> io::Result<()> {
        self.publishes_as(version, published_at, version)
    }

    /// Publishes a release called `version` whose file holds `holds`: another version is a mistake no
    /// router may fall for.
    pub fn publishes_as(&self, version: &str, published_at: &str, holds: &str) -> io::Result<()> {
        let mut listed = self.listed()?;
        listed.push(json!({
            "tag_name": format!("v{version}"),
            "draft": false,
            "published_at": published_at,
            "assets": [self.asset(version, holds)?],
        }));
        self.lists(&listed)
    }

    /// Adds the file of `version`, a rebuild, to the release `release`.
    pub fn rebuilds(&self, release: &str, version: &str) -> io::Result<()> {
        let asset = self.asset(version, version)?;
        let mut listed = self.listed()?;
        let of_it = listed.iter_mut().find(|listed| listed["tag_name"] == format!("v{release}"));
        let assets = of_it.and_then(|listed| listed["assets"].as_array_mut());
        assets.ok_or_else(|| io::Error::other(format!("there is no release {release}")))?.push(asset);
        self.lists(&listed)
    }

    /// Writes the upgrade file of `version`, which holds `holds`; what the list says of it.
    fn asset(&self, version: &str, holds: &str) -> io::Result<Value> {
        let name = file_name_for(version, &Self::takes());
        let bytes = self.upgrade_file(holds)?;
        fs::write(self.folder.join(&name), &bytes)?;
        let mut sha256 = Sha256::default();
        sha256.update(&bytes);
        Ok(json!({ "name": name, "size": bytes.len(), "digest": format!("sha256:{}", sha256.finish()) }))
    }

    /// Takes `version` out of the list again.
    pub fn withdraws(&self, version: &str) -> io::Result<()> {
        let mut listed = self.listed()?;
        listed.retain(|release| release["tag_name"] != format!("v{version}"));
        self.lists(&listed)
    }

    /// Damages the file of `version`: it isn't the one the list names any more.
    pub fn damages(&self, version: &str) -> io::Result<()> {
        let file = self.folder.join(file_name_for(version, &Self::takes()));
        let mut bytes = fs::read(&file)?;
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        fs::write(file, bytes)
    }

    /// The list isn't there: it can't be fetched. It is again with the next release published.
    pub fn is_unreachable(&self) -> io::Result<()> {
        fs::remove_file(self.folder.join(LIST))
    }

    /// The version the upgrade file at `file` holds, signed by this folder's key.
    pub fn version_of(&self, file: &Path) -> Result<String, String> {
        let from = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let opened = wrenway_upgrade_file::open(from, &self.trust()).map_err(|e| e.text().to_owned())?;
        Ok(opened.manifest.version)
    }

    fn listed(&self) -> io::Result<Vec<Value>> {
        match fs::read(self.folder.join(LIST)) {
            Ok(list) => Ok(serde_json::from_slice(&list)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    fn lists(&self, releases: &[Value]) -> io::Result<()> {
        let new = self.folder.join("releases.new");
        fs::write(&new, serde_json::to_vec_pretty(releases)?)?;
        fs::rename(new, self.folder.join(LIST))
    }

    /// An upgrade file that holds `version`, and nothing to write.
    fn upgrade_file(&self, version: &str) -> io::Result<Vec<u8>> {
        let manifest = Manifest {
            format: FORMAT,
            platform: PLATFORM.into(),
            profile: SHIPPED.into(),
            version: version.into(),
            usrhash: String::new(),
            layout: 1,
            payloads: vec![],
        };
        let manifest = manifest.to_bytes();
        let signature = sign(&manifest, &self.key).map_err(io::Error::other)?;
        let mut file = zstd::Encoder::new(Vec::new(), 1)?;
        file.write_all(&vec![0; usize::try_from(MANIFEST_AT).expect("a small number")])?;
        file.write_all(&manifest_block(&manifest, &signature, b"")?)?;
        file.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_published_is_a_signed_upgrade_file_in_the_list_until_it_is_withdrawn() {
        let folder = tempfile::tempdir().unwrap();
        let published = Published::in_folder(folder.path()).unwrap();

        published.publishes("1.2.0", "2030-01-07T10:00:00Z").unwrap();
        let file = folder.path().join("wrenway-1.2.0-sim.img.zst");
        assert_eq!(published.version_of(&file).as_deref(), Ok("1.2.0"));
        assert_eq!(published.listed().unwrap().len(), 1);

        published.damages("1.2.0").unwrap();
        published.withdraws("1.2.0").unwrap();
        assert_eq!(published.listed().unwrap(), [json!(null); 0]);
    }
}
