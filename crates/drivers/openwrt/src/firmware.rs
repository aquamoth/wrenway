//! Newer OpenWrt (#416): which releases there are for the very device, from OpenWrt's own lists; an
//! image of one with the packages the device has, made by OpenWrt's build service, as its own
//! upgrade page (`luci-app-attendedsysupgrade`) has it made; and its upgrade, as LuCI does it: the
//! image goes up, is checked by the device, and `sysupgrade` installs it, keeping its settings, its
//! root password and its certificate.
//!
//! The plain image OpenWrt publishes has only its first boot's packages: an upgrade to it would lose
//! the ones the router installed (#214), and any the owner did. So the image is always the build
//! service's. A device that can't list its packages gets what lists them ([`LISTER`]), and is only
//! told of where that fails.

use std::{collections::BTreeMap, net::Ipv4Addr, path::Path, time::Duration};

use serde_json::{Value, json};
use wrenway_adoption::{
    Failure, FirmwareFile, FirmwareRelease, FirmwareStep, FirmwareTrouble, Internet, Page, firmware_token,
};

use crate::{
    CONFIRMED_FIRMWARE,
    ubus::{Error, Ubus},
};

/// OpenWrt's own lists and images.
const DOWNLOADS: &str = "https://downloads.openwrt.org";
/// OpenWrt's build service.
const BUILDS: &str = "https://sysupgrade.openwrt.org";
/// Where LuCI puts an image, the one path root's session may upload to, check and install.
const IMAGE: &str = "/tmp/firmware.bin";
/// How long the build service may take, its queue included: it took 2 min 20 s when it was tried.
const BUILD: Duration = Duration::from_secs(30 * 60);
/// How long an image may take to go up: 12 MB.
const UPLOAD: Duration = Duration::from_secs(10 * 60);

/// A release by its numbers, `25.12.6`: its line `25.12`, and the fix within it.
type Version = ((u32, u32), u32);

/// `None` for a release candidate or a snapshot, which has no numbers to go on from.
fn version(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|part| part.parse::<u32>().ok());
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(year), Some(month), Some(fix), None) => Some(((year?, month?), fix?)),
        _ => None,
    }
}

fn told((line, fix): Version) -> String {
    format!("{}.{:02}.{fix}", line.0, line.1)
}

/// Which of the releases in `list` a device on `running` is told of, oldest first: the newest of its
/// own line, and of the next line the newest and the newest `tested`. Never a line further on:
/// OpenWrt supports an upgrade that keeps the settings from one line to the next alone.
fn choose(running: Version, list: &[Version], tested: &[Version]) -> Vec<Version> {
    let newest = |line: (u32, u32), of: &[Version]| {
        of.iter().filter(|v| v.0 == line && **v > running && list.contains(v)).max().copied()
    };
    let next = list.iter().map(|v| v.0).filter(|line| *line > running.0).min();
    let mut chosen: Vec<Version> = newest(running.0, list).into_iter().collect();
    if let Some(next) = next {
        chosen.extend(newest(next, tested));
        chosen.extend(newest(next, list));
    }
    chosen.sort();
    chosen.dedup();
    chosen
}

/// What lets root's session list the packages, on a device that came without it: LuCI's own upgrade
/// page, which OpenWrt's published images have, and its file that tells it is installed.
pub(super) const LISTER: (&str, &str) =
    ("luci-app-attendedsysupgrade", "/usr/share/rpcd/acl.d/luci-app-attendedsysupgrade.json");

/// What the device is, for OpenWrt's lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Board {
    /// `realtek/rtl838x`.
    target: String,
    /// `zyxel,gs1900-10hp-a1`.
    name: String,
    /// `squashfs`.
    filesystem: String,
    /// Whether it is a computer that starts by EFI.
    efi: bool,
    /// Its packages, by name; `None` where its session may not list them.
    pub(super) packages: Option<Vec<String>>,
}

impl Board {
    fn is_a_computer(&self) -> bool {
        self.target.starts_with("x86/")
    }

    /// The kind of image that upgrades it.
    fn image(&self) -> &'static str {
        match (self.is_a_computer(), self.efi) {
            (true, true) => "combined-efi",
            (true, false) => "combined",
            (false, _) => "sysupgrade",
        }
    }

    /// The image for it among `images`.
    fn image_in<'a>(&self, images: &'a Value) -> Option<&'a Value> {
        let mut images = images.as_array()?.iter().filter(|image| image["type"] == self.image());
        // Some boards have one filesystem alone, and some images say none.
        let first = images.clone().next();
        images.find(|image| image["filesystem"] == self.filesystem.as_str()).or(first)
    }

    /// Its profile in `profiles.json`, if an image of that release is for it.
    fn profile(&self, profiles: &Value) -> Option<String> {
        let profiles = profiles["profiles"].as_object()?;
        let (name, _) = profiles.iter().find(|(name, profile)| {
            let supported = profile["supported_devices"].as_array().into_iter().flatten().any(|d| *d == self.name);
            let this = if self.is_a_computer() { name.as_str() == "generic" } else { supported };
            this && self.image_in(&profile["images"]).is_some()
        })?;
        Some(name.clone())
    }
}

/// Reads what the device at `at` is, in `ubus`'s signed-in session.
pub(super) async fn board(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Board, Failure> {
    let board = ubus.call(at, "system", "board", json!({})).await.map_err(|e| e.failure("couldn't read its board"))?;
    let text = |pointer: &str| board.pointer(pointer).and_then(Value::as_str).map(str::to_string);
    let target = text("/release/target").ok_or_else(|| Failure::new("it doesn't tell its target"))?;
    let known = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric() || "/_-".contains(c));
    if !known(&target) {
        return Err(Failure::new("it doesn't tell its target"));
    }
    let efi = target.starts_with("x86/")
        && match ubus.call(at, "file", "stat", json!({ "path": "/sys/firmware/efi" })).await {
            Ok(_) => true,
            Err(Error::Status(4)) => false,
            // Guessed wrong, it wouldn't start again.
            Err(e) => return Err(e.failure("couldn't tell how it starts")),
        };
    let packages = match ubus.call(at, "rpc-sys", "packagelist", json!({ "all": false })).await {
        Ok(list) => list["packages"].as_object().map(|p| p.keys().cloned().collect()),
        Err(Error::AccessDenied | Error::Refused(..) | Error::Status(_)) => None,
        Err(e) => return Err(e.failure("couldn't list its packages")),
    };
    Ok(Board {
        target,
        name: text("/board_name").unwrap_or_default(),
        filesystem: text("/rootfs_type").unwrap_or_else(|| "squashfs".into()),
        efi,
        packages: packages.filter(|p: &Vec<String>| !p.is_empty()),
    })
}

/// `page` as JSON, where the site had it.
fn json_of(page: &Page, what: &str) -> Result<Value, FirmwareTrouble> {
    let read = (page.status == 200).then(|| serde_json::from_slice(&page.body).ok()).flatten();
    read.ok_or_else(|| FirmwareTrouble::Internet(format!("{what} couldn't be read (HTTP {}).", page.status)))
}

fn profiles_of(version: &str, target: &str) -> String {
    format!("{DOWNLOADS}/releases/{version}/targets/{target}/profiles.json")
}

/// The releases newer than `running` there are for `board`.
pub(super) async fn newer(
    running: &str,
    board: &Board,
    internet: &dyn Internet,
) -> Result<Option<Vec<FirmwareRelease>>, FirmwareTrouble> {
    let Some(running) = version(firmware_token(running)) else { return Ok(None) };
    let list = json_of(&internet.get(&format!("{DOWNLOADS}/.versions.json")).await?, "OpenWrt's list of releases")?;
    let list: Vec<Version> =
        list["versions_list"].as_array().into_iter().flatten().filter_map(|v| version(v.as_str()?)).collect();
    if list.is_empty() {
        return Err(FirmwareTrouble::Internet("OpenWrt's list of releases couldn't be read.".into()));
    }
    let tested: Vec<Version> = CONFIRMED_FIRMWARE.iter().filter_map(|v| version(v)).collect();
    let mut newer = Vec::new();
    for release in choose(running, &list, &tested) {
        let version = told(release);
        let page = internet.get(&profiles_of(&version, &board.target)).await?;
        // Its line may no longer have the target, or not be built for it yet.
        if page.status == 404 || board.profile(&json_of(&page, "OpenWrt's list of images")?).is_none() {
            continue;
        }
        newer.push(FirmwareRelease {
            version,
            step: if release.0 == running.0 { FirmwareStep::Fix } else { FirmwareStep::NewLine },
            published_at: page.modified,
            installs: board.packages.is_some(),
        });
    }
    Ok(Some(newer))
}

/// Has the build service make the image of `version` for `board`, with its packages, and gives where
/// it is; asked every `poll` whether it is done.
pub(super) async fn file(
    version: &str,
    board: &Board,
    poll: Duration,
    internet: &dyn Internet,
) -> Result<FirmwareFile, FirmwareTrouble> {
    let no_file = |why: String| FirmwareTrouble::NoFile(why);
    if self::version(version).is_none() {
        return Err(no_file(format!("{version} isn't a release of OpenWrt.")));
    }
    let packages =
        board.packages.as_ref().ok_or_else(|| no_file("It doesn't list its packages: upgrade it by hand.".into()))?;
    let profiles = internet.get(&profiles_of(version, &board.target)).await?;
    let profile = board
        .profile(&json_of(&profiles, "OpenWrt's list of images")?)
        .ok_or_else(|| no_file(format!("OpenWrt {version} has no image for it.")))?;
    let request = json!({
        "profile": profile,
        "target": board.target,
        "version": version,
        "packages": packages,
        // Those packages and no others.
        "diff_packages": true,
        "filesystem": board.filesystem,
        "client": "wrenway",
    });
    let until = tokio::time::Instant::now() + BUILD;
    let mut page = internet.post(&format!("{BUILDS}/api/v1/build"), request.to_string()).await?;
    let mut hash = None;
    let built = loop {
        let answer: Value = serde_json::from_slice(&page.body).unwrap_or_default();
        match page.status {
            200 => break answer,
            202 => {}
            // It tells why it can't: a package the release doesn't have.
            400 | 422 | 500 if answer["detail"].is_string() => {
                let why = answer["detail"].as_str().unwrap_or_default().trim_start_matches("Error: ").to_string();
                return Err(no_file(format!("OpenWrt couldn't make an image with its packages: {why}")));
            }
            status => {
                return Err(FirmwareTrouble::Internet(format!(
                    "OpenWrt's build service didn't answer (HTTP {status})."
                )));
            }
        }
        if let Some(told) = answer["request_hash"].as_str().filter(|h| h.bytes().all(|b| b.is_ascii_alphanumeric())) {
            hash = Some(told.to_string());
        }
        let hash =
            hash.as_ref().ok_or_else(|| FirmwareTrouble::Internet("OpenWrt's build service didn't answer.".into()))?;
        if tokio::time::Instant::now() >= until {
            return Err(FirmwareTrouble::Internet("OpenWrt's build service took too long.".into()));
        }
        tokio::time::sleep(poll).await;
        page = internet.get(&format!("{BUILDS}/api/v1/build/{hash}")).await?;
    };
    let unread = || FirmwareTrouble::Internet("OpenWrt's build service's answer couldn't be read.".into());
    if built["version_number"] != version {
        return Err(unread());
    }
    let image =
        board.image_in(&built["images"]).ok_or_else(|| no_file(format!("OpenWrt {version} has no image for it.")))?;
    let text = |value: &Value| {
        let plain = |s: &&str| {
            !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) && !s.is_empty()
        };
        value.as_str().filter(plain).map(str::to_string).ok_or_else(unread)
    };
    let sha256 = text(&image["sha256"])?.to_ascii_lowercase();
    if sha256.len() != 64 {
        return Err(unread());
    }
    Ok(FirmwareFile {
        address: format!("{BUILDS}/store/{}/{}", text(&built["bin_dir"])?, text(&image["name"])?),
        sha256,
        size: image["size"].as_u64(),
    })
}

/// Puts the image at `path` on the device at `at`, signed in to in `ubus`, has it checked, and has it
/// install it, keeping its settings.
pub(super) async fn install(ubus: &mut Ubus, at: Ipv4Addr, path: &Path) -> Result<(), Failure> {
    let ready = ready(ubus, at, path).await;
    if ready.is_err() {
        // It is in its memory: not left there.
        let _ = ubus.call(at, "file", "remove", json!({ "path": IMAGE })).await;
        return ready;
    }
    match ubus.call(at, "file", "exec", json!({ "command": "/sbin/sysupgrade", "params": [IMAGE] })).await {
        // Down before the command ended (7, a timeout), or before it answered.
        Err(Error::Status(7) | Error::NoAnswer(_)) => Ok(()),
        Err(e) => Err(e.failure("it didn't install the image")),
        Ok(ran) if ran["code"] == 0 => Ok(()),
        Ok(ran) => Err(Failure::new(format!("it didn't install the image: {}", said(&ran)))),
    }
}

/// The image on it, and found good by it.
async fn ready(ubus: &mut Ubus, at: Ipv4Addr, path: &Path) -> Result<(), Failure> {
    let answer = ubus.upload(at, IMAGE, path, UPLOAD).await?;
    let size = std::fs::metadata(path).map(|m| m.len()).ok();
    if answer["size"].as_u64() != size {
        let why = answer["failure"][1].as_str().or(answer["message"].as_str()).unwrap_or("it didn't take it all");
        return Err(Failure::new(format!("the image couldn't be put on it: {why}")));
    }
    let checked = ubus
        .call(at, "system", "validate_firmware_image", json!({ "path": IMAGE }))
        .await
        .map_err(|e| e.failure("it couldn't check the image"))?;
    if checked["valid"] != true {
        let failed: BTreeMap<String, Value> = serde_json::from_value(checked["tests"].clone()).unwrap_or_default();
        let failed: Vec<String> = failed.into_iter().filter(|(_, ok)| *ok != true).map(|(test, _)| test).collect();
        return Err(Failure::new(format!("it refuses the image as not for it ({})", failed.join(", "))));
    }
    let tested = ubus
        .call(at, "file", "exec", json!({ "command": "/sbin/sysupgrade", "params": ["--test", IMAGE] }))
        .await
        .map_err(|e| e.failure("it couldn't check the image"))?;
    if tested["code"] != 0 {
        return Err(Failure::new(format!("it refuses the image: {}", said(&tested))));
    }
    Ok(())
}

/// The last line a command printed.
fn said(ran: &Value) -> String {
    let lines = [&ran["stderr"], &ran["stdout"]].into_iter().filter_map(Value::as_str);
    lines.flat_map(str::lines).map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("it said nothing").to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use super::*;

    fn versions(list: &[&str]) -> Vec<Version> {
        list.iter().map(|v| version(v).unwrap()).collect()
    }

    #[test]
    fn a_device_is_told_of_its_own_lines_newest_and_the_next_lines_newest_and_tested() {
        let list = versions(&["24.10.6", "25.12.6", "25.12.7", "26.06.0", "26.06.1", "26.12.0"]);
        let choose = |running: &str, tested: &[&str]| -> Vec<String> {
            choose(version(running).unwrap(), &list, &versions(tested)).into_iter().map(told).collect()
        };
        assert_eq!(choose("25.12.6", &["25.12.6"]), ["25.12.7", "26.06.1"]);
        assert_eq!(choose("25.12.7", &["26.06.0", "26.12.0"]), ["26.06.0", "26.06.1"]);
        assert_eq!(choose("26.12.0", &[]), [""; 0]);
        for text in ["25.12.0-rc1", "SNAPSHOT", "25.12"] {
            assert_eq!(version(text), None, "{text}");
        }
    }

    /// OpenWrt's sites as a script: each address asked for, with the body posted, and its answers in
    /// order, the last one again and again.
    pub(crate) struct Sites {
        pages: Vec<(&'static str, Vec<(u16, Value)>)>,
        asked: Mutex<Vec<(String, Option<Value>)>>,
    }

    impl Sites {
        pub(crate) fn new(pages: Vec<(&'static str, Vec<(u16, Value)>)>) -> Sites {
            Sites { pages, asked: Mutex::default() }
        }

        fn answer(&self, address: &str, body: Option<Value>) -> Page {
            let mut asked = self.asked.lock().unwrap();
            let before = asked.iter().filter(|(a, _)| a == address).count();
            asked.push((address.into(), body));
            let answers = self.pages.iter().find(|(end, _)| address.ends_with(end)).map(|(_, a)| a.as_slice());
            let (status, body) = answers.and_then(|a| a.get(before).or(a.last())).cloned().unwrap_or((404, json!({})));
            Page { status, body: body.to_string().into(), modified: Some("2030-01-02T03:04:05Z".parse().unwrap()) }
        }
    }

    #[async_trait::async_trait]
    impl Internet for Sites {
        async fn get(&self, address: &str) -> Result<Page, FirmwareTrouble> {
            Ok(self.answer(address, None))
        }

        async fn post(&self, address: &str, body: String) -> Result<Page, FirmwareTrouble> {
            Ok(self.answer(address, serde_json::from_str(&body).ok()))
        }
    }

    fn switch() -> Board {
        Board {
            target: "realtek/rtl838x".into(),
            name: "zyxel,gs1900-10hp-a1".into(),
            filesystem: "squashfs".into(),
            efi: false,
            packages: Some(vec!["base-files".into(), "ip-bridge".into()]),
        }
    }

    /// `profiles.json` of a target with the switch and another device, trimmed.
    fn profiles() -> Value {
        let images = |name: &str| {
            json!([{ "filesystem": "initramfs", "name": format!("{name}-initramfs"), "type": "kernel" },
                { "filesystem": "squashfs", "name": format!("{name}-sysupgrade.bin"), "type": "sysupgrade" }])
        };
        json!({ "profiles": {
            "netgear_gs108t-v3": { "supported_devices": ["netgear,gs108t-v3"], "images": images("netgear") },
            "zyxel_gs1900-10hp-a1": { "supported_devices": ["zyxel,gs1900-10hp-a1"], "images": images("zyxel") },
        } })
    }

    #[tokio::test]
    async fn a_release_is_told_of_only_where_it_has_an_image_for_the_device() {
        let sites = Sites::new(vec![
            (".versions.json", vec![(200, json!({ "versions_list": ["26.06.0", "25.12.7", "25.12.6"] }))]),
            ("releases/25.12.7/targets/realtek/rtl838x/profiles.json", vec![(200, profiles())]),
        ]);
        let newer = newer("25.12.6 (r1-abc)", &switch(), &sites).await.unwrap().unwrap();
        assert_eq!(newer.len(), 1, "26.06.0 has no such target: {newer:?}");
        assert_eq!((newer[0].version.as_str(), newer[0].step, newer[0].installs), ("25.12.7", FirmwareStep::Fix, true));
        assert_eq!(newer[0].published_at, Some("2030-01-02T03:04:05Z".parse().unwrap()));

        let without = Board { packages: None, ..switch() };
        assert!(!super::newer("25.12.6", &without, &sites).await.unwrap().unwrap()[0].installs, "only told of");
        assert_eq!(super::newer("SNAPSHOT (r1-abc)", &switch(), &sites).await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_build_service_makes_the_image_with_the_devices_packages() {
        let sha = "ab".repeat(32);
        let done = json!({ "version_number": "25.12.7", "bin_dir": "25.12.7/realtek/rtl838x/abc",
            "images": [{ "filesystem": "squashfs", "name": "openwrt-sysupgrade.bin", "sha256": sha, "size": 7,
                "type": "sysupgrade" }] });
        let sites = Sites::new(vec![
            ("profiles.json", vec![(200, profiles())]),
            ("/api/v1/build", vec![(202, json!({ "detail": "queued", "request_hash": "abc123" }))]),
            ("/api/v1/build/abc123", vec![(202, json!({ "detail": "started" })), (200, done)]),
        ]);
        let file = file("25.12.7", &switch(), Duration::from_millis(1), &sites).await.unwrap();
        assert_eq!(
            file.address,
            "https://sysupgrade.openwrt.org/store/25.12.7/realtek/rtl838x/abc/openwrt-sysupgrade.bin"
        );
        assert_eq!((file.sha256, file.size), (sha, Some(7)));
        let asked = sites.asked.lock().unwrap();
        let (_, body) = asked.iter().find(|(_, body)| body.is_some()).unwrap();
        let body = body.as_ref().unwrap();
        assert_eq!(body["profile"], "zyxel_gs1900-10hp-a1");
        assert_eq!(body["packages"], json!(["base-files", "ip-bridge"]));
        assert_eq!(body["diff_packages"], true, "those and no others");
    }

    #[tokio::test]
    async fn a_package_the_release_doesnt_have_is_told_by_name() {
        // As the service answered for a package that doesn't exist.
        let missing = json!({ "detail": "Error: Impossible package selection: missing (foo-bar)",
            "imagebuilder_status": "failed" });
        let sites =
            Sites::new(vec![("profiles.json", vec![(200, profiles())]), ("/api/v1/build", vec![(500, missing)])]);
        let trouble = file("25.12.7", &switch(), Duration::from_millis(1), &sites).await.unwrap_err();
        assert!(matches!(&trouble, FirmwareTrouble::NoFile(why) if why.contains("foo-bar")), "{trouble:?}");

        let sites = Sites::new(vec![("profiles.json", vec![(200, profiles())]), ("/build", vec![(503, json!({}))])]);
        let trouble = file("25.12.7", &switch(), Duration::from_millis(1), &sites).await.unwrap_err();
        assert!(matches!(trouble, FirmwareTrouble::Internet(_)), "it may work later: {trouble:?}");
    }
}
