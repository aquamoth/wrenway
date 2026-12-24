//! Zyxel's firmware for its switches and access points (#416, ADR 0021), shared by the drivers of
//! both. Zyxel has no interface for programs: its download page is read, which lists a model's
//! latest versions, each with its date, the zip that holds it and the zip's SHA-256. The router
//! fetches the zip from Zyxel's own server, as the owner would; nothing is passed on.
//!
//! A version is `V7.12(ACGE.1)`: the release line, the model's own letters, and the fix within the
//! line. The letters must be the ones the device runs: they are what makes a file its own.

mod zip;

use std::path::{Path, PathBuf};

use wrenway_adoption::{
    Failure, FirmwareFile, FirmwareRelease, FirmwareStep, FirmwareTrouble, Internet, Timestamp, firmware_token,
};

use zip::unpack;

/// Zyxel's download page, for the model that follows, as in [`page_of`].
pub const PAGE: &str = "https://www.zyxel.com/global/en/support/download?model=";
/// Where Zyxel keeps its files: a link on the page that goes anywhere else isn't followed.
pub const FILES: &str = "https://download.zyxel.com/";

/// The image in Zyxel's zip at `zip`, the file in it whose name ends in `.<extension>`: unpacked beside
/// the zip, and its name.
pub async fn image_in(zip: &Path, extension: &'static str) -> Result<(PathBuf, String), Failure> {
    let image = zip.with_extension("image");
    let (zip, to) = (zip.to_path_buf(), image.clone());
    let name = tokio::task::spawn_blocking(move || unpack(&zip, extension, &to))
        .await
        .map_err(|e| Failure::new(e.to_string()))?
        .map_err(|e| Failure::new(format!("Zyxel's file couldn't be unpacked: {e}")))?;
    // It goes into commands and headers.
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.()".contains(c)) {
        return Err(Failure::new("Zyxel's file holds an image with an unexpected name"));
    }
    Ok((image, name))
}

/// The address of Zyxel's download page for `model`: `…?model=nwa50ax-pro`.
pub fn page_of(model: &str) -> String {
    let words: Vec<String> = model.split_whitespace().map(str::to_ascii_lowercase).collect();
    format!("{PAGE}{}", words.join("-"))
}

/// A version of Zyxel's firmware, in parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// `7.12`: its release line.
    pub line: (u32, u32),
    /// `ACGE`: the model it is for.
    pub model: String,
    /// `1`: the fix within the line.
    pub fix: u32,
}

impl Version {
    /// `V7.12(ACGE.1)`, `7.12(ACGE.1)C0`, `V2.90(AAZI.3) | 10/05/2026`: with or without the `V`, and
    /// the `C0` every release ends in. `None` for anything else, such as a beta, which ends in `b1`.
    pub fn parse(text: &str) -> Option<Version> {
        let text = firmware_token(text.trim());
        let (line, rest) = text.strip_prefix(['V', 'v']).unwrap_or(text).split_once('(')?;
        let (inside, end) = rest.split_once(')')?;
        let released = end.is_empty()
            || end.strip_prefix('C').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let (model, fix) = inside.split_once('.')?;
        let (major, minor) = line.split_once('.')?;
        if !released || model.is_empty() || !model.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        Some(Version {
            line: (major.parse().ok()?, minor.parse().ok()?),
            model: model.to_ascii_uppercase(),
            fix: fix.parse().ok()?,
        })
    }

    fn order(&self) -> ((u32, u32), u32) {
        (self.line, self.fix)
    }
}

/// As the device tells it: `V7.12(ACGE.1)`.
impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Version { line: (major, minor), model, fix } = self;
        // Zyxel writes the minor with two digits: 7.10, 2.90.
        write!(f, "V{major}.{minor:02}({model}.{fix})")
    }
}

/// One firmware the page lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub version: Version,
    /// The day Zyxel published it.
    pub published_at: Option<Timestamp>,
    /// The zip that holds it, its spaces encoded.
    pub address: String,
    /// The zip's SHA-256: 64 lowercase hex digits.
    pub sha256: String,
}

/// The firmware `page` lists, in its order. A row that doesn't read is left out: one without a
/// checksum, or whose file is elsewhere than on Zyxel's own server, is never installed.
pub fn listed(page: &str) -> Vec<Listed> {
    page.split("<tr").skip(1).filter_map(|row| row_of(row.split("</tr>").next()?)).collect()
}

fn row_of(row: &str) -> Option<Listed> {
    if !cell(row, "view-nothing-2-table-column")?.eq_ignore_ascii_case("firmware") {
        return None;
    }
    let version = Version::parse(cell(row, "view-field-version-table-column")?)?;
    let day = cell(row, "view-field-release-date-table-column").unwrap_or_default();
    let published_at = jiff_day(day);
    let address = row
        .split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .find(|address| address.starts_with(FILES) && address.to_ascii_lowercase().ends_with(".zip"))?
        .replace("&amp;", "&")
        .replace(' ', "%20");
    let sha256: String = row
        .split_once("SHA-256:")?
        .1
        .trim_start()
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (sha256.len() == 64).then_some(Listed { version, published_at, address, sha256 })
}

/// The text of the cell whose `headers` say `column`, without what follows its first tag.
fn cell<'a>(row: &'a str, column: &str) -> Option<&'a str> {
    let (_, rest) = row.split_once(&format!("headers=\"{column}\""))?;
    let (_, text) = rest.split_once('>')?;
    Some(text.split('<').next().unwrap_or_default().trim())
}

/// Midnight UTC of a day as the page writes it: `October 22, 2026`.
fn jiff_day(day: &str) -> Option<Timestamp> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let mut words = day.split([' ', ',']).filter(|w| !w.is_empty());
    let month = words.next()?.to_ascii_lowercase();
    let month = MONTHS.iter().position(|m| *m == month)? + 1;
    let (day, year): (u8, u16) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
    format!("{year:04}-{month:02}-{day:02}T00:00:00Z").parse().ok()
}

/// Every firmware Zyxel lists for `model`.
async fn fetched(model: &str, internet: &dyn Internet) -> Result<Vec<Listed>, FirmwareTrouble> {
    let page = internet.get(&page_of(model)).await?;
    let listed = page.text().map(|page| listed(&page)).unwrap_or_default();
    if listed.is_empty() {
        return Err(FirmwareTrouble::Internet(format!("Zyxel's download page lists no firmware for {model}.")));
    }
    Ok(listed)
}

/// The versions newer than `running` that Zyxel lists for `model`, oldest first; `installs`: whether
/// the driver can install them.
pub async fn newer(
    model: &str,
    running: &str,
    installs: bool,
    internet: &dyn Internet,
) -> Result<Vec<FirmwareRelease>, FirmwareTrouble> {
    let Some(running) = Version::parse(running) else {
        let why = format!("{running} isn't a version as Zyxel names them.");
        return Err(FirmwareTrouble::NoFile(why));
    };
    let mut newer: Vec<Listed> = fetched(model, internet)
        .await?
        .into_iter()
        .filter(|l| l.version.model == running.model && l.version.order() > running.order())
        .collect();
    newer.sort_by_key(|l| l.version.order());
    newer.dedup_by_key(|l| l.version.order());
    Ok(newer
        .into_iter()
        .map(|l| FirmwareRelease {
            version: l.version.to_string(),
            step: if l.version.line == running.line { FirmwareStep::Fix } else { FirmwareStep::NewLine },
            published_at: l.published_at,
            installs,
        })
        .collect())
}

/// The zip that holds `version` of `model`'s firmware.
pub async fn file(model: &str, version: &str, internet: &dyn Internet) -> Result<FirmwareFile, FirmwareTrouble> {
    let wanted = Version::parse(version);
    fetched(model, internet)
        .await?
        .into_iter()
        .find(|l| Some(&l.version) == wanted.as_ref())
        .map(|l| FirmwareFile { address: l.address, sha256: l.sha256, size: None })
        .ok_or_else(|| FirmwareTrouble::NoFile(format!("Zyxel no longer lists {version} for {model}.")))
}

#[cfg(test)]
mod tests {
    use wrenway_adoption::Page;

    use super::*;

    /// Rows of Zyxel's page for the NWA50AX PRO as it was on 2026-12-24, but for its scripts, dialogs
    /// and other kinds of files.
    const NWA50AX_PRO: &str = include_str!("../pages/nwa50ax-pro.html");

    struct Site(&'static str);

    #[async_trait::async_trait]
    impl Internet for Site {
        async fn get(&self, address: &str) -> Result<Page, FirmwareTrouble> {
            assert_eq!(address, "https://www.zyxel.com/global/en/support/download?model=nwa50ax-pro");
            Ok(Page { status: 200, body: self.0.into(), modified: None })
        }

        async fn post(&self, _: &str, _: String) -> Result<Page, FirmwareTrouble> {
            unreachable!("nothing is posted to Zyxel")
        }
    }

    #[test]
    fn a_version_reads_as_the_device_and_the_page_write_it_and_a_beta_is_none() {
        for text in ["V7.12(ACGE.1)", "7.12(ACGE.1)C0", "V7.12(ACGE.1) | 10/05/2026"] {
            assert_eq!(Version::parse(text).unwrap().to_string(), "V7.12(ACGE.1)", "{text}");
        }
        assert_eq!(Version::parse("V7.05(ACGE.0)").unwrap().to_string(), "V7.05(ACGE.0)");
        for text in ["7.12(ACGE.2)b1", "7.12", "25.12.6 (r33311-981c978eff)", ""] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }

    #[test]
    fn the_page_lists_each_version_with_its_day_its_zip_and_its_checksum() {
        let listed = listed(NWA50AX_PRO);
        let versions: Vec<String> = listed.iter().map(|l| l.version.to_string()).collect();
        assert_eq!(versions, ["V7.12(ACGE.1)", "V7.12(ACGE.0)", "V7.10(ACGE.4)"], "its driver and manuals left out");
        assert_eq!(
            listed[0].address,
            "https://download.zyxel.com/NWA50AX_PRO/firmware/NWA50AX%20PRO_7.12(ACGE.1)C0.zip"
        );
        assert!(listed[0].sha256.starts_with("27f584e8"), "{}", listed[0].sha256);
        assert_eq!(listed[0].published_at, Some("2026-10-22T00:00:00Z".parse().unwrap()));
    }

    #[test]
    fn a_row_without_a_checksum_or_with_a_file_elsewhere_is_left_out() {
        let elsewhere = NWA50AX_PRO.replace("https://download.zyxel.com/", "https://download.example.com/");
        assert_eq!(listed(&elsewhere), []);
        assert_eq!(listed(&NWA50AX_PRO.replace("SHA-256:", "SHA-1:")), []);
    }

    #[tokio::test]
    async fn newer_versions_are_told_oldest_first_as_a_fix_or_a_new_line() {
        let from = |running: &'static str| newer("NWA50AX PRO", running, true, &Site(NWA50AX_PRO));
        let steps = |releases: Vec<FirmwareRelease>| -> Vec<(String, FirmwareStep)> {
            releases.into_iter().map(|r| (r.version, r.step)).collect()
        };
        assert_eq!(
            steps(from("V7.10(ACGE.4)").await.unwrap()),
            [
                ("V7.12(ACGE.0)".to_string(), FirmwareStep::NewLine),
                ("V7.12(ACGE.1)".to_string(), FirmwareStep::NewLine)
            ]
        );
        assert_eq!(steps(from("V7.12(ACGE.0)").await.unwrap()), [("V7.12(ACGE.1)".to_string(), FirmwareStep::Fix)]);
        assert_eq!(from("V7.12(ACGE.1)").await.unwrap(), []);
        assert_eq!(from("V7.10(ABYW.4)").await.unwrap(), [], "another model's letters");
        let unread = newer("NWA50AX PRO", "V7.10(ACGE.4)", true, &Site("<html>")).await;
        assert!(matches!(unread, Err(FirmwareTrouble::Internet(_))), "{unread:?}");
    }
}
