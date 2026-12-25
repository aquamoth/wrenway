//! What the makers of switches and access points publish (#416), for the fake ones: a folder laid out
//! by address, `<folder>/<host>/<path>`, as the core reads one instead of the internet
//! (`--device-firmware-from`), and the images in it, which the fakes take.
//!
//! - **Zyxel**: its download page for a model, with a zip for each version ([`Makers::zyxel`]).
//! - **OpenWrt**: its list of releases, each release's image for the fake switch, and the one its
//!   build service makes with the switch's own packages ([`Makers::openwrt`]).

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use wrenway_upgrade_file::Sha256;

/// What a fake's image holds: whose it is, its version and the packages in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub maker: String,
    pub version: String,
    pub packages: Vec<String>,
}

/// An image a fake takes: a line that says what it is, then filling, so that it goes up in pieces.
pub fn image(maker: &str, version: &str, packages: &[&str]) -> Vec<u8> {
    let mut image = json!({ "maker": maker, "version": version, "packages": packages }).to_string().into_bytes();
    image.push(b'\n');
    image.resize(image.len() + 100_000, 0);
    image
}

/// What `bytes` holds, if it is an image for `maker`'s devices.
pub fn read_image(bytes: &[u8], maker: &str) -> Option<Image> {
    let line = bytes.split(|b| *b == b'\n').next()?;
    let told: Value = serde_json::from_slice(line).ok()?;
    (told["maker"] == maker).then(|| Image {
        maker: maker.into(),
        version: told["version"].as_str().unwrap_or_default().into(),
        packages: told["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_string))
            .collect(),
    })
}

/// The file in the folder for `address`: its host, then its path, a query part of the last name, and
/// `_` for every character but letters, digits and `.-_()`.
pub fn file_of(address: &str) -> PathBuf {
    let plain = |c: char| if c.is_ascii_alphanumeric() || ".-_()".contains(c) { c } else { '_' };
    let address = address.strip_prefix("https://").unwrap_or(address);
    address
        .split('/')
        .map(|part| part.chars().map(plain).collect::<String>())
        .filter(|part| !part.is_empty() && part != "." && part != "..")
        .collect()
}

/// The folder.
#[derive(Debug, Clone)]
pub struct Makers {
    folder: PathBuf,
}

impl Makers {
    /// An empty one at `folder`. What a run before left there goes.
    pub fn in_folder(folder: &Path) -> io::Result<Makers> {
        if folder.exists() {
            for host in ["www.zyxel.com", "download.zyxel.com", "downloads.openwrt.org", "sysupgrade.openwrt.org"] {
                let host = folder.join(host);
                if host.exists() {
                    fs::remove_dir_all(host)?;
                }
            }
        }
        fs::create_dir_all(folder)?;
        Ok(Makers { folder: folder.into() })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn put(&self, address: &str, content: &[u8]) -> io::Result<PathBuf> {
        let file = self.folder.join(file_of(address));
        fs::create_dir_all(file.parent().unwrap_or(&self.folder))?;
        fs::write(&file, content)?;
        Ok(file)
    }

    /// `host` can't be reached: nothing of it is there any more.
    pub fn is_unreachable(&self, host: &str) -> io::Result<()> {
        fs::remove_dir_all(self.folder.join(host))
    }

    /// Zyxel publishes `version` (`V7.12(ACGE.1)`) for `model`, on `day` (`October 22, 2026`): on top
    /// of the model's page, as the page has its newest first.
    pub fn zyxel(&self, model: &str, version: &str, day: &str) -> io::Result<()> {
        self.zyxel_holding(model, version, day, version)
    }

    /// As [`Makers::zyxel`], but the zip holds the image of `holds`.
    pub fn zyxel_holding(&self, model: &str, version: &str, day: &str, holds: &str) -> io::Result<()> {
        let plain = version.trim_start_matches('V');
        let image = image("zyxel", holds, &[]);
        let short: String = plain.chars().filter(char::is_ascii_alphanumeric).collect();
        // A switch's is in a folder of its own.
        let name = match model.starts_with("GS") {
            true => format!("{model}_{short}C0/runtime-{model}-{version}.bix"),
            false => format!("{short}C0.bin"),
        };
        let zip = zip(&name, &image);
        let mut sha256 = Sha256::default();
        sha256.update(&zip);
        let sha256 = sha256.finish().to_ascii_uppercase();
        let folder = model.replace(' ', "_");
        let address = format!("https://download.zyxel.com/{folder}/firmware/{model}_{plain}C0.zip");
        self.put(&address.replace(' ', "%20"), &zip)?;
        let slug = model.to_ascii_lowercase().replace(' ', "-");
        let page = format!("https://www.zyxel.com/global/en/support/download?model={slug}");
        let before = fs::read_to_string(self.folder.join(file_of(&page))).unwrap_or_default();
        let row = format!(
            r#"<tr>
<td headers="view-model-name-table-column" class="views-field">{model}        </td>
<td headers="view-nothing-2-table-column" class="views-field">Firmware        </td>
<td headers="view-field-version-table-column" class="views-field">{plain}C0        </td>
<td headers="view-field-release-date-table-column" class="views-field">{day}        </td>
<td headers="view-nothing-1-table-column"><a target="_blank" href="{address}"><span>Download</span></a></td>
<td headers="view-nothing-table-column"><p>SHA-256: {sha256}</p></td>
</tr>
"#
        );
        self.put(&page, format!("{row}{before}").as_bytes())?;
        Ok(())
    }

    /// OpenWrt releases `version` at `published`, its newest: its lists name it, its folder has the
    /// fake switch's images, and its build service makes one with `packages`.
    pub fn openwrt(&self, version: &str, published: std::time::SystemTime, packages: &[&str]) -> io::Result<()> {
        let lists = "https://downloads.openwrt.org/.versions.json";
        let before: Value = fs::read(self.folder.join(file_of(lists)))
            .ok()
            .and_then(|list| serde_json::from_slice(&list).ok())
            .unwrap_or_else(|| json!({ "versions_list": [] }));
        let mut versions = vec![json!(version)];
        versions.extend(before["versions_list"].as_array().cloned().unwrap_or_default());
        let list = json!({ "stable_version": version, "versions_list": versions });
        self.put(lists, list.to_string().as_bytes())?;

        let image = image("openwrt", version, packages);
        let mut sha256 = Sha256::default();
        sha256.update(&image);
        let sha256 = sha256.finish();
        let name = |of: &str| format!("openwrt-{version}{of}-x86-64-generic-squashfs-combined.img.gz");
        let images = |of: &str| json!([{ "filesystem": "squashfs", "name": name(of), "sha256": sha256, "size": image.len(), "type": "combined" }]);
        let target = format!("https://downloads.openwrt.org/releases/{version}/targets/x86/64");
        let profiles = json!({ "version_number": version, "target": "x86/64",
            "profiles": { "generic": { "supported_devices": [], "images": images("") } } });
        let profiles = self.put(&format!("{target}/profiles.json"), profiles.to_string().as_bytes())?;
        fs::File::options().write(true).open(profiles)?.set_modified(published)?;

        let service = "https://sysupgrade.openwrt.org";
        let bin_dir = format!("{version}/x86/64/abc");
        let built = json!({ "detail": "done", "imagebuilder_status": "done", "request_hash": "abc", "bin_dir": bin_dir,
            "version_number": version, "images": images("-abc") });
        self.put(&format!("{service}/api/v1/build"), built.to_string().as_bytes())?;
        self.put(&format!("{service}/store/{bin_dir}/{}", name("-abc")), &image)?;
        Ok(())
    }
}

/// A zip that holds `content` as `name`, stored as it is.
fn zip(name: &str, content: &[u8]) -> Vec<u8> {
    let crc = crc32(content).to_le_bytes();
    let size = (content.len() as u32).to_le_bytes();
    // From "version needed" to the length of the extra field, as both headers have it.
    let mut fields = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    for part in [crc, size, size] {
        fields.extend(part);
    }
    fields.extend((name.len() as u16).to_le_bytes());
    fields.extend([0, 0]);
    let mut zip = Vec::new();
    let mut put = |parts: &[&[u8]]| parts.iter().for_each(|part| zip.write_all(part).expect("to memory"));
    put(&[b"PK\x03\x04", &fields, name.as_bytes(), content]);
    let start = (34 - 4 + name.len() + content.len()) as u32;
    let list = 46 + name.len() as u32;
    put(&[b"PK\x01\x02\x14\0", &fields, &[0; 14], name.as_bytes()]);
    put(&[b"PK\x05\x06\0\0\0\0\x01\0\x01\0", &list.to_le_bytes(), &start.to_le_bytes(), &[0, 0]]);
    zip
}

/// The checksum a zip keeps of a file.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| if crc & 1 == 1 { crc >> 1 ^ 0xEDB8_8320 } else { crc >> 1 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_has_a_file_of_its_own_inside_the_folder() {
        assert_eq!(
            file_of("https://www.zyxel.com/global/en/support/download?model=nwa50ax-pro"),
            Path::new("www.zyxel.com/global/en/support/download_model_nwa50ax-pro")
        );
        assert_eq!(file_of("https://example.com/../../etc/passwd"), Path::new("example.com/etc/passwd"));
    }

    #[test]
    fn an_image_says_whose_it_is() {
        let bytes = image("openwrt", "25.12.7", &["ip-bridge"]);
        assert_eq!(read_image(&bytes, "openwrt").unwrap().packages, ["ip-bridge"]);
        assert_eq!(read_image(&bytes, "zyxel"), None);
        assert_eq!(read_image(b"<html>", "zyxel"), None);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926, "the checksum's published test value");
    }
}
