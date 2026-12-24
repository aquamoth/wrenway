//! `cargo xtask plugin [ID ...] [--arch x86-64|arm64] [--official]`: builds and packs the plugins under
//! `plugins/`, or those named, for both platforms or one, into `target/plugins/`: a
//! `<id>-<version>-<platform>.wrenway-plugin` each, and `index.tar`, the plugin index that lists them
//! (`docs/development/plugins.md`; the formats are `crates/plugin-file`). The folder holds what the last
//! run packed, and nothing else: `lab deploy` and `board deploy` take it along to a box.
//!
//! 1. The plugin's program, the package in its folder, is built static, for musl, in a Debian 13
//!    container (`image.rs`, `plugin_build`), so its bytes don't depend on the computer. Its version is
//!    the package's.
//! 2. The third-party programs the plugin brings, if it has a `downloads.json`, are fetched and checked
//!    (`plugin/downloads.rs`).
//! 3. The plugin's root folder is put together: `plugin`, `third-party-notices.txt` (`notices.rs`) and
//!    what it brings. Each program must be one its platform runs with nothing but that folder.
//! 4. It is packed and signed with the development key, or with `--official` the release key
//!    (`WRENWAY_RELEASE_KEY` and `WRENWAY_RELEASE_PASSWORD`), then opened and unpacked as a router
//!    does, and so is the index.
//!
//! An official build is of every plugin but the example, which is never published. With `--published
//! FOLDER`, which holds what the plugins' release has (`.github/workflows/plugins.yml`), its index is
//! the published one with what is new (`plugin/index.rs`), and only the new files stay beside it.
//!
//! `cargo xtask plugin example --as VERSION [--misbehave crash|hang|flood]` packs the example as another
//! version, or a broken one, to try updates with.

mod downloads;
mod index;

use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use wrenway_plugin_file::{
    FAST, HARDEST, INDEX_FILE, Index, PROGRAM, Packed, Platform, PluginId, Source, Trust, Version,
};
use wrenway_upgrade_file as upgrade;

use crate::{image, notices, upgrade_file};
use downloads::Download;

/// The example plugin (`plugins/example`): the one that packs as another version, and is never published.
const EXAMPLE: &str = "example";

/// How the example can be broken: what its file `misbehave` may say.
const MISBEHAVIOURS: [&str; 3] = ["crash", "hang", "flood"];

const PLATFORMS: [Platform; 2] = [Platform::X86_64, Platform::Arm64];

const USAGE: &str = "usage: cargo xtask plugin [ID ...] [--arch x86-64|arm64] [--official [--published FOLDER]]
       cargo xtask plugin example --as VERSION [--misbehave crash|hang|flood] [--arch x86-64|arm64]";

/// Where the plugins are packed, in the checkout.
pub(crate) fn folder(root: &Path) -> PathBuf {
    root.join("target/plugins")
}

pub fn run(args: &[String]) -> ExitCode {
    let wanted = match Wanted::parse(args) {
        Ok(wanted) => wanted,
        Err(e) => {
            eprintln!("xtask: plugin: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if !cfg!(target_os = "linux") {
        eprintln!("xtask: plugin: plugins are built on Linux only");
        return ExitCode::from(2);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository");
    match make(root, &wanted, &folder(root)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: plugin: {e}");
            ExitCode::FAILURE
        }
    }
}

fn say(what: &str) {
    println!("xtask: plugin: {what}");
}

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Wanted {
    /// The plugins, or every one when empty.
    ids: Vec<PluginId>,
    /// The platform, or both.
    platform: Option<Platform>,
    official: bool,
    /// The folder with what the plugins' release has.
    published: Option<PathBuf>,
    /// The version the example is packed as.
    version: Option<Version>,
    /// How the example is broken.
    misbehave: Option<String>,
}

impl Wanted {
    fn parse(args: &[String]) -> Result<Wanted, String> {
        let mut wanted = Wanted::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().cloned().ok_or(format!("{arg} needs a value"));
            match arg.as_str() {
                "--official" => wanted.official = true,
                "--published" => wanted.published = Some(value()?.into()),
                "--arch" => {
                    let name = value()?;
                    let platform = PLATFORMS.into_iter().find(|p| p.name() == name);
                    wanted.platform = Some(platform.ok_or(format!("no platform {name:?}"))?);
                }
                "--as" => wanted.version = Some(value()?.parse()?),
                "--misbehave" => {
                    let how = value()?;
                    if !MISBEHAVIOURS.contains(&how.as_str()) {
                        return Err(format!("the example can't {how:?}"));
                    }
                    wanted.misbehave = Some(how);
                }
                option if option.starts_with('-') => return Err(format!("no option {option}")),
                id => wanted.ids.push(id.parse()?),
            }
        }
        let the_example = wanted.ids.iter().map(PluginId::as_str).eq([EXAMPLE]);
        if (wanted.version.is_some() || wanted.misbehave.is_some()) && (!the_example || wanted.official) {
            return Err("--as and --misbehave are for the example alone, and never official".into());
        }
        if wanted.official && wanted.ids.iter().any(|id| id.as_str() == EXAMPLE) {
            return Err("the example is never published".into());
        }
        if wanted.official && wanted.platform.is_some() {
            return Err("an official build is for both platforms".into());
        }
        if wanted.published.is_some() && !wanted.official {
            return Err("--published goes with --official".into());
        }
        Ok(wanted)
    }

    fn platforms(&self) -> Vec<Platform> {
        self.platform.map_or(PLATFORMS.to_vec(), |platform| vec![platform])
    }
}

/// A plugin of the repository.
#[derive(Debug)]
struct Plugin {
    /// Its folder under `plugins/`, by its id.
    folder: PathBuf,
    source: Source,
    /// The package its program is, whose only program has the package's name.
    package: String,
    version: Version,
    downloads: Vec<Download>,
}

/// The plugins under `plugins/`, by id: each folder there with a `plugin.json`.
fn plugins(root: &Path) -> Result<Vec<Plugin>, String> {
    let folder = root.join("plugins");
    let metadata = notices::metadata(root, &["--no-deps"])?;
    let mut plugins = Vec::new();
    for entry in fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        let folder = entry.map_err(|e| e.to_string())?.path();
        let file = folder.join("plugin.json");
        if !file.exists() {
            continue;
        }
        let bad = |e: String| format!("{}: {e}", file.display());
        let source = Source::read(&fs::read(&file).map_err(|e| bad(e.to_string()))?).map_err(bad)?;
        if folder.file_name().is_none_or(|name| name != source.id.as_str()) {
            return Err(bad(format!("the plugin {} isn't in a folder of that name", source.id)));
        }
        let cargo = folder.join("Cargo.toml");
        let package = metadata["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["manifest_path"].as_str().is_some_and(|path| Path::new(path) == cargo))
            .ok_or(format!("{} is no member of the workspace", cargo.display()))?;
        let text = |name: &str| package[name].as_str().unwrap_or_default();
        let version = text("version").parse().map_err(|e| format!("{}: {e}", cargo.display()))?;
        let downloads = downloads::read(&folder)?;
        plugins.push(Plugin { package: text("name").into(), version, source, downloads, folder });
    }
    plugins.sort_by(|a, b| a.source.id.cmp(&b.source.id));
    Ok(plugins)
}

/// The plugins of `all` that are packed: those named, or every one, but the example in an official build.
fn chosen(all: Vec<Plugin>, wanted: &Wanted) -> Result<Vec<Plugin>, String> {
    if let Some(missing) = wanted.ids.iter().find(|id| !all.iter().any(|p| p.source.id == **id)) {
        return Err(format!("there is no plugin plugins/{missing}"));
    }
    let chosen: Vec<Plugin> = all
        .into_iter()
        .filter(|p| match wanted.ids.is_empty() {
            true => !(wanted.official && p.source.id.as_str() == EXAMPLE),
            false => wanted.ids.contains(&p.source.id),
        })
        .collect();
    if chosen.is_empty() {
        return Err("there is no plugin to publish: the example never is".into());
    }
    Ok(chosen)
}

/// What signs the files, and whom a router that takes them trusts.
struct Signing {
    key: Vec<u8>,
    signers: Vec<u8>,
    trust: Trust,
}

impl Signing {
    /// With the development key, or for an official build the release key; checked as the router that takes
    /// them would, a development image or an official one.
    fn new(root: &Path, official: bool) -> Result<Signing, String> {
        let signers = upgrade_file::signers(root)?;
        let (key, keys) = if official {
            let key = crate::release::release_key()?;
            upgrade_file::release_key_is_a_signer(&key, signers.as_deref())?;
            (key, vec![])
        } else {
            let key = upgrade_file::development_key(root)?;
            let public = upgrade::public_key(&key)?;
            (key, vec![public])
        };
        let own = signers.as_deref().map(upgrade::Signers::parse).transpose().map_err(|e| e.to_string())?;
        Ok(Signing { key, signers: signers.unwrap_or_default(), trust: Trust { signers: own, keys } })
    }
}

/// Packs the example for the Raspberry Pi into `folder`, with an index that lists it, for the Pi smoke suite:
/// what is in `target/plugins/` stays.
pub(crate) fn example_for_the_pi(root: &Path, folder: &Path) -> Result<(), String> {
    let ids = vec![EXAMPLE.parse()?];
    make(root, &Wanted { ids, platform: Some(Platform::Arm64), ..Wanted::default() }, folder)
}

/// Builds and packs what is `wanted` into `folder`, in place of what it held.
fn make(root: &Path, wanted: &Wanted, folder: &Path) -> Result<(), String> {
    let began = Instant::now();
    let chosen = chosen(plugins(root)?, wanted)?;
    let signing = Signing::new(root, wanted.official)?;
    // Before anything is built: whether what is published can be read.
    let published = wanted.published.as_deref().map(|folder| index::Published::read(folder, &signing.trust));
    let published = published.transpose()?;
    let cache = image::cache_dir()?;

    // Beside the last run's, which stays until this one has made it all.
    let out = folder.with_extension("new");
    image::remove(&out)?;
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut packed = Vec::new();
    for plugin in &chosen {
        let targets: Vec<&str> = wanted.platforms().into_iter().map(target).collect();
        say(&format!("building {} for {} in a Debian 13 container", plugin.source.id, targets.join(" and ")));
        image::execute(&mut image::plugin_build(root, &cache, &plugin.package, &targets)?)?;
        for platform in wanted.platforms() {
            packed.push(pack(root, &cache, plugin, platform, wanted, &signing, &out)?);
        }
    }

    let index = match &published {
        None => index::of(&packed, serial(wanted.official)?),
        Some(published) => {
            let merged = published.with(index::of(&packed, 0))?;
            let already = merged.already.iter().map(|file| (file, "is published already"));
            let withdrawn = merged.withdrawn.iter().map(|file| (file, "was withdrawn, and stays so"));
            for (file, why) in already.chain(withdrawn) {
                say(&format!("{file} {why}"));
                fs::remove_file(out.join(file)).map_err(|e| format!("{file}: {e}"))?;
            }
            merged.index
        }
    };
    write_index(&out.join(INDEX_FILE), &index, &signing)?;

    image::remove(folder)?;
    fs::rename(&out, folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    say(&format!("{}, in {} s", folder.display(), began.elapsed().as_secs()));
    Ok(())
}

/// The serial number of an index that follows no published one: for a development build the time, so
/// that whatever is packed later is newer to a router that has seen this one.
fn serial(official: bool) -> Result<u64, String> {
    if official {
        return Ok(1);
    }
    Ok(SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs())
}

/// The target a plugin's program is built for: musl, so it needs no C library of the router's.
fn target(platform: Platform) -> &'static str {
    match platform {
        Platform::Arm64 => "aarch64-unknown-linux-musl",
        _ => "x86_64-unknown-linux-musl",
    }
}

/// Packs `plugin`, built already, for `platform` into the folder `out`, and checks the file as a router
/// does.
fn pack(
    root: &Path,
    cache: &Path,
    plugin: &Plugin,
    platform: Platform,
    wanted: &Wanted,
    signing: &Signing,
    out: &Path,
) -> Result<Packed, String> {
    let staging = root.join("target/plugin-build").join(plugin.source.id.as_str()).join(platform.name());
    image::remove(&staging)?;
    let files = staging.join("root");
    fs::create_dir_all(&files).map_err(|e| format!("{}: {e}", files.display()))?;
    let write = |name: &str, text: &str| fs::write(files.join(name), text).map_err(|e| format!("{name}: {e}"));

    let program = image::plugin_program(root, &plugin.package, target(platform));
    fs::copy(&program, files.join(PROGRAM)).map_err(|e| format!("{}: {e}", program.display()))?;
    let mut brought = Vec::new();
    for download in &plugin.downloads {
        download.take(platform, cache, &staging.join("taken"), &files)?;
        brought.push((download.name.clone(), download.licence_text(&plugin.folder)?));
    }
    let name = &plugin.source.name;
    write(notices::FILE, &notices::of_plugin(root, name, &plugin.package, target(platform), &brought)?)?;
    if let Some(version) = &wanted.version {
        write("version", &format!("{version}\n"))?;
    }
    if let Some(how) = &wanted.misbehave {
        write("misbehave", &format!("{how}\n"))?;
    }

    let version = wanted.version.as_ref().unwrap_or(&plugin.version);
    let file = out.join(wrenway_plugin_file::file_name(&plugin.source.id, version, platform));
    let failed = |e: String| format!("{}: {e}", file.display());
    let to = File::create(&file).map_err(|e| failed(e.to_string()))?;
    let level = if wanted.official { HARDEST } else { FAST };
    let packed =
        wrenway_plugin_file::pack(&plugin.source, version, platform, &files, &signing.key, &signing.signers, level, to)
            .map_err(|e| failed(e.to_string()))?;
    check(&file, &packed, &signing.trust, &staging.join("checked")).map_err(failed)?;
    say(&format!(
        "{}, {} KiB, {} KiB unpacked, SHA-256 {}",
        packed.manifest.file_name(),
        packed.size >> 10,
        packed.manifest.unpacked() >> 10,
        packed.sha256
    ));
    Ok(packed)
}

/// Checks the plugin file `file` as a router of its platform that trusts `trust` does: opens it, and
/// unpacks it into `folder`; and that each of its programs runs there.
fn check(file: &Path, packed: &Packed, trust: &Trust, folder: &Path) -> Result<(), String> {
    let manifest = &packed.manifest;
    let (size, sha256) = downloads::hash(file)?;
    if (size, &sha256) != (packed.size, &packed.sha256) {
        return Err("it isn't on the disk as it was packed".into());
    }
    let from = File::open(file).map_err(|e| e.to_string())?;
    let opened = wrenway_plugin_file::open_for(from, &manifest.id, &manifest.version, manifest.platform, trust);
    let unpacked = opened.and_then(|opened| opened.unpack_into(folder)).map_err(|e| format!("it {e}"))?;
    if unpacked != *manifest {
        return Err("its manifest isn't the one written".into());
    }
    for program in manifest.files.iter().filter(|f| f.program) {
        let bytes = fs::read(folder.join(wrenway_plugin_file::ROOT).join(&program.path)).map_err(|e| e.to_string())?;
        let interpreter = interpreter(&bytes, manifest.platform).map_err(|e| format!("{} {e}", program.path))?;
        if let Some(interpreter) = interpreter
            && !manifest.files.iter().any(|f| f.path == interpreter.trim_start_matches('/'))
        {
            return Err(format!("{} isn't static: it needs {interpreter}, which isn't in the plugin", program.path));
        }
    }
    Ok(())
}

/// The program that loads `program`, a 64-bit ELF one for `platform`, or none when it is static: a
/// plugin sees nothing of the router's, its C library included. An error for anything else.
fn interpreter(program: &[u8], platform: Platform) -> Result<Option<String>, String> {
    /// The kind of a segment that names the interpreter (`PT_INTERP`).
    const INTERPRETER: u64 = 3;
    let machine = if platform == Platform::Arm64 { 183 } else { 62 };
    let number = |at: u64, len: usize| {
        let at = usize::try_from(at).ok()?;
        let bytes = program.get(at..at.checked_add(len)?)?;
        Some(bytes.iter().rev().fold(0u64, |sum, byte| sum << 8 | u64::from(*byte)))
    };
    if !program.starts_with(b"\x7fELF\x02\x01") || number(18, 2) != Some(machine) {
        return Err(format!("is no program for {platform}"));
    }
    let find = || {
        let (table, entry, entries) = (number(32, 8)?, number(54, 2)?, number(56, 2)?);
        for segment in (0..entries).map(|n| table.saturating_add(n * entry)) {
            if number(segment, 4)? == INTERPRETER {
                let (at, len) = (number(segment + 8, 8)?, number(segment + 32, 8)?);
                let path = program.get(at as usize..at.checked_add(len)? as usize)?;
                return Some(Some(String::from_utf8_lossy(path).trim_end_matches('\0').to_owned()));
            }
        }
        Some(None)
    };
    find().ok_or("breaks off".into())
}

/// Writes the index to `file`, and reads it back as a router does.
fn write_index(file: &Path, index: &Index, signing: &Signing) -> Result<(), String> {
    let failed = |e: String| format!("{}: {e}", file.display());
    let bytes = wrenway_plugin_file::write_index(index, &signing.key, &signing.signers);
    fs::write(file, bytes.map_err(|e| failed(e.to_string()))?).map_err(|e| failed(e.to_string()))?;
    let read = index::read(file, &signing.trust)?;
    if read != *index {
        return Err(failed("it isn't the index written".into()));
    }
    say(&format!("{INDEX_FILE}, serial {}, lists:", index.serial));
    for plugin in &index.plugins {
        let versions: Vec<String> = plugin.versions.iter().map(|v| format!("{} {}", v.version, v.platform)).collect();
        say(&format!("  {}: {}", plugin.id, versions.join(", ")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Wanted, String> {
        Wanted::parse(&line.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn the_command_line_says_what_is_packed() {
        assert_eq!(parse(""), Ok(Wanted::default()));
        let arm64 = parse("example words --arch arm64").unwrap();
        assert_eq!(arm64.ids.iter().map(PluginId::as_str).collect::<Vec<_>>(), ["example", "words"]);
        assert_eq!(arm64.platforms(), [Platform::Arm64]);
        assert_eq!(parse("--official --published there").unwrap().platforms(), PLATFORMS);
        let broken = parse("example --as 1.2.0 --misbehave crash").unwrap();
        assert_eq!((broken.version.unwrap().as_str(), broken.misbehave.unwrap().as_str()), ("1.2.0", "crash"));
        for wrong in ["--arch", "--arch rpi5", "Example", "--fast", "example --as 1.2", "example --misbehave dance"] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_example_alone_is_packed_as_another_version_and_never_published() {
        for wrong in ["--as 1.1.0", "words --as 1.1.0", "example words --misbehave hang"] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
        for wrong in ["example --official", "words example --official", "example --as 1.1.0 --official"] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
        assert!(parse("--published there").is_err());
        assert!(parse("words --arch arm64 --official").is_err(), "the other platform would never be offered it");

        let example = || Plugin {
            folder: PathBuf::new(),
            source: Source::read(br#"{ "id": "example", "name": "Example", "summary": "Says hello", "interface": 1 }"#)
                .unwrap(),
            package: "wrenway-plugin-example".into(),
            version: "1.0.0".parse().unwrap(),
            downloads: vec![],
        };
        assert_eq!(chosen(vec![example()], &parse("").unwrap()).unwrap().len(), 1);
        assert!(chosen(vec![example()], &parse("--official").unwrap()).unwrap_err().contains("never is"));
        assert!(chosen(vec![example()], &parse("words").unwrap()).unwrap_err().contains("plugins/words"));
    }

    /// Over the repository as it is: each plugin is in a folder of its name, and is a package.
    #[test]
    fn the_repositorys_plugins_are_found() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let plugins = plugins(root).unwrap();
        let example = plugins.iter().find(|p| p.source.id.as_str() == EXAMPLE).unwrap();
        assert_eq!(example.package, "wrenway-plugin-example");
    }

    /// An ELF program for `machine`, with the interpreter `path` if it has one.
    fn elf(machine: u8, path: Option<&str>) -> Vec<u8> {
        let mut program = vec![0u8; 64 + 56];
        program[..6].copy_from_slice(b"\x7fELF\x02\x01");
        (program[18], program[32], program[54], program[56]) = (machine, 64, 56, 1);
        program[64] = 1;
        if let Some(path) = path {
            (program[64], program[64 + 8], program[64 + 32]) = (3, 64 + 56, path.len() as u8 + 1);
            program.extend([path.as_bytes(), b"\0"].concat());
        }
        program
    }

    #[test]
    fn a_program_is_for_its_platform_and_says_what_loads_it() {
        assert_eq!(interpreter(&elf(62, None), Platform::X86_64), Ok(None));
        assert_eq!(interpreter(&elf(183, None), Platform::Arm64), Ok(None));
        let loader = "/lib64/ld-linux-x86-64.so.2";
        assert_eq!(interpreter(&elf(62, Some(loader)), Platform::X86_64), Ok(Some(loader.into())));
        assert!(interpreter(&elf(62, None), Platform::Arm64).is_err());
        assert!(interpreter(b"#!/bin/sh\n", Platform::X86_64).is_err());
        assert_eq!(interpreter(&elf(62, Some(loader))[..100], Platform::X86_64), Err("breaks off".into()));
    }

    /// A plugin with `program` as its only file, packed and checked as [`pack`] does.
    #[cfg(unix)]
    fn packed(program: &[u8], platform: Platform, trust: impl Fn(&[u8]) -> Trust) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (files, file) = (dir.path().join("root"), dir.path().join("packed"));
        fs::create_dir(&files).unwrap();
        fs::write(files.join(PROGRAM), program).unwrap();
        fs::set_permissions(files.join(PROGRAM), fs::Permissions::from_mode(0o755)).unwrap();
        let source = br#"{ "id": "words", "name": "Words", "summary": "For a test", "interface": 1 }"#;
        let (source, version) = (Source::read(source).unwrap(), "1.0.0".parse().unwrap());
        let (key, to) = (upgrade::new_key(), File::create(&file).unwrap());
        let packed = wrenway_plugin_file::pack(&source, &version, platform, &files, &key, b"", FAST, to).unwrap();
        check(&file, &packed, &trust(&key), &dir.path().join("checked"))
    }

    #[cfg(unix)]
    #[test]
    fn what_was_packed_is_checked_as_a_router_would_whichever_platform_it_is_for() {
        let own = |key: &[u8]| Trust { signers: None, keys: vec![upgrade::public_key(key).unwrap()] };
        assert_eq!(packed(&elf(62, None), Platform::X86_64, own), Ok(()));
        assert_eq!(packed(&elf(183, None), Platform::Arm64, own), Ok(()));
        assert!(packed(&elf(62, None), Platform::Arm64, own).unwrap_err().contains("no program for arm64"));
        assert!(packed(&elf(62, Some("/lib/ld.so")), Platform::X86_64, own).unwrap_err().contains("isn't static"));
        assert!(packed(&elf(62, None), Platform::X86_64, |_| Trust::default()).unwrap_err().contains("isn't signed"));
    }
}
