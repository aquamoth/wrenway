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
    ROOT, Refusal, SIGNATURE, SIGNERS, Source, Version, check_signed, sign,
};

/// How hard a plugin file is compressed: the hardest whose window [`MOST_WINDOW`] allows.
const LEVEL: i32 = 19;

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
/// [`PROGRAM`](crate::PROGRAM)). Fails for a folder that breaks the format's rules, so that whatever
/// is packed unpacks.
pub fn pack(
    source: &Source,
    version: &Version,
    platform: Platform,
    folder: &Path,
    key: &[u8],
    signers: &[u8],
    to: impl Write,
) -> io::Result<Packed> {
    let mut files = Vec::new();
    list(folder, "", &mut files)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest = source.manifest(version, platform, files);
    manifest.check().map_err(io::Error::other)?;
    let bytes = manifest.to_bytes();
    let signature = sign(PLUGIN_PURPOSE, &bytes, key)?;

    let to = Hashing { to, sha256: Sha256::default(), size: 0 };
    let mut writer = Writer::new(Encoder::new(to, LEVEL)?);
    for (name, bytes) in [(MANIFEST, &bytes[..]), (SIGNATURE, &signature), (SIGNERS, signers)] {
        writer.member(name, bytes.len() as u64, &mut &bytes[..])?;
    }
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
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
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

/// A plugin file opened: its manifest, signed by a key the router takes and by the format's rules.
/// Nothing of the plugin's files is read yet.
pub struct Opened<R: Read> {
    manifest: Manifest,
    /// The manifest, its signature and the signers file, as the file holds them.
    signed: [(&'static str, Vec<u8>); 3],
    archive: Reader<Decoder<'static, BufReader<R>>>,
}

/// Opens a plugin file read from `from`, checking its manifest's signature with the keys `trust` gives
/// for the signers file it carries. Whether it is the plugin that was asked for is the caller's to
/// check ([`Manifest::is_for`]).
pub fn open<R: Read>(from: R, trust: &Trust) -> Result<Opened<R>, Refusal> {
    let unreadable = |e: io::Error| Refusal::Unreadable(e.to_string());
    let mut unpacked = Decoder::new(from).map_err(unreadable)?;
    unpacked.window_log_max(MOST_WINDOW).map_err(unreadable)?;
    let mut archive = Reader::new(unpacked);
    let manifest = archive.small(MANIFEST, MOST_DOCUMENT).map_err(unreadable)?;
    let signature = archive.small(SIGNATURE, MOST_SIGNATURE).map_err(unreadable)?;
    let signers = archive.small(SIGNERS, MOST_SIGNERS).map_err(unreadable)?;
    check_signed(PLUGIN_PURPOSE, &manifest, &signature, &signers, trust)?;
    Ok(Opened {
        manifest: Manifest::read(&manifest)?,
        signed: [(MANIFEST, manifest), (SIGNATURE, signature), (SIGNERS, signers)],
        archive,
    })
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
        let damaged = |e: io::Error| Refusal::Damaged(e.to_string());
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
        let read = from.read(&mut buffer).map_err(|e| Refusal::Damaged(e.to_string()))?;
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

/// A new folder everyone may enter: a plugin runs as a user of its own.
fn make_folder(path: &Path) -> Result<(), Refusal> {
    fs::create_dir(path).and_then(|()| set_mode(path, 0o755)).map_err(cant_write)
}

/// A new file everyone may read, and run if it is a program, whatever this process' umask is.
fn new_file(path: &Path, program: bool) -> Result<fs::File, Refusal> {
    let file = fs::File::options().write(true).create_new(true).open(path).map_err(cant_write)?;
    set_mode(path, if program { 0o755 } else { 0o644 }).map_err(cant_write)?;
    Ok(file)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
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

/// The manifest of the version unpacked in `folder`, its signature checked again. Whether the files
/// are as it says is [`verify_folder`]'s to tell.
pub fn manifest_in(folder: &Path, trust: &Trust) -> Result<Manifest, Refusal> {
    let small = |name: &str, most: u64| {
        let mut bytes = Vec::new();
        plain_file(&folder.join(name))?
            .take(most + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| Refusal::Unreadable(format!("{name}: {e}")))?;
        match bytes.len() as u64 > most {
            true => Err(Refusal::Unreadable(format!("{name} is too large"))),
            false => Ok(bytes),
        }
    };
    let manifest = small(MANIFEST, MOST_DOCUMENT)?;
    check_signed(PLUGIN_PURPOSE, &manifest, &small(SIGNATURE, MOST_SIGNATURE)?, &small(SIGNERS, MOST_SIGNERS)?, trust)?;
    Manifest::read(&manifest)
}

/// Checks the version unpacked in `folder` against its signed manifest: every file the manifest lists
/// is there, a plain file reached through plain folders, with the size, the hash and the mode it was
/// unpacked with. Anything else in the plugin's root is passed over, for systemd leaves empty files and
/// folders there, to mount what the plugin sees of the router on.
pub fn verify_folder(folder: &Path, trust: &Trust) -> Result<Manifest, Refusal> {
    let manifest = manifest_in(folder, trust)?;
    let root = folder.join(ROOT);
    for file in &manifest.files {
        let path = root.join(&file.path);
        let damaged = |why: String| Refusal::Damaged(format!("{}: {why}", file.path));
        for above in [root.clone()].into_iter().chain(folders_between(&root, &path)) {
            if !fs::symlink_metadata(&above).is_ok_and(|m| m.is_dir()) {
                return Err(damaged(format!("{} is no folder", above.display())));
            }
        }
        let mut opened = plain_file(&path).map_err(|e| damaged(e.to_string()))?;
        let metadata = opened.metadata().map_err(|e| damaged(e.to_string()))?;
        if metadata.len() != file.size {
            return Err(damaged(format!("it has {} bytes, not {}", metadata.len(), file.size)));
        }
        #[cfg(unix)]
        if is_program(&file.path, &metadata) != file.program {
            return Err(damaged("its mode was changed".into()));
        }
        let (_, sha256) = hash(&mut opened).map_err(|e| damaged(e.to_string()))?;
        if sha256 != file.sha256 {
            return Err(damaged("it has another SHA-256".into()));
        }
    }
    Ok(manifest)
}

/// Opens `path`, when it is a file itself and no link to one.
fn plain_file(path: &Path) -> Result<fs::File, Refusal> {
    let unreadable = |why: String| Refusal::Unreadable(format!("{}: {why}", path.display()));
    if !fs::symlink_metadata(path).map_err(|e| unreadable(e.to_string()))?.is_file() {
        return Err(unreadable("it isn't a plain file".into()));
    }
    fs::File::open(path).map_err(|e| unreadable(e.to_string()))
}

#[cfg(test)]
mod tests {
    use wrenway_upgrade_file::{new_key, public_key, signers};

    use super::*;
    use crate::{INDEX_PURPOSE, PROGRAM, manifest::tests::source};

    const VERSION: &str = "1.2.0";

    fn version() -> Version {
        VERSION.parse().unwrap()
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
        let packed = pack(&source(), &version(), Platform::Arm64, built().path(), key, b"", &mut file).unwrap();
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
        pack(&source(), &version(), Platform::Arm64, built().path(), &second, newer.as_bytes(), &mut file).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(VERSION);
        open(&file[..], &trust).ok().unwrap().unpack_into(&folder).unwrap();
        assert!(verify_folder(&folder, &trust).is_ok(), "the folder keeps the signers file it came with");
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
        // Half of it: what doesn't compress is mostly the program's bytes.
        let key = new_key();
        let build = built();
        let noise: Vec<u8> =
            (0..20_000u32).flat_map(|i| hash(&mut &i.to_le_bytes()[..]).unwrap().1.into_bytes()).collect();
        fs::write(build.path().join("noise"), &noise).unwrap();
        let mut file = Vec::new();
        pack(&source(), &version(), Platform::Arm64, build.path(), &key, b"", &mut file).unwrap();
        file.truncate(file.len() / 2);
        let dir = tempfile::tempdir().unwrap();
        let opened = open(&file[..], &trust(&key)).ok().unwrap();
        assert!(matches!(opened.unpack_into(&dir.path().join(VERSION)), Err(Refusal::Damaged(_))));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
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
            damaged(&|root| set_mode(&root.join(PROGRAM), 0o644).unwrap());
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
    fn a_folder_that_breaks_the_rules_isnt_packed() {
        let key = new_key();
        let refused = |change: &dyn Fn(&Path)| {
            let build = built();
            change(build.path());
            pack(&source(), &version(), Platform::Arm64, build.path(), &key, b"", io::sink()).unwrap_err().to_string()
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
