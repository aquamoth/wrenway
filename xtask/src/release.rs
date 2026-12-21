//! `cargo xtask release keys <folder>`: makes the release keys, once, for the maintainer
//! (`docs/development/release.md`).
//!
//! - **Two keys**, each Ed25519: the offline **root**, which signs the signers file and nothing
//!   else, and the first **release key**, which official upgrade files are signed with. Each is
//!   written into `<folder>`, outside the repository, as PKCS#8 encrypted with its own password
//!   (PBES2: scrypt and AES-256-CBC, with OpenSSL's own scrypt cost, which stays inside its memory
//!   limit), PEM, as OpenSSL reads it: `root.pem` and `release-1.pem`
//!   (`openssl pkey -in root.pem -noout`).
//! - **The signers file**, `release/signers.md`: the root and the release key, signed by the root
//!   (`crates/upgrade-file/src/signers.rs`). Every image and upgrade file carries it from then on.
//!
//! The passwords are asked for twice each, or read from `WRENWAY_ROOT_PASSWORD` and
//! `WRENWAY_RELEASE_PASSWORD`. Nothing is overwritten: an existing key or signers file stops it.
//!
//! `cargo xtask release check` opens the release key CI holds (`WRENWAY_RELEASE_KEY`, the
//! encrypted PEM, and `WRENWAY_RELEASE_PASSWORD`) and checks the signers file names it, signing
//! nothing: what a pull request's CI may run.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

use pkcs8::{EncryptedPrivateKeyInfoRef, LineEnding, PrivateKeyInfoRef, pkcs5};
use wrenway_upgrade_file::{self as upgrade, signers};

use crate::upgrade_file;

/// The shortest password a key takes.
const SHORTEST: usize = 12;

const USAGE: &str = "usage: cargo xtask release keys <folder outside the repository>\n       cargo xtask release check";

pub fn run(args: &[String]) -> ExitCode {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["keys", folder] => today().and_then(|date| keys(Path::new(folder), repository, &date, &password)),
        ["check"] => release_key().and_then(|key| {
            let signers = upgrade_file::signers(repository)?;
            upgrade_file::release_key_is_a_signer(&key, signers.as_deref())?;
            println!("xtask: release check: the release key ed25519:{} signs", upgrade::public_key(&key)?);
            Ok(())
        }),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: release {}: {e}", args[0]);
            ExitCode::FAILURE
        }
    }
}

/// Makes the root and the first release key in `folder`, and the repository's signers file, dated
/// `date`, asking `password` for each key's password (`"root"`, `"release"`).
fn keys(
    folder: &Path,
    repository: &Path,
    date: &str,
    password: &dyn Fn(&str) -> Result<String, String>,
) -> Result<(), String> {
    let signers_file = repository.join(upgrade_file::SIGNERS);
    if signers_file.exists() {
        return Err(format!("{} exists: the release keys are made", signers_file.display()));
    }
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let folder = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
    let inside = repository.canonicalize().map_err(|e| format!("{}: {e}", repository.display()))?;
    if folder.starts_with(&inside) {
        return Err(format!("{} is inside the repository: keep the keys outside it", folder.display()));
    }
    let (root_file, release_file) = (folder.join("root.pem"), folder.join("release-1.pem"));
    for file in [&root_file, &release_file] {
        if file.exists() {
            return Err(format!("{} exists", file.display()));
        }
    }
    let (root_password, release_password) = (password("root")?, password("release")?);

    let (root, release) = (upgrade::new_key(), upgrade::new_key());
    write_key(&root_file, &root, &root_password)?;
    write_key(&release_file, &release, &release_password)?;
    for (file, key, password) in [(&root_file, &root, &root_password), (&release_file, &release, &release_password)] {
        if upgrade::public_key(&read_key(file, password)?)? != upgrade::public_key(key)? {
            return Err(format!("{} doesn't read back as the key written", file.display()));
        }
    }

    let (root_public, release_public) = (upgrade::public_key(&root)?, upgrade::public_key(&release)?);
    let file = signers::sign(&signers::first(date, &root_public, &release_public), &root)?;
    upgrade::Signers::parse(file.as_bytes()).map_err(|e| format!("the signers file made {e}"))?;
    fs::create_dir_all(signers_file.parent().expect("a folder"))
        .map_err(|e| format!("{}: {e}", signers_file.display()))?;
    fs::write(&signers_file, file).map_err(|e| format!("{}: {e}", signers_file.display()))?;

    println!("xtask: release keys: the root, ed25519:{root_public}, in {}", root_file.display());
    println!("xtask: release keys: the release key, ed25519:{release_public}, in {}", release_file.display());
    println!("xtask: release keys: {} names both; commit it", signers_file.display());
    println!("xtask: release keys: back up {} and its passwords, apart", folder.display());
    Ok(())
}

/// Writes the key `pkcs8`, encrypted with `password`, into a new file only its owner reads.
fn write_key(file: &PathBuf, pkcs8: &[u8], password: &str) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    // The first version of PKCS#8, without the public key `ring` adds: OpenSSL 3.0 reads no other.
    let mut info = PrivateKeyInfoRef::try_from(pkcs8).map_err(|e| failed(&e))?;
    info.public_key = None;
    let (mut salt, mut iv) = ([0u8; 16], [0u8; 16]);
    let random = ring::rand::SystemRandom::new();
    ring::rand::SecureRandom::fill(&random, &mut salt).map_err(|_| failed(&"no randomness"))?;
    ring::rand::SecureRandom::fill(&random, &mut iv).map_err(|_| failed(&"no randomness"))?;
    // OpenSSL's `-scrypt` cost: N = 2^14, r = 8, p = 1. Above it OpenSSL refuses to read the file.
    let cost = pkcs5::scrypt::Params::new(14, 8, 1).map_err(|e| failed(&e))?;
    let params = pkcs5::pbes2::Parameters::generate_scrypt_aes256cbc(cost, &salt, iv).map_err(|e| failed(&e))?;
    let encrypted = info.encrypt_with_params(params, password.as_bytes()).map_err(|e| failed(&e))?;
    let pem = encrypted.to_pem("ENCRYPTED PRIVATE KEY", LineEnding::LF).map_err(|e| failed(&e))?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut out = options.open(file).map_err(|e| failed(&e))?;
    out.write_all(pem.as_bytes()).and_then(|()| out.sync_all()).map_err(|e| failed(&e))
}

/// The key in `file`, as PKCS#8, decrypted with `password`.
pub fn read_key(file: &Path, password: &str) -> Result<Vec<u8>, String> {
    let text = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    decrypt(&text, password).map_err(|e| format!("{}: {e}", file.display()))
}

/// The key in the encrypted PEM `text`, as PKCS#8, decrypted with `password`.
pub fn decrypt(text: &str, password: &str) -> Result<Vec<u8>, String> {
    let der = upgrade_file::pem(text, "ENCRYPTED PRIVATE KEY").ok_or("holds no encrypted key")?;
    let encrypted = EncryptedPrivateKeyInfoRef::try_from(der.as_slice()).map_err(|e| e.to_string())?;
    let key = encrypted.decrypt(password.as_bytes()).map_err(|_| "the password doesn't open it")?;
    Ok(key.as_bytes().to_vec())
}

/// The release key CI holds: `WRENWAY_RELEASE_KEY`, the encrypted PEM, opened with
/// `WRENWAY_RELEASE_PASSWORD`.
pub fn release_key() -> Result<Vec<u8>, String> {
    let text = std::env::var("WRENWAY_RELEASE_KEY").map_err(|_| "WRENWAY_RELEASE_KEY isn't set")?;
    let password = std::env::var("WRENWAY_RELEASE_PASSWORD").map_err(|_| "WRENWAY_RELEASE_PASSWORD isn't set")?;
    decrypt(&text, &password).map_err(|e| format!("WRENWAY_RELEASE_KEY {e}"))
}

/// The password for the `which` key: from the environment, or asked for twice.
fn password(which: &str) -> Result<String, String> {
    let variable = format!("WRENWAY_{}_PASSWORD", which.to_ascii_uppercase());
    let password = match std::env::var(&variable) {
        Ok(password) => password,
        Err(_) => ask(which)?,
    };
    if password.chars().count() < SHORTEST {
        return Err(format!("the {which} key's password needs {SHORTEST} characters or more"));
    }
    Ok(password)
}

#[cfg(unix)]
fn ask(which: &str) -> Result<String, String> {
    let first = rpassword::prompt_password(format!("The {which} key's password: ")).map_err(|e| e.to_string())?;
    let again = rpassword::prompt_password("Again: ").map_err(|e| e.to_string())?;
    if first != again {
        return Err(format!("the {which} key's passwords differ"));
    }
    Ok(first)
}

#[cfg(not(unix))]
fn ask(which: &str) -> Result<String, String> {
    Err(format!("set WRENWAY_{}_PASSWORD", which.to_ascii_uppercase()))
}

/// Today, as `2027-01-10`, in UTC.
fn today() -> Result<String, String> {
    let seconds =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs();
    Ok(date(seconds / 86_400))
}

/// The date `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn date(days: u64) -> String {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-release-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn passwords(which: &str) -> Result<String, String> {
        Ok(format!("{which}-correct-horse-battery"))
    }

    #[test]
    fn the_keys_are_encrypted_and_the_signers_file_names_them_signed_by_the_root() {
        let dir = tempdir("keys");
        let (folder, repository) = (dir.join("keys"), dir.join("repository"));
        fs::create_dir_all(&repository).unwrap();

        keys(&folder, &repository, "2027-01-10", &passwords).unwrap();
        let root = read_key(&folder.join("root.pem"), "root-correct-horse-battery").unwrap();
        let release = read_key(&folder.join("release-1.pem"), "release-correct-horse-battery").unwrap();
        assert!(read_key(&folder.join("root.pem"), "release-correct-horse-battery").is_err());
        let text = fs::read_to_string(folder.join("root.pem")).unwrap();
        assert!(text.starts_with("-----BEGIN ENCRYPTED PRIVATE KEY-----"), "{text}");
        // OpenSSL reads it, where there is one.
        let openssl = std::process::Command::new("openssl")
            .args(["pkey", "-noout", "-passin", "pass:root-correct-horse-battery", "-in"])
            .arg(folder.join("root.pem"))
            .output();
        if let Ok(openssl) = openssl {
            assert!(openssl.status.success(), "{}", String::from_utf8_lossy(&openssl.stderr));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(folder.join("release-1.pem")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let file = fs::read(repository.join(upgrade_file::SIGNERS)).unwrap();
        let signers = upgrade::Signers::parse(&file).unwrap();
        assert_eq!(signers.root(), upgrade::public_key(&root).unwrap());
        assert_eq!(signers.keys(), [upgrade::public_key(&release).unwrap()]);
        assert!(String::from_utf8(file).unwrap().contains("| 2027-01-10 | root |"));

        let again = keys(&dir.join("other"), &repository, "2027-01-11", &passwords);
        assert!(again.unwrap_err().contains("the release keys are made"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_keys_stay_out_of_the_repository_and_nothing_is_overwritten() {
        let dir = tempdir("refusals");
        let repository = dir.join("repository");
        fs::create_dir_all(&repository).unwrap();
        let inside = keys(&repository.join("keys"), &repository, "2027-01-10", &passwords);
        assert!(inside.unwrap_err().contains("inside the repository"));

        fs::create_dir_all(dir.join("keys")).unwrap();
        fs::write(dir.join("keys/root.pem"), "kept").unwrap();
        assert!(keys(&dir.join("keys"), &repository, "2027-01-10", &passwords).unwrap_err().contains("exists"));
        assert_eq!(fs::read_to_string(dir.join("keys/root.pem")).unwrap(), "kept");
        assert!(!repository.join(upgrade_file::SIGNERS).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dates_are_counted_from_1970() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(11_016), "2000-02-29");
        assert_eq!(date(20_808), "2026-12-21");
    }
}
