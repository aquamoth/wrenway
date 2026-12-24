//! Newer firmware, put on the switch by its web UI (#416). It keeps two images in its flash and runs
//! one: the new one goes over the other, so what it runs stays on it until the new one is there, found
//! good by the switch, and chosen for its next start.
//!
//! As a browser does it on V2.90(AAZI.3) (`pages/`): the upload page's form (`cmd=5903`, by HTTP, to
//! the image it calls Backup) goes to `httpupload.cgi`; what became of it is asked of `cmd=5911`, as
//! the answer's own script does, empty until it says `FlashWriteDone`, 46 seconds later; the images'
//! page (`cmd=5905`) then has both by their version, and its form picks the one it starts next time.

use std::{net::Ipv4Addr, path::Path, time::Duration};

use wrenway_adoption::Failure;
use wrenway_zyxel_downloads::Version;

use crate::web::{self, Ui};

const UPLOAD_PAGE: u32 = 5903;
const UPLOADS: u32 = 5904;
const IMAGES_PAGE: u32 = 5905;
const CHOOSES: u32 = 5906;
const WRITTEN: u32 = 5911;
const RESTART_PAGE: u32 = 5888;
const RESTARTS: u32 = 5889;

/// How long the image, 6 MB, may take to go up: 12 seconds when it was tried.
const UPLOAD: Duration = Duration::from_secs(5 * 60);
/// How long the switch may take to write it.
const WRITE: Duration = Duration::from_secs(10 * 60);

/// One of the images on it, as its form offers them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Image {
    partition: String,
    /// `V2.90(AAZI.3) | 10/05/2026`, or whatever it says of an empty one.
    version: String,
    /// It starts this one next time.
    chosen: bool,
}

/// The images page `page` has: the choices named `partition`, each with its label.
fn images(page: &str) -> Vec<Image> {
    let choices = page.split("<input type=\"radio\" name=\"partition\"").skip(1);
    choices
        .filter_map(|choice| {
            let (input, rest) = choice.split_once('>')?;
            let partition = input.split_once("value=\"")?.1.split('"').next()?.to_string();
            let version = rest.split_once('>')?.1.split('<').next()?.trim().to_string();
            Some(Image { partition, version, chosen: input.ends_with("checked") })
        })
        .collect()
}

/// Puts the image at `path`, called `name`, on the switch at `at`, signed in to in `ui`, and has it
/// restart into it.
pub async fn install(ui: &mut Ui, at: Ipv4Addr, path: &Path, name: &str, poll: Duration) -> Result<(), Failure> {
    let (page, _) = ui.page(at, IMAGES_PAGE).await?;
    let before = images(&page);
    let runs = before.iter().find(|image| image.chosen).and_then(|image| Version::parse(&image.version));
    let Some(runs) = runs.filter(|_| before.len() == 2) else {
        return Err(Failure::new("its web UI doesn't tell the two images it keeps"));
    };

    let (page, _) = ui.page(at, UPLOAD_PAGE).await?;
    let spare = images(&page).into_iter().find(|image| image.version == "Backup");
    let spare = spare.filter(|spare| before.iter().any(|image| image.partition == spare.partition && !image.chosen));
    let Some(spare) = spare else {
        return Err(Failure::new("its web UI doesn't tell which of its images it doesn't run"));
    };
    let form = web::form_on(&page, UPLOAD_PAGE, UPLOADS)?;
    let set = [("upmethod", "1"), ("partition", spare.partition.as_str())];
    let mut fields = web::fill(&form, UPLOAD_PAGE, &set, web::pressed(&form))?;
    // The page's script turns the other method's fields off.
    fields.retain(|(name, _)| !name.starts_with("tftp_"));
    let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    let answer = ui.web.upload(at, "/cgi-bin/httpupload.cgi", &fields, ("http_file", name), path, UPLOAD).await?;
    let answer = answer.ok_or_else(|| Failure::new("it took too long to take the image"))?;
    if !answer.contains(&format!("cmd={WRITTEN}")) {
        return Err(Failure::new("it didn't take the image"));
    }
    written(ui, at, poll).await?;

    let (page, _) = ui.page(at, IMAGES_PAGE).await?;
    let new = images(&page).into_iter().find(|image| image.partition == spare.partition && !image.chosen);
    let version = new.as_ref().and_then(|new| Version::parse(&new.version));
    if version.is_none_or(|version| version.model != runs.model) {
        return Err(Failure::new("the image it wrote isn't one for it"));
    }
    let form = web::form_on(&page, IMAGES_PAGE, CHOOSES)?;
    ui.submit(at, IMAGES_PAGE, &form, &[("partition", &spare.partition)], web::pressed(&form)).await?;
    let (page, _) = ui.page(at, IMAGES_PAGE).await?;
    if !images(&page).iter().any(|image| image.partition == spare.partition && image.chosen) {
        return Err(Failure::new("it didn't take the new image for its next start"));
    }
    restart(ui, at).await
}

/// Waits until it wrote the image.
async fn written(ui: &mut Ui, at: Ipv4Addr, poll: Duration) -> Result<(), Failure> {
    let until = tokio::time::Instant::now() + WRITE;
    while tokio::time::Instant::now() < until {
        tokio::time::sleep(poll).await;
        // Busy writing, it may not answer.
        let said = ui.get(at, WRITTEN, &[]).await.ok().flatten().unwrap_or_default();
        if said.contains("FlashWriteDone") {
            return Ok(());
        }
        if said.contains("FlashWriteFailed") || said.contains("FileNameError") {
            return Err(Failure::new("it refused the image"));
        }
    }
    Err(Failure::new("it took too long to write the image"))
}

/// Restarts it, by the form on its page.
pub async fn restart(ui: &mut Ui, at: Ipv4Addr) -> Result<(), Failure> {
    let (page, _) = ui.page(at, RESTART_PAGE).await?;
    let form = web::form_on(&page, RESTART_PAGE, RESTARTS)?;
    ui.submit(at, RESTART_PAGE, &form, &[], web::pressed(&form)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_images_are_read_from_its_pages() {
        let image = |partition: &str, version: &str, chosen| Image {
            partition: partition.into(),
            version: version.into(),
            chosen,
        };
        assert_eq!(
            images(include_str!("../pages/v2.90-aazi.3/5905-images.html")),
            [image("0", "V2.80(AAZI.1) | 08/08/2024", false), image("1", "V2.90(AAZI.3) | 10/05/2026", true)]
        );
        let page = include_str!("../pages/v2.90-aazi.3/5903-firmware.html");
        assert_eq!(images(page), [image("1", "Active", false), image("0", "Backup", true)]);
        let form = web::form_on(page, UPLOAD_PAGE, UPLOADS).unwrap();
        let sent = web::fill(&form, UPLOAD_PAGE, &[("upmethod", "1")], web::pressed(&form)).unwrap();
        let names: Vec<&str> = sent.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["XSSID", "upmethod", "tftp_srvip", "tftp_file", "partition", "cmd", "sysSubmit"]);
    }
}
