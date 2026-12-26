//! The configuration file: the router's whole setup in one file, encrypted with a password, which
//! the owner downloads and a restore brings back (see "The configuration file" in
//! `docs/design/first-boot.md`, and `CONTEXT.md`). Pure: bytes in, bytes out.
//!
//! **What it holds** is the whole store (the state, History, the wizard's place, the sessions and
//! everything observed), and a manifest that says the file's format ([`FORMAT`]), the Wrenway version
//! that made it, and the store's schema version. They are files of a tar, in that order:
//! `manifest.json`, `store.sqlite`. No certificate and no private key: the certificate belongs to the
//! box, and a restore keeps the box's own. A file made before that holds them too, as
//! `certificate.pem` and `private-key.pem`; they are ignored.
//!
//! **How it is encrypted:** the tar is an age file (<https://age-encryption.org/v1>), with the
//! password as its passphrase, which age stretches with scrypt ([`work_factor`]). age is a
//! documented format with a well-known Rust implementation, so the owner can open the file with the
//! `age` command too (`age -d FILE | tar x`), and its MAC refuses a file changed by a single byte.
//!
//! **Reading it back** ([`import`]) refuses a wrong password, anything that isn't a whole
//! configuration file, and a file made by a newer Wrenway (a newer format, or a store with a schema
//! this core doesn't know). A store with an older schema is taken: its migrations bring it up to date
//! when the core opens it, as after an update.

use std::io::{Read, Write};

use age::secrecy::SecretString;
use serde::{Deserialize, Serialize};

use crate::store::SCHEMA_VERSION;

/// The format of the files this core makes. A file of a newer format is refused; a new format
/// raises it, and reads the older ones still.
pub const FORMAT: u32 = 1;

/// The most work scrypt does for the password, as age writes it: 2^18 rounds, about a second and 256 MiB
/// on a small x86 box, in every file made on a box with that much to spare ([`work_factor`]).
const MOST_WORK: u8 = 18;

/// How hard scrypt works on a box with `memory` bytes: [`MOST_WORK`], or less where that would take more
/// than a third of the memory (2^n rounds take 2^n KiB), but never less than 16 MiB's worth. A file made
/// here has it, and one that asks for more is refused, so no file can make the router work for minutes
/// or run it out of memory.
fn work_factor(memory: Option<u64>) -> u8 {
    let spare = memory.unwrap_or(u64::MAX) / 3;
    (15..=MOST_WORK).rev().find(|n| 1u64 << (n + 10) <= spare).unwrap_or(14)
}

/// The box's memory, in bytes, as the kernel tells it.
pub fn memory() -> Option<u64> {
    let told = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kib: u64 = told.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.trim().strip_suffix(" kB")?.parse().ok()?;
    Some(kib * 1024)
}

const MANIFEST: &str = "manifest.json";
/// The store's file name, in a configuration file and next to the core's own.
pub const STORE: &str = "store.sqlite";

/// What the manifest of a file says.
#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    /// The file's format.
    format: u32,
    /// The Wrenway version that made it.
    wrenway: String,
    /// The store's schema version: how many migrations it has had.
    schema: usize,
    /// The box it was made on, when its HAL said.
    #[serde(default, rename = "box", skip_serializing_if = "Option::is_none")]
    from: Option<Origin>,
}

/// The box a file was made on, as its HAL named it in its handshake: a restore onto another box warns
/// first, since the ports and the devices may not match. Only the id tells boxes apart; the model
/// and the ports are for the warning's words ([`Origin::another_box`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// The box's id, of the HAL's own: the same on every boot and install, and on no other box.
    pub id: String,
    /// Its model, as its HAL named it from the firmware ("Example Corp Example Box"); empty when its
    /// HAL couldn't tell, or in a file made before models were recorded, whose box named its HAL
    /// instead (`product`, now ignored).
    #[serde(default)]
    pub model: String,
    /// Its Ethernet ports, by the numbers printed on it.
    pub ports: Vec<u32>,
}

impl Origin {
    /// What a restore of a file made on this box says, onto another: "This configuration comes from
    /// another box (Example Box, 2 ports): ports and devices may not match.", with what the file says
    /// of its box.
    pub fn another_box(&self) -> String {
        let model = self.model.trim();
        let ports = match self.ports.len() {
            0 => String::new(),
            1 => "1 port".into(),
            n => format!("{n} ports"),
        };
        let which = match (model.is_empty(), ports.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!(" ({model})"),
            (true, false) => format!(" ({ports})"),
            (false, false) => format!(" ({model}, {ports})"),
        };
        format!("This configuration comes from another box{which}: ports and devices may not match.")
    }
}

/// What a configuration file holds, read back: the store to restore, as a SQLite database image, and
/// the box it was made on.
#[derive(Clone, PartialEq, Eq)]
pub struct Imported {
    pub store: Vec<u8>,
    pub from: Option<Origin>,
}

impl std::fmt::Debug for Imported {
    /// Never the store's password hashes: what a file holds may be logged by mistake.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Imported")
            .field("store", &format_args!("{} bytes", self.store.len()))
            .field("from", &self.from)
            .finish()
    }
}

/// Why a file can't be restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("that isn't the file's password")]
    WrongPassword,
    #[error("it isn't a whole Wrenway configuration file")]
    NotAConfiguration,
    #[error("it was made by a newer version of Wrenway")]
    TooNew,
    #[error("opening it takes more memory than this box has to spare")]
    TooHeavy,
}

/// The configuration file of the store `store` (a SQLite database image), made on the box `from`,
/// encrypted with `password`.
pub fn export(store: &[u8], from: Option<&Origin>, password: &str) -> Vec<u8> {
    export_with_work_factor(store, from, password, work_factor(memory()))
}

/// [`export`] with an explicit scrypt work factor (tests use a lower one so exporting takes
/// milliseconds instead of a second).
pub fn export_with_work_factor(store: &[u8], from: Option<&Origin>, password: &str, work_factor: u8) -> Vec<u8> {
    let manifest = Manifest {
        format: FORMAT,
        wrenway: env!("CARGO_PKG_VERSION").into(),
        schema: schema(store),
        from: from.cloned(),
    };
    let manifest = serde_json::to_vec_pretty(&manifest).expect("a manifest is JSON");
    encrypt_with(&tar(&[(MANIFEST, &manifest), (STORE, store)]), password, work_factor)
}

/// A tar of `files`, by name, in that order.
fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, bytes) in files {
        let mut header = tar::Header::new_ustar();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        // No time: the core reads none from its OS. The file's name says the day, by the HAL's clock.
        header.set_mtime(0);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, name, *bytes).expect("a tar in memory");
    }
    tar.into_inner().expect("a tar in memory")
}

/// `tar`, as an age file with `password` as its passphrase.
#[cfg(test)]
fn encrypt(tar: &[u8], password: &str) -> Vec<u8> {
    encrypt_with(tar, password, work_factor(memory()))
}

fn encrypt_with(tar: &[u8], password: &str, work_factor: u8) -> Vec<u8> {
    let mut recipient = age::scrypt::Recipient::new(SecretString::from(password.to_owned()));
    recipient.set_work_factor(work_factor);
    let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
        .expect("one passphrase is a valid set of recipients");
    let mut file = Vec::new();
    let mut writer = encryptor.wrap_output(&mut file).expect("writing to memory");
    writer.write_all(tar).and_then(|()| writer.finish()).expect("writing to memory");
    file
}

/// The tar in the age file `file`, opened with `password`, unless that takes more than `most_work`.
fn opened(file: &[u8], password: &str, most_work: u8) -> Result<Vec<u8>, Refused> {
    let decryptor = age::Decryptor::new_buffered(file).map_err(|_| Refused::NotAConfiguration)?;
    if !decryptor.is_scrypt() {
        return Err(Refused::NotAConfiguration);
    }
    let mut identity = age::scrypt::Identity::new(SecretString::from(password.to_owned()));
    identity.set_max_work_factor(most_work);
    let mut reader = decryptor.decrypt(std::iter::once(&identity as &dyn age::Identity)).map_err(|e| match e {
        age::DecryptError::DecryptionFailed | age::DecryptError::KeyDecryptionFailed => Refused::WrongPassword,
        // More work than any file this Wrenway makes is no file of its own.
        age::DecryptError::ExcessiveWork { required, .. } if required <= MOST_WORK => Refused::TooHeavy,
        _ => Refused::NotAConfiguration,
    })?;
    let mut tar = Vec::new();
    // The payload's MAC fails here when a byte of it was changed.
    reader.read_to_end(&mut tar).map_err(|_| Refused::NotAConfiguration)?;
    Ok(tar)
}

/// What the configuration file `file` holds, opened with `password`. Anything else in its tar, such
/// as the certificate and key of a file made before files held none, is ignored.
pub fn import(file: &[u8], password: &str) -> Result<Imported, Refused> {
    let tar = opened(file, password, work_factor(memory()))?;

    let mut manifest: Option<Manifest> = None;
    let mut store = None;
    let mut archive = tar::Archive::new(tar.as_slice());
    for entry in archive.entries().map_err(|_| Refused::NotAConfiguration)? {
        let mut entry = entry.map_err(|_| Refused::NotAConfiguration)?;
        let name = entry.path().map_err(|_| Refused::NotAConfiguration)?.to_string_lossy().into_owned();
        // Only what it keeps is read: anything else is skipped unread, so it takes no memory.
        if name != MANIFEST && name != STORE {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(|_| Refused::NotAConfiguration)?;
        match name.as_str() {
            MANIFEST => manifest = Some(serde_json::from_slice(&bytes).map_err(|_| Refused::NotAConfiguration)?),
            _ => store = Some(bytes),
        }
    }
    let manifest = manifest.ok_or(Refused::NotAConfiguration)?;
    if manifest.format > FORMAT {
        return Err(Refused::TooNew);
    }
    let Some(store) = store else {
        return Err(Refused::NotAConfiguration);
    };
    if !store.starts_with(SQLITE_MAGIC) {
        return Err(Refused::NotAConfiguration);
    }
    if schema(&store) > SCHEMA_VERSION {
        return Err(Refused::TooNew);
    }
    Ok(Imported { store, from: manifest.from })
}

/// What every SQLite database file starts with.
const SQLITE_MAGIC: &[u8] = b"SQLite format 3\0";

/// The schema version of a SQLite database image: its `user_version`, which SQLite keeps in its
/// header (four bytes, big-endian, at offset 60), and which counts the migrations it has had.
fn schema(store: &[u8]) -> usize {
    store.get(60..64).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

/// The configuration file's name, for the day it is made: `wrenway-configuration-2030-01-07.age`, or
/// without a day when nobody can tell it (no HAL has said the time since the core started).
pub fn file_name(day: Option<jiff::civil::Date>) -> String {
    match day {
        Some(day) => format!("wrenway-configuration-{day}.age"),
        None => "wrenway-configuration.age".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        store::{SqliteStore, Store},
        web::certificate,
    };

    const PASSWORD: &str = "otter-maple-canyon-ember-417";

    /// A fresh store, as a SQLite database image.
    fn store() -> Vec<u8> {
        SqliteStore::open_in_memory().unwrap().image().unwrap()
    }

    /// The box the files are made on.
    fn box_a() -> Origin {
        Origin { id: "5133a5f1b7e04c9e8d6f2a0c3b4e5d61".into(), model: "Simulated box".into(), ports: vec![1, 2, 3, 4] }
    }

    /// The same store image, but saying it has had `schema` migrations.
    fn with_schema(mut store: Vec<u8>, schema: u32) -> Vec<u8> {
        store[60..64].copy_from_slice(&schema.to_be_bytes());
        store
    }

    /// The files of the tar inside `file`, by name, opened with age alone, as the `age` command opens it.
    fn files_in(file: &[u8]) -> Vec<(String, Vec<u8>)> {
        let identity = age::scrypt::Identity::new(SecretString::from(PASSWORD.to_owned()));
        let tar = age::decrypt(&identity, file).unwrap();
        let mut archive = tar::Archive::new(tar.as_slice());
        let mut entries = vec![];
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let name = entry.path().unwrap().to_string_lossy().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            entries.push((name, bytes));
        }
        entries
    }

    #[test]
    fn a_file_gives_back_the_same_store() {
        let store = store();

        let file = export(&store, Some(&box_a()), PASSWORD);

        assert_eq!(import(&file, PASSWORD), Ok(Imported { store, from: Some(box_a()) }));
    }

    #[test]
    fn scrypt_takes_at_most_a_third_of_the_boxs_memory_and_never_more_than_256_mib() {
        const MIB: u64 = 1024 * 1024;
        let on = |memory: u64| work_factor(Some(memory * MIB));

        assert_eq!((on(8192), on(900), on(768)), (18, 18, 18));
        assert_eq!(on(480), 17, "128 MiB on a box of 512 MB");
        assert_eq!(on(241), 16, "64 MiB on a box of 256 MB");
        assert_eq!(on(16), 14);
        assert_eq!(work_factor(None), 18);
    }

    #[test]
    fn a_file_that_takes_more_memory_than_the_box_has_to_spare_is_too_heavy_for_it() {
        let mut heavy = age::scrypt::Recipient::new(SecretString::from(PASSWORD.to_owned()));
        heavy.set_work_factor(15);
        let file = age::encrypt(&heavy, b"any").unwrap();

        assert_eq!(opened(&file, PASSWORD, 14), Err(Refused::TooHeavy));
        assert_eq!(opened(&file, PASSWORD, 15), Ok(b"any".to_vec()));
    }

    #[test]
    fn a_wrong_password_is_refused() {
        let file = export(&store(), None, PASSWORD);

        assert_eq!(import(&file, "not-the-password"), Err(Refused::WrongPassword));
    }

    #[test]
    fn a_file_with_a_byte_changed_is_refused() {
        let mut file = export(&store(), None, PASSWORD);
        let last = file.len() - 20;
        file[last] ^= 1;

        assert_eq!(import(&file, PASSWORD), Err(Refused::NotAConfiguration));
    }

    #[test]
    fn a_file_that_isnt_one_is_refused() {
        assert_eq!(import(b"SQLite format 3\0 and more", PASSWORD), Err(Refused::NotAConfiguration));
        assert_eq!(import(b"", PASSWORD), Err(Refused::NotAConfiguration));
        let mut cut = export(&store(), None, PASSWORD);
        cut.truncate(cut.len() / 2);
        assert_eq!(import(&cut, PASSWORD), Err(Refused::NotAConfiguration), "a download cut short");
    }

    #[test]
    fn a_store_from_a_newer_wrenway_is_refused_and_an_older_one_taken() {
        let newer = with_schema(store(), SCHEMA_VERSION as u32 + 1);
        let older = with_schema(store(), 3);

        assert_eq!(import(&export(&newer, Some(&box_a()), PASSWORD), PASSWORD), Err(Refused::TooNew));
        assert_eq!(import(&export(&older, None, PASSWORD), PASSWORD).map(|i| i.store), Ok(older));
    }

    #[test]
    fn the_file_opens_with_age_alone_as_the_age_command_opens_it_and_holds_a_tar_with_a_manifest() {
        let store = store();
        let file = export(&store, Some(&box_a()), PASSWORD);

        let entries = files_in(&file);

        let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, [MANIFEST, STORE], "no certificate and no private key: they are the box's");
        let manifest: serde_json::Value = serde_json::from_slice(&entries[0].1).unwrap();
        assert_eq!(
            manifest,
            serde_json::json!({
                "format": 1,
                "wrenway": env!("CARGO_PKG_VERSION"),
                "schema": SCHEMA_VERSION,
                "box": { "id": "5133a5f1b7e04c9e8d6f2a0c3b4e5d61", "model": "Simulated box", "ports": [1, 2, 3, 4] }
            })
        );
        assert_eq!(entries[1].1, store);
    }

    #[test]
    fn a_file_made_when_files_held_the_certificate_restores_its_store_and_ignores_the_certificate_and_key() {
        // A file as a core made it before #130: its tar holds the certificate and its key after the store.
        let dir = tempfile::tempdir().unwrap();
        certificate::Certificate::load_or_create(dir.path()).unwrap();
        let read = |name| std::fs::read(dir.path().join(name)).unwrap();
        let store = store();
        let manifest = serde_json::json!({
            "format": 1,
            "wrenway": "0.1.0",
            "schema": SCHEMA_VERSION,
            "box": { "id": "5133a5f1b7e04c9e8d6f2a0c3b4e5d61", "model": "Simulated box", "ports": [1, 2, 3, 4] }
        });
        let manifest = serde_json::to_vec_pretty(&manifest).unwrap();
        let older = encrypt(
            &tar(&[
                ("manifest.json", &manifest),
                ("store.sqlite", &store),
                ("certificate.pem", &read(certificate::CERTIFICATE_FILE)),
                ("private-key.pem", &read(certificate::PRIVATE_KEY_FILE)),
            ]),
            PASSWORD,
        );
        assert_eq!(files_in(&older).len(), 4, "the fixture holds the certificate and key");

        assert_eq!(import(&older, PASSWORD), Ok(Imported { store, from: Some(box_a()) }));
    }

    #[test]
    fn a_file_from_another_box_says_its_model_and_how_many_ports_it_has() {
        let said = |model: &str, ports: Vec<u32>| Origin { id: "a".into(), model: model.into(), ports }.another_box();
        assert_eq!(
            said("Example Box", vec![1, 2]),
            "This configuration comes from another box (Example Box, 2 ports): ports and devices may not match."
        );
        assert_eq!(
            said("Example Box", vec![1]),
            "This configuration comes from another box (Example Box, 1 port): ports and devices may not match."
        );
        assert_eq!(
            said("", vec![1, 2, 3, 4]),
            "This configuration comes from another box (4 ports): ports and devices may not match."
        );
        assert_eq!(said("", vec![]), "This configuration comes from another box: ports and devices may not match.");
    }

    #[test]
    fn a_box_recorded_before_models_were_reads_with_none() {
        let older = serde_json::json!({ "id": "5133a5f1b7e04c9e8d6f2a0c3b4e5d61", "product": "wrenway-simulator", "ports": [1, 2] });
        let origin: Origin = serde_json::from_value(older).unwrap();
        assert_eq!(origin.model, "");
        assert_eq!(origin.ports, [1, 2]);
    }

    #[test]
    fn its_name_says_the_day() {
        assert_eq!(file_name(Some(jiff::civil::date(2030, 1, 7))), "wrenway-configuration-2030-01-07.age");
    }
}
