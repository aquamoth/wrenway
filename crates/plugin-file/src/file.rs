//! The plugin file: written from a folder, read as a stream, unpacked into a folder, and that folder
//! checked again.

use std::{
    collections::BTreeSet,
    fs,
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
};

use wrenway_upgrade_file::{Reader, Sha256, Trust, Writer};
use zstd::stream::{read::Decoder, write::Encoder};

use crate::{
    File, ListedVersion, MANIFEST, MOST_DOCUMENT, MOST_SIGNATURE, MOST_SIGNERS, Manifest, PLUGIN_PURPOSE, Platform,
    PluginId, ROOT, Refusal, SIGNATURE, SIGNERS, Source, Version, cant_read, check_signed, read_signed, write_signed,
};

/// How hard a plugin file that is published is compressed: the hardest whose window [`MOST_WINDOW`] allows.
pub const HARDEST: i32 = 19;

/// How hard any other is: twenty times and more as fast, to not much more.
pub const FAST: i32 = 3;

/// The largest window, as a power of two, a router unpacks with: 8 MiB of memory. It bounds what a
/// file makes the router set aside before its signature is checked.
const MOST_WINDOW: u32 = 23;

/// A plugin file, as it was packed: what the index says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    pub manifest: Manifest,
    /// The file's size, in bytes.
    pub size: u64,
    /// The file's SHA-256, as lowercase hex.
    pub sha256: String,
}

impl Packed {
    /// The file as the index lists it.
    pub fn listed(&self) -> ListedVersion {
        ListedVersion {
            version: self.manifest.version.clone(),
            platform: self.manifest.platform,
            interface: self.manifest.interface,
            needs: self.manifest.needs.clone(),
            file: self.manifest.file_name(),
            size: self.size,
            unpacked: self.manifest.unpacked(),
            sha256: self.sha256.clone(),
        }
    }
}

/// Packs `folder`, the root folder of the plugin `source` at `version` built for `platform`, into a
/// plugin file written to `to`: signed with `key` (PKCS#8), carrying the signers file `signers` (or
/// none, an empty one). Every file in the folder goes in, in the order of their paths: a program is one
/// that may be run (its mode; where files have none, on Windows, the one named
/// [`PROGRAM`](crate::PROGRAM)). It is compressed at `level`, [`HARDEST`] or [`FAST`]. Fails for a folder
/// that breaks the format's rules, and for a manifest or a signers file larger than a router reads, so that
/// whatever is packed unpacks.
#[expect(clippy::too_many_arguments, reason = "each is one thing the file is made of")]
pub fn pack(
    source: &Source,
    version: &Version,
    platform: Platform,
    folder: &Path,
    key: &[u8],
    signers: &[u8],
    level: i32,
    to: impl Write,
) -> io::Result<Packed> {
    let mut files = Vec::new();
    list(folder, "", &mut files)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest = source.manifest(version, platform, files);
    manifest.check().map_err(io::Error::other)?;

    let to = Hashing { to, sha256: Sha256::default(), size: 0 };
    let mut writer = Writer::new(Encoder::new(to, level)?);
    write_signed(&mut writer, [MANIFEST, SIGNATURE], PLUGIN_PURPOSE, &manifest.to_bytes(), key, signers)?;
    for file in &manifest.files {
        writer.member(&file.path, file.size, &mut fs::File::open(folder.join(&file.path))?)?;
    }
    let Hashing { sha256, size, .. } = writer.finish()?.finish()?;
    Ok(Packed { manifest, size, sha256: sha256.finish() })
}

/// The files in `folder/within`, into `files`, each with its size and hash.
fn list(folder: &Path, within: &str, files: &mut Vec<File>) -> io::Result<()> {
    for entry in fs::read_dir(folder.join(within))? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| io::Error::other(format!("{name:?} isn't UTF-8")))?;
        let path = if within.is_empty() { name.to_owned() } else { format!("{within}/{name}") };
        // Not following a link: what it leads to may be anything of the builder's.
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            list(folder, &path, files)?;
        } else if metadata.is_file() {
            let (size, sha256) = hash(&mut fs::File::open(entry.path())?)?;
            files.push(File { program: is_program(&path, &metadata), path, size, sha256 });
        } else {
            return Err(io::Error::other(format!("{path} is neither a file nor a folder")));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn is_program(_: &str, metadata: &fs::Metadata) -> bool {
    mode(metadata) & 0o111 != 0
}

#[cfg(not(unix))]
fn is_program(path: &str, _: &fs::Metadata) -> bool {
    path == crate::PROGRAM
}

/// How many bytes `from` has, and their SHA-256.
fn hash(from: &mut impl Read) -> io::Result<(u64, String)> {
    let mut hashing = Hashing { to: io::sink(), sha256: Sha256::default(), size: 0 };
    io::copy(from, &mut hashing)?;
    Ok((hashing.size, hashing.sha256.finish()))
}

/// A writer that hashes and counts what goes through it.
struct Hashing<W: Write> {
    to: W,
    sha256: Sha256,
    size: u64,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.to.write(buf)?;
        self.sha256.update(&buf[..written]);
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

/// A plugin file opened: its manifest, signed by a key the router takes, by the format's rules, and of
/// what was asked for. Nothing of the plugin's files is read yet.
pub struct Opened<R: Read> {
    manifest: Manifest,
    /// The manifest, its signature and the signers file, as the file holds them.
    signed: [(&'static str, Vec<u8>); 3],
    archive: Reader<Decoder<'static, BufReader<R>>>,
}

/// Opens the plugin file of `version` of the plugin `id`, for this program's platform, read from `from`.
/// It checks the manifest's signature with the keys `trust` gives for the signers file the file carries,
/// and that it is the file asked for.
pub fn open<R: Read>(from: R, id: &PluginId, version: &Version, trust: &Trust) -> Result<Opened<R>, Refusal> {
    open_for(from, id, version, Platform::here(), trust)
}

/// Opens a plugin file as [`open`] does, as a router of `platform` would: for the build that made it, which
/// checks it for a platform that isn't its own. A router calls [`open`].
pub fn open_for<R: Read>(
    from: R,
    id: &PluginId,
    version: &Version,
    platform: Platform,
    trust: &Trust,
) -> Result<Opened<R>, Refusal> {
    let unreadable = |e: io::Error| cant_read(e, Refusal::Unreadable);
    let mut unpacked = Decoder::new(from).map_err(unreadable)?;
    unpacked.window_log_max(MOST_WINDOW).map_err(unreadable)?;
    let mut archive = Reader::new(unpacked);
    let [document, signature, signers] = read_signed(&mut archive, [MANIFEST, SIGNATURE], PLUGIN_PURPOSE, trust)?;
    let manifest = Manifest::read(&document)?;
    manifest.is_for(id, version, platform)?;
    Ok(Opened { manifest, signed: [(MANIFEST, document), (SIGNATURE, signature), (SIGNERS, signers)], archive })
}

impl<R: Read> Opened<R> {
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Unpacks the plugin into `folder`, which it makes: what was signed, and the plugin's files under
    /// [`ROOT`], all of it on the disk once this returns. Each member of the archive must be the
    /// manifest's next file, by name, size and hash, and there may be no more. When it fails, `folder`
    /// is gone again.
    ///
    /// Nothing may run from `folder` meanwhile: unpack beside where it goes, then rename.
    pub fn unpack_into(self, folder: &Path) -> Result<Manifest, Refusal> {
        make_folder(folder)?;
        let manifest = self.manifest.clone();
        match self.unpack(folder) {
            Ok(()) => Ok(manifest),
            Err(refusal) => {
                let _ = fs::remove_dir_all(folder);
                Err(refusal)
            }
        }
    }

    fn unpack(mut self, folder: &Path) -> Result<(), Refusal> {
        let root = folder.join(ROOT);
        make_folder(&root)?;
        // Every folder made, for a file is on the disk only once the folder that names it is.
        let mut folders = BTreeSet::from([root.clone()]);
        let damaged = |e: io::Error| cant_read(e, Refusal::Damaged);
        for file in &self.manifest.files {
            let member = self.archive.next_member().map_err(damaged)?;
            if !member.is_some_and(|m| m.name == file.path && m.size == file.size) {
                return Err(Refusal::Damaged(format!("{} isn't next in the archive, at its size", file.path)));
            }
            let path = root.join(&file.path);
            for above in folders_between(&root, &path) {
                if folders.insert(above.clone()) {
                    make_folder(&above)?;
                }
            }
            write(&path, file, &mut self.archive)?;
        }
        if self.archive.next_member().map_err(damaged)?.is_some() {
            return Err(Refusal::Damaged("the archive holds more than the manifest says".into()));
        }
        for (name, bytes) in &self.signed {
            let mut to = new_file(&folder.join(name), false)?;
            to.write_all(bytes).and_then(|()| to.sync_all()).map_err(cant_write)?;
        }
        folders.iter().map(PathBuf::as_path).chain([folder]).try_for_each(sync_folder)
    }
}

/// Writes `file`'s bytes from `from` to the new file `path`, checking its hash.
fn write(path: &Path, file: &File, from: &mut impl Read) -> Result<(), Refusal> {
    let mut to = new_file(path, file.program)?;
    let mut sha256 = Sha256::default();
    let mut buffer = vec![0; 64 * 1024];
    // Up to the member's end, which is at the size the manifest gives.
    loop {
        let read = from.read(&mut buffer).map_err(|e| cant_read(e, Refusal::Damaged))?;
        if read == 0 {
            break;
        }
        sha256.update(&buffer[..read]);
        to.write_all(&buffer[..read]).map_err(cant_write)?;
    }
    if sha256.finish() != file.sha256 {
        return Err(Refusal::Damaged(format!("{} has another SHA-256", file.path)));
    }
    to.sync_all().map_err(cant_write)
}

/// The folders under `root` down to `path`'s own, topmost first.
fn folders_between(root: &Path, path: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> =
        path.ancestors().skip(1).take_while(|above| *above != root).map(Path::to_owned).collect();
    folders.reverse();
    folders
}

/// The mode of an unpacked program and of a folder, which everyone may run or enter: a plugin runs as a
/// user of its own.
const EVERYONES: u32 = 0o755;

/// The mode of an unpacked file: everyone may read it, and run it if it is a program.
fn file_mode(program: bool) -> u32 {
    if program { EVERYONES } else { 0o644 }
}

/// A new folder, with its mode.
fn make_folder(path: &Path) -> Result<(), Refusal> {
    fs::create_dir(path).and_then(|()| set_mode(path, EVERYONES)).map_err(cant_write)
}

/// A new file, with its mode, whatever this process' umask is.
fn new_file(path: &Path, program: bool) -> Result<fs::File, Refusal> {
    let file = fs::File::options().write(true).create_new(true).open(path).map_err(cant_write)?;
    set_mode(path, file_mode(program)).map_err(cant_write)?;
    Ok(file)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Whether what `metadata` is of has `mode`: always, where files have none.
fn has_mode(metadata: &fs::Metadata, expected: u32) -> bool {
    #[cfg(unix)]
    return mode(metadata) == expected;
    #[cfg(not(unix))]
    {
        let _ = (metadata, expected);
        true
    }
}

#[cfg(unix)]
fn mode(metadata: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn sync_folder(path: &Path) -> Result<(), Refusal> {
    fs::File::open(path).and_then(|folder| folder.sync_all()).map_err(cant_write)
}

#[cfg(not(unix))]
fn sync_folder(_: &Path) -> Result<(), Refusal> {
    Ok(())
}

fn cant_write(e: io::Error) -> Refusal {
    match e.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Refusal::NoSpace,
        _ => Refusal::Failed(e.to_string()),
    }
}

/// The manifest of `version` of the plugin `id`, unpacked in `folder`: its signature checked again, and
/// that it is that version's. Whether the files are as it says is [`verify_folder`]'s to tell.
pub fn manifest_in(folder: &Path, id: &PluginId, version: &Version, trust: &Trust) -> Result<Manifest, Refusal> {
    manifest_for(folder, id, version, Platform::here(), trust)
}

fn manifest_for(
    folder: &Path,
    id: &PluginId,
    version: &Version,
    platform: Platform,
    trust: &Trust,
) -> Result<Manifest, Refusal> {
    let small = |name: &str, most: u64| {
        let mut bytes = Vec::new();
        let unreadable = |why: String| Refusal::Unreadable(format!("{name}: {why}"));
        let mut file = plain_file(&folder.join(name), unreadable)?.take(most + 1);
        file.read_to_end(&mut bytes).map_err(|e| cant_read(e, unreadable))?;
        match bytes.len() as u64 > most {
            true => Err(Refusal::Unreadable(format!("{name} is too large"))),
            false => Ok(bytes),
        }
    };
    let manifest = small(MANIFEST, MOST_DOCUMENT)?;
    check_signed(PLUGIN_PURPOSE, &manifest, &small(SIGNATURE, MOST_SIGNATURE)?, &small(SIGNERS, MOST_SIGNERS)?, trust)?;
    let manifest = Manifest::read(&manifest)?;
    manifest.is_for(id, version, platform)?;
    Ok(manifest)
}

/// Checks `version` of the plugin `id`, unpacked in `folder`, against its signed manifest: every file the
/// manifest lists is there, a plain file reached through plain folders, with its size and its hash, and
/// each file and folder with the mode it was unpacked with. Anything else in the plugin's root is passed over, for systemd leaves empty files and
/// folders there, to mount what the plugin sees of the router on.
pub fn verify_folder(folder: &Path, id: &PluginId, version: &Version, trust: &Trust) -> Result<Manifest, Refusal> {
    verify_folder_for(folder, id, version, Platform::here(), trust)
}

fn verify_folder_for(
    folder: &Path,
    id: &PluginId,
    version: &Version,
    platform: Platform,
    trust: &Trust,
) -> Result<Manifest, Refusal> {
    let manifest = manifest_for(folder, id, version, platform, trust)?;
    let root = folder.join(ROOT);
    for file in &manifest.files {
        let path = root.join(&file.path);
        let damaged = |why: String| Refusal::Damaged(format!("{}: {why}", file.path));
        for above in [root.clone()].into_iter().chain(folders_between(&root, &path)) {
            let metadata = fs::symlink_metadata(&above).map_err(|e| cant_read(e, damaged))?;
            if !metadata.is_dir() || !has_mode(&metadata, EVERYONES) {
                return Err(damaged(format!("{} is no folder, or its mode was changed", above.display())));
            }
        }
        let mut opened = plain_file(&path, damaged)?;
        let metadata = opened.metadata().map_err(|e| cant_read(e, damaged))?;
        if metadata.len() != file.size {
            return Err(damaged(format!("it has {} bytes, not {}", metadata.len(), file.size)));
        }
        if !has_mode(&metadata, file_mode(file.program)) {
            return Err(damaged("its mode was changed".into()));
        }
        let (_, sha256) = hash(&mut opened).map_err(|e| cant_read(e, damaged))?;
        if sha256 != file.sha256 {
            return Err(damaged("it has another SHA-256".into()));
        }
    }
    Ok(manifest)
}

/// Opens `path`, when it is a file itself and no link to one; `bad` when it isn't.
fn plain_file(path: &Path, bad: impl Fn(String) -> Refusal) -> Result<fs::File, Refusal> {
    if !fs::symlink_metadata(path).map_err(|e| cant_read(e, &bad))?.is_file() {
        return Err(bad("it isn't a plain file".into()));
    }
    fs::File::open(path).map_err(|e| cant_read(e, &bad))
}

#[cfg(test)]
mod tests {
    use wrenway_upgrade_file::{new_key, public_key, signers};

    use super::*;
    use crate::{INDEX_PURPOSE, PROGRAM, manifest::tests::source, sign};

    const VERSION: &str = "1.2.0";

    fn version() -> Version {
        VERSION.parse().unwrap()
    }

    /// These tests' plugin is for one platform, whichever they run on: they ask for that one.
    fn open<R: Read>(from: R, trust: &Trust) -> Result<Opened<R>, Refusal> {
        open_for(from, &source().id, &version(), Platform::Arm64, trust)
    }

    fn manifest_in(folder: &Path, trust: &Trust) -> Result<Manifest, Refusal> {
        manifest_for(folder, &source().id, &version(), Platform::Arm64, trust)
    }

    fn verify_folder(folder: &Path, trust: &Trust) -> Result<Manifest, Refusal> {
        verify_folder_for(folder, &source().id, &version(), Platform::Arm64, trust)
    }

    fn trust(key: &[u8]) -> Trust {
        Trust { signers: None, keys: vec![public_key(key).unwrap()] }
    }

    /// The files of the plugin in these tests.
    const FILES: [(&str, &[u8]); 3] = [("lib/deep/empty", b""), ("lib/words.txt", b"hello\n"), (PROGRAM, b"a program")];

    /// A plugin's folder as its build leaves it.
    fn built() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, bytes) in FILES {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
        }
        set_mode(&dir.path().join(PROGRAM), 0o700).unwrap();
        dir
    }

    fn packed(key: &[u8]) -> (Packed, Vec<u8>) {
        let mut file = Vec::new();
        let packed =
            pack(&source(), &version(), Platform::Arm64, built().path(), key, b"", HARDEST, &mut file).unwrap();
        (packed, file)
    }

    /// A plugin file that is mostly one more file of its plugin's, which doesn't compress: half of it
    /// ends long after the signature.
    fn packed_with_noise(key: &[u8]) -> (Packed, Vec<u8>) {
        let build = built();
        let noise: Vec<u8> =
            (0..20_000u32).flat_map(|i| hash(&mut &i.to_le_bytes()[..]).unwrap().1.into_bytes()).collect();
        fs::write(build.path().join("noise"), &noise).unwrap();
        let mut file = Vec::new();
        let packed = pack(&source(), &version(), Platform::Arm64, build.path(), key, b"", HARDEST, &mut file).unwrap();
        (packed, file)
    }

    /// A plugin file unpacked, and the folder it is in.
    fn unpacked(key: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(VERSION);
        open(&packed(key).1[..], &trust(key)).ok().unwrap().unpack_into(&folder).unwrap();
        (dir, folder)
    }

    /// An archive, compressed, of `members`.
    fn archive(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = Writer::new(Vec::new());
        for (name, bytes) in members {
            writer.member(name, bytes.len() as u64, &mut &bytes[..]).unwrap();
        }
        zstd::stream::encode_all(&writer.finish().unwrap()[..], 3).unwrap()
    }

    /// A manifest of [`FILES`], changed by `change`.
    fn manifest(change: impl FnOnce(&mut Manifest)) -> Manifest {
        let files = FILES.map(|(path, bytes)| {
            let (size, sha256) = hash(&mut &bytes[..]).unwrap();
            File { path: path.into(), size, sha256, program: path == PROGRAM }
        });
        let mut manifest = source().manifest(&version(), Platform::Arm64, files.into());
        change(&mut manifest);
        manifest
    }

    /// What comes of a plugin file that holds `members` behind `manifest`, properly signed; and
    /// that nothing of it is left.
    fn refused(manifest: &Manifest, members: &[(&str, &[u8])]) -> Refusal {
        let key = new_key();
        let bytes = manifest.to_bytes();
        let signature = sign(PLUGIN_PURPOSE, &bytes, &key).unwrap();
        let first = [(MANIFEST, &bytes[..]), (SIGNATURE, &signature), (SIGNERS, b"")];
        let file = archive(&[&first, members].concat());
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(VERSION);
        let refusal = open(&file[..], &trust(&key)).and_then(|opened| opened.unpack_into(&folder)).unwrap_err();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0, "nothing is left of it");
        refusal
    }

    fn assert_damaged(refusal: Refusal, says: &str) {
        assert!(matches!(&refusal, Refusal::Damaged(why) if why.contains(says)), "{refusal:?}");
    }

    #[test]
    fn a_folder_packed_and_unpacked_is_the_same_folder_beside_what_was_signed() {
        let key = new_key();
        let (packed, file) = packed(&key);
        assert_eq!(packed.size, file.len() as u64);
        assert_eq!(packed.sha256, hash(&mut &file[..]).unwrap().1);
        assert_eq!(packed.manifest, manifest(|_| ()), "the files in the order of their paths");
        let listed = packed.listed();
        assert_eq!((listed.file.as_str(), listed.unpacked), ("example-1.2.0-arm64.wrenway-plugin", 15));

        let (_dir, folder) = unpacked(&key);
        for (path, bytes) in FILES {
            assert_eq!(fs::read(folder.join(ROOT).join(path)).unwrap(), bytes, "{path}");
        }
        assert_eq!(fs::read(folder.join(MANIFEST)).unwrap(), packed.manifest.to_bytes());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 4, "the manifest, its signature, the signers and the root");
        assert_eq!(manifest_in(&folder, &trust(&key)), Ok(packed.manifest.clone()));
        assert_eq!(verify_folder(&folder, &trust(&key)), Ok(packed.manifest));
    }

    #[cfg(unix)]
    #[test]
    fn everyone_may_read_what_is_unpacked_and_run_only_the_programs() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, folder) = unpacked(&new_key());
        let mode = |path: &str| fs::metadata(folder.join(path)).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode("root/plugin"), 0o755, "though its build left it for its own user alone");
        assert_eq!(mode("root/lib/words.txt"), 0o644);
        assert_eq!([mode(""), mode("root"), mode("root/lib"), mode("root/lib/deep")], [0o755; 4]);
    }

    #[test]
    fn a_plugin_file_is_signed_by_a_key_the_router_takes_or_one_a_newer_signers_file_names() {
        let (key, file) = (new_key(), &packed(&new_key()).1);
        assert_eq!(open(&file[..], &trust(&key)).err(), Some(Refusal::NotSigned));

        let (root, first, second) = (new_key(), new_key(), new_key());
        let own = signers::first("2027-01-10", &public_key(&root).unwrap(), &public_key(&first).unwrap());
        let row = format!("| 2027-03-01 | signer | `ed25519:{}` |\n", public_key(&second).unwrap());
        let newer = own.replacen(signers::TABLE, &format!("{}{row}", signers::TABLE), 1);
        let newer = signers::sign(&newer, &root).unwrap();
        let own = wrenway_upgrade_file::Signers::parse(signers::sign(&own, &root).unwrap().as_bytes()).unwrap();
        let trust = Trust { signers: Some(own), keys: vec![] };
        let mut file = Vec::new();
        pack(&source(), &version(), Platform::Arm64, built().path(), &second, newer.as_bytes(), HARDEST, &mut file)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(VERSION);
        open(&file[..], &trust).ok().unwrap().unpack_into(&folder).unwrap();
        assert!(verify_folder(&folder, &trust).is_ok(), "the folder keeps the signers file it came with");
    }

    #[test]
    fn a_file_or_a_folder_of_anything_but_what_was_asked_for_is_refused() {
        let key = new_key();
        let trust = trust(&key);
        let (_, file) = packed(&key);
        let (_dir, folder) = unpacked(&key);
        for (id, version, platform) in [
            ("another", "1.2.0", Platform::Arm64),
            ("example", "1.2.1", Platform::Arm64),
            ("example", "1.2.0", Platform::X86_64),
        ] {
            let (id, version) = (id.parse().unwrap(), version.parse().unwrap());
            let refusals = [
                open_for(&file[..], &id, &version, platform, &trust).err(),
                manifest_for(&folder, &id, &version, platform, &trust).err(),
                verify_folder_for(&folder, &id, &version, platform, &trust).err(),
            ];
            for refusal in refusals {
                let expected = matches!(refusal, Some(Refusal::AnotherPlugin(_) | Refusal::AnotherPlatform));
                assert!(expected, "{id} {version} {platform}: {refusal:?}");
            }
        }
    }

    #[test]
    fn what_is_packed_for_this_platform_opens_and_verifies_here() {
        if Platform::here() == Platform::Other {
            return;
        }
        let (key, id) = (new_key(), source().id);
        let mut file = Vec::new();
        pack(&source(), &version(), Platform::here(), built().path(), &key, b"", HARDEST, &mut file).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(VERSION);
        let opened = super::open(&file[..], &id, &version(), &trust(&key)).ok().unwrap();
        opened.unpack_into(&folder).unwrap();
        assert!(super::manifest_in(&folder, &id, &version(), &trust(&key)).is_ok());
        assert!(super::verify_folder(&folder, &id, &version(), &trust(&key)).is_ok());
    }

    #[test]
    fn a_signature_of_anything_else_is_none_of_a_plugins() {
        let key = new_key();
        let bytes = manifest(|_| ()).to_bytes();
        for purpose in [&b""[..], INDEX_PURPOSE, signers::PURPOSE] {
            let signature = sign(purpose, &bytes, &key).unwrap();
            let file = archive(&[(MANIFEST, &bytes), (SIGNATURE, &signature), (SIGNERS, b"")]);
            assert_eq!(open(&file[..], &trust(&key)).err(), Some(Refusal::NotSigned));
        }
    }

    #[test]
    fn a_manifest_changed_after_it_was_signed_is_refused() {
        let key = new_key();
        let signature = sign(PLUGIN_PURPOSE, &manifest(|_| ()).to_bytes(), &key).unwrap();
        let changed = manifest(|m| m.version = "9.9.9".parse().unwrap()).to_bytes();
        let file = archive(&[(MANIFEST, &changed), (SIGNATURE, &signature), (SIGNERS, b"")]);
        assert_eq!(open(&file[..], &trust(&key)).err(), Some(Refusal::NotSigned));
    }

    #[test]
    fn anything_but_a_plugin_file_is_unreadable() {
        let key = new_key();
        let trust = trust(&key);
        let (_, whole) = packed(&key);
        let tar = zstd::stream::decode_all(&whole[..]).unwrap();
        for (what, file) in [
            ("nothing", vec![]),
            ("something else", b"not a plugin file".to_vec()),
            ("an uncompressed one", tar),
            ("one cut short before its signature", whole[..40].to_vec()),
            ("an empty archive", archive(&[])),
            ("one that starts with something else", archive(&[("plugin", b"x")])),
        ] {
            assert!(matches!(open(&file[..], &trust).err(), Some(Refusal::Unreadable(_))), "{what}");
        }
    }

    #[test]
    fn little_is_read_or_set_aside_before_the_signature() {
        let trust = trust(&new_key());
        // A manifest that says it is large, then goes on for ever once unpacked.
        let mut large = Writer::new(Vec::new());
        large.member(MANIFEST, MOST_DOCUMENT + 1, &mut io::repeat(b' ')).unwrap();
        let file = zstd::stream::encode_all(&large.finish().unwrap()[..], 3).unwrap();
        assert!(matches!(open(&file[..], &trust).err(), Some(Refusal::Unreadable(_))));

        // One that needs a window of 128 MiB.
        let mut encoder = Encoder::new(Vec::new(), 3).unwrap();
        encoder.window_log(27).unwrap();
        encoder.write_all(&vec![0; 64 * 1024]).unwrap();
        let wide = encoder.finish().unwrap();
        assert!(zstd::stream::decode_all(&wide[..]).is_ok());
        assert!(matches!(open(&wide[..], &trust).err(), Some(Refusal::Unreadable(why)) if why.contains("memory")));
    }

    #[test]
    fn a_signed_manifest_of_another_format_or_that_breaks_the_rules_is_refused() {
        assert_eq!(refused(&manifest(|m| m.format = 2), &FILES), Refusal::AnotherFormat(2));
        let climbing = manifest(|m| m.files[0].path = "../../../etc/passwd".into());
        assert!(matches!(refused(&climbing, &FILES), Refusal::Invalid(why) if why.contains("no path")));
        let absolute = manifest(|m| m.files[0].path = "/etc/passwd".into());
        assert!(matches!(refused(&absolute, &FILES), Refusal::Invalid(why) if why.contains("no path")));
        let mounted = manifest(|m| m.files[0].path = "etc/resolv.conf".into());
        assert!(matches!(refused(&mounted, &FILES), Refusal::Invalid(why) if why.contains("systemd makes")));
    }

    #[test]
    fn the_archive_must_hold_the_manifests_files_in_its_order_and_nothing_else() {
        let [empty, words, program] = FILES;
        let manifest = manifest(|_| ());
        assert_damaged(refused(&manifest, &[]), "lib/deep/empty isn't next");
        assert_damaged(refused(&manifest, &[empty, words]), "plugin isn't next");
        assert_damaged(refused(&manifest, &[words, empty, program]), "isn't next");
        assert_damaged(refused(&manifest, &[empty, empty, words, program]), "isn't next");
        assert_damaged(refused(&manifest, &[empty, ("../../evil", b"hello\n"), program]), "isn't next");
        assert_damaged(refused(&manifest, &[empty, words, program, ("evil", b"x")]), "more than the manifest");
        assert_damaged(refused(&manifest, &[empty, words, program, program]), "more than the manifest");
    }

    #[test]
    fn a_file_of_another_size_or_another_content_is_refused() {
        let [empty, _, program] = FILES;
        let manifest = manifest(|_| ());
        assert_damaged(refused(&manifest, &[empty, ("lib/words.txt", b"hello!!\n"), program]), "isn't next");
        assert_damaged(refused(&manifest, &[empty, ("lib/words.txt", b"hellO\n"), program]), "SHA-256");
    }

    #[test]
    fn a_link_in_the_archive_is_refused() {
        let key = new_key();
        let bytes = manifest(|_| ()).to_bytes();
        let signature = sign(PLUGIN_PURPOSE, &bytes, &key).unwrap();
        let mut writer = Writer::new(Vec::new());
        for (name, bytes) in [(MANIFEST, &bytes[..]), (SIGNATURE, &signature), (SIGNERS, b"")].iter().chain(&FILES) {
            writer.member(name, bytes.len() as u64, &mut &bytes[..]).unwrap();
        }
        let mut tar = writer.finish().unwrap();
        // The first file's header, turned into a symbolic link's: its type, and the checksum with it.
        let at = tar.windows(FILES[0].0.len()).rposition(|w| w == FILES[0].0.as_bytes()).unwrap();
        let header = &mut tar[at..at + 512];
        header[156] = b'2';
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let file = zstd::stream::encode_all(&tar[..], 3).unwrap();

        let dir = tempfile::tempdir().unwrap();
        let opened = open(&file[..], &trust(&key)).ok().unwrap();
        assert_damaged(opened.unpack_into(&dir.path().join(VERSION)).unwrap_err(), "regular file");
    }

    #[test]
    fn a_file_cut_short_after_its_signature_is_damaged() {
        let key = new_key();
        let (_, mut file) = packed_with_noise(&key);
        file.truncate(file.len() / 2);
        let dir = tempfile::tempdir().unwrap();
        let opened = open(&file[..], &trust(&key)).ok().unwrap();
        assert!(matches!(opened.unpack_into(&dir.path().join(VERSION)), Err(Refusal::Damaged(_))));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// A reader whose disk fails once `left` bytes were read.
    struct Failing<'a> {
        left: &'a [u8],
    }

    impl Read for Failing<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.left.read(buf)? {
                0 => Err(io::Error::from_raw_os_error(5)),
                read => Ok(read),
            }
        }
    }

    #[test]
    fn a_disk_that_fails_is_no_fault_of_the_files() {
        let key = new_key();
        let (_, file) = packed_with_noise(&key);
        for left in [&[][..], &file[..40]] {
            let refusal = open(Failing { left }, &trust(&key)).err();
            assert!(matches!(refusal, Some(Refusal::Failed(_))), "{refusal:?}");
        }
        let dir = tempfile::tempdir().unwrap();
        let opened = open(Failing { left: &file[..file.len() / 2] }, &trust(&key)).ok().unwrap();
        let refusal = opened.unpack_into(&dir.path().join(VERSION));
        assert!(matches!(refusal, Err(Refusal::Failed(_))), "{refusal:?}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        // An unpacked file that can't be read, against one that isn't there.
        let refusal = |code| cant_read(io::Error::from_raw_os_error(code), Refusal::Damaged);
        assert!(matches!(refusal(13), Refusal::Failed(_)));
        assert!(matches!(refusal(2), Refusal::Damaged(_)));
    }

    #[test]
    fn a_folder_that_is_there_is_never_unpacked_over_nor_removed() {
        let key = new_key();
        let (_dir, folder) = unpacked(&key);
        let again = open(&packed(&key).1[..], &trust(&key)).ok().unwrap().unpack_into(&folder);
        assert!(matches!(again, Err(Refusal::Failed(_))), "{again:?}");
        assert!(verify_folder(&folder, &trust(&key)).is_ok());
    }

    #[test]
    fn what_systemd_leaves_in_an_unpacked_plugin_is_passed_over() {
        let key = new_key();
        let (_dir, folder) = unpacked(&key);
        for made in ["dev", "etc/ssl/certs", "proc", "run", "tmp", "var"] {
            fs::create_dir_all(folder.join(ROOT).join(made)).unwrap();
        }
        fs::write(folder.join("root/etc/resolv.conf"), "").unwrap();
        assert!(verify_folder(&folder, &trust(&key)).is_ok());
    }

    #[test]
    fn an_unpacked_file_that_was_changed_is_damaged() {
        let key = new_key();
        let damaged = |change: &dyn Fn(&Path)| {
            let (_dir, folder) = unpacked(&key);
            change(&folder.join(ROOT));
            let refusal = verify_folder(&folder, &trust(&key)).unwrap_err();
            assert!(matches!(refusal, Refusal::Damaged(_)), "{refusal:?}");
        };
        damaged(&|root| fs::write(root.join("lib/words.txt"), "hellO\n").unwrap());
        damaged(&|root| fs::write(root.join("lib/words.txt"), "hello\nand more\n").unwrap());
        damaged(&|root| fs::remove_file(root.join(PROGRAM)).unwrap());
        damaged(&|root| fs::remove_dir_all(root).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            // The plugin's own user couldn't run some of these, and could write others.
            for mode in [0o644, 0o700, 0o500, 0o777, 0o4755] {
                damaged(&|root| set_mode(&root.join(PROGRAM), mode).unwrap());
            }
            damaged(&|root| set_mode(&root.join("lib/words.txt"), 0o600).unwrap());
            damaged(&|root| set_mode(&root.join("lib"), 0o700).unwrap());
            damaged(&|root| set_mode(root, 0o700).unwrap());
            damaged(&|root| {
                // The same bytes, elsewhere: a link could lead anywhere the next time.
                let elsewhere = root.join("../elsewhere");
                fs::rename(root.join("lib/words.txt"), &elsewhere).unwrap();
                symlink(&elsewhere, root.join("lib/words.txt")).unwrap();
            });
            damaged(&|root| {
                fs::rename(root.join("lib"), root.join("../lib")).unwrap();
                symlink("../lib", root.join("lib")).unwrap();
            });
        }
    }

    #[test]
    fn an_unpacked_manifest_that_was_changed_or_is_gone_vouches_for_nothing() {
        let key = new_key();
        let (_dir, folder) = unpacked(&key);
        assert_eq!(verify_folder(&folder, &trust(&new_key())), Err(Refusal::NotSigned), "a key no longer taken");
        let other = manifest(|m| m.files[1].program = true).to_bytes();
        fs::write(folder.join(MANIFEST), other).unwrap();
        assert_eq!(verify_folder(&folder, &trust(&key)), Err(Refusal::NotSigned));
        fs::write(folder.join(MANIFEST), vec![b' '; MOST_DOCUMENT as usize + 1]).unwrap();
        assert!(matches!(manifest_in(&folder, &trust(&key)), Err(Refusal::Unreadable(_))));
        fs::remove_file(folder.join(MANIFEST)).unwrap();
        assert!(matches!(verify_folder(&folder, &trust(&key)), Err(Refusal::Unreadable(_))));
    }

    #[test]
    fn a_manifest_or_a_signers_file_larger_than_a_router_reads_isnt_packed() {
        let key = new_key();
        let packed = |source: &Source, signers: &[u8]| {
            pack(source, &version(), Platform::Arm64, built().path(), &key, signers, HARDEST, io::sink())
        };
        let mut wordy = source();
        wordy.settings = (0..10_000)
            .map(|n| crate::Setting {
                name: format!("setting-{n}"),
                label: "Greeting".into(),
                kind: crate::Kind::Text,
                default: "Hello".into(),
            })
            .collect();
        assert!(packed(&wordy, b"").unwrap_err().to_string().contains("manifest.json is too large"));
        let signers = vec![b' '; MOST_SIGNERS as usize + 1];
        assert!(packed(&source(), &signers).unwrap_err().to_string().contains("signers.md is too large"));
        assert!(packed(&source(), &signers[1..]).is_ok());
    }

    #[test]
    fn a_folder_that_breaks_the_rules_isnt_packed() {
        let key = new_key();
        let refused = |change: &dyn Fn(&Path)| {
            let build = built();
            change(build.path());
            pack(&source(), &version(), Platform::Arm64, build.path(), &key, b"", HARDEST, io::sink())
                .unwrap_err()
                .to_string()
        };
        assert!(refused(&|dir| fs::remove_file(dir.join(PROGRAM)).unwrap()).contains("no program"));
        assert!(refused(&|dir| fs::write(dir.join(".hidden"), "").unwrap()).contains("no path"));
        assert!(
            refused(&|dir| {
                fs::create_dir(dir.join("etc")).unwrap();
                fs::write(dir.join("etc/a"), "").unwrap();
            })
            .contains("systemd makes")
        );
        #[cfg(unix)]
        assert!(
            refused(&|dir| std::os::unix::fs::symlink(PROGRAM, dir.join("link")).unwrap()).contains("neither a file")
        );
    }
}
