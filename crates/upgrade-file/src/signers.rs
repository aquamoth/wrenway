//! The signers file, `signers.md`: which release keys may sign official upgrade files, signed by
//! the offline root (map #324, #331). Markdown people read as it is, and a box reads as strictly:
//!
//! ```markdown
//! # Wrenway signers
//!
//! | When | Event | Key |
//! | --- | --- | --- |
//! | 2027-01-10 | signer | `ed25519:cd34…` |
//! | 2027-01-10 | root | `ed25519:77e0…` |
//!
//! <!-- wrenway-root-signature: ed25519:77e0… 5be1… -->
//! ```
//!
//! - **One table of events, newest first.** A box reads the `Event` and `Key` columns and ignores
//!   any other, and any event it doesn't know: a later release adds events (revoked, genuine,
//!   withdrawn) without stranding a box that can't read them. Dates are for people; the box goes
//!   by the rows' order.
//! - **The oldest row is the root**, and the last line is its Ed25519 signature over every byte
//!   above that line, after [`PURPOSE`], so a manifest's signature can never pass for a signers
//!   file's, nor the other way round. Lines end in LF only.
//! - **A newer signers file** is one whose rows end with all of another's, signed by the same
//!   root. A box checks a file with the newer of its image's own and the one the file carries, and
//!   remembers nothing: it learns a change by running a release that carries it.

use ring::signature::{ED25519, UnparsedPublicKey};

use crate::{hex, key_pair, public_key, unhex};

/// What the root's signature covers before the file's bytes.
pub const PURPOSE: &[u8] = b"wrenway-signers-v1\n";

/// The signature line's start, before the root's key, a space and the signature, both as hex.
const SIGNATURE_LINE: &str = "<!-- wrenway-root-signature: ed25519:";

/// A key in the table: `ed25519:` and its public half as hex, between backticks.
const KEY: &str = "ed25519:";

/// A signers file, read and its signature checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signers {
    /// The table's rows, newest first, as written.
    rows: Vec<String>,
    /// The root's public key, as hex: the oldest row's, which signed the file.
    root: String,
    /// The release keys it names, as hex, newest first.
    signers: Vec<String>,
}

impl Signers {
    /// Reads a signers file and checks it is signed by the root its oldest row names.
    pub fn parse(bytes: &[u8]) -> Result<Signers, String> {
        let text = std::str::from_utf8(bytes).map_err(|_| "isn't UTF-8")?;
        if text.contains('\r') {
            return Err("has a line that doesn't end in LF alone".into());
        }
        let body_end = text.strip_suffix('\n').ok_or("doesn't end in a line break")?.rfind('\n').map_or(0, |i| i + 1);
        let (body, last) = text.split_at(body_end);
        let (key, signature) = last
            .trim_end_matches('\n')
            .strip_prefix(SIGNATURE_LINE)
            .and_then(|l| l.strip_suffix(" -->"))
            .and_then(|l| l.split_once(' '))
            .ok_or("doesn't end with the root's signature")?;
        let (key_bytes, signature) = (unhex(key).ok_or("names a root key that isn't hex")?, unhex(signature));
        let signed = [PURPOSE, body.as_bytes()].concat();
        if !signature.is_some_and(|s| UnparsedPublicKey::new(&ED25519, key_bytes).verify(&signed, &s).is_ok()) {
            return Err("isn't signed by the root it names".into());
        }

        let mut lines = body.lines().skip_while(|l| !l.starts_with('|'));
        let cells = |line: &str| -> Vec<String> {
            let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
            inner.split('|').map(|c| c.trim().to_owned()).collect()
        };
        let header = cells(lines.next().ok_or("has no table")?);
        let column = |name: &str| header.iter().position(|c| c == name).ok_or(format!("has no {name} column"));
        let (event, key_column) = (column("Event")?, column("Key")?);
        let rule = cells(lines.next().ok_or("has a table without rows")?);
        if rule.len() != header.len() || !rule.iter().all(|c| !c.is_empty() && c.chars().all(|c| c == '-' || c == ':'))
        {
            return Err("has a table without its line under the header".into());
        }
        let mut rows = Vec::new();
        let (mut signers, mut roots) = (Vec::new(), Vec::new());
        for line in lines.take_while(|l| l.starts_with('|')) {
            let row = cells(line);
            if row.len() != header.len() {
                return Err(format!("has a row of {} cells, not {}: {line}", row.len(), header.len()));
            }
            let named = || -> Result<String, String> {
                let cell = row[key_column].trim_matches('`');
                cell.strip_prefix(KEY)
                    .filter(|k| k.len() == 64 && unhex(k).is_some())
                    .map(str::to_ascii_lowercase)
                    .ok_or(format!("names a key that isn't ed25519:<hex>: {line}"))
            };
            match row[event].as_str() {
                "signer" => signers.push(named()?),
                "root" => roots.push(named()?),
                _ => {}
            }
            rows.push(line.trim().to_owned());
        }
        let root = match rows.last().map(|r| cells(r)) {
            Some(r) if r[event] == "root" => roots.last().cloned().expect("the last row is a root"),
            _ => return Err("doesn't start with its root, in its last row".into()),
        };
        if root != key.to_ascii_lowercase() {
            return Err("is signed by another key than its root".into());
        }
        Ok(Signers { rows, root, signers })
    }

    /// The root's public key, as hex.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// The release keys it names, as hex.
    pub fn keys(&self) -> &[String] {
        &self.signers
    }

    /// The signers file `carried`, when it is newer than this one: read and signed by the same
    /// root, its rows ending with all of this one's and more. Anything else, an empty one, an older
    /// one, one that disagrees with this one or isn't a signers file, gives `None`, and the box goes
    /// on with its own.
    pub fn newer(&self, carried: &[u8]) -> Option<Signers> {
        if carried.is_empty() {
            return None;
        }
        let carried = Signers::parse(carried).ok()?;
        (carried.root == self.root && carried.rows.len() > self.rows.len() && carried.rows.ends_with(&self.rows))
            .then_some(carried)
    }
}

/// Signs `body`, a signers file without its last line, with the root `pkcs8`: the whole file.
pub fn sign(body: &str, root: &[u8]) -> Result<String, String> {
    if !body.ends_with('\n') || body.contains('\r') {
        return Err("a signers file's lines end in LF".into());
    }
    let pair = key_pair(root)?;
    let signature = pair.sign(&[PURPOSE, body.as_bytes()].concat());
    Ok(format!("{body}{SIGNATURE_LINE}{} {} -->\n", public_key(root)?, hex(signature.as_ref())))
}

/// A signers file's table header and the line under it.
pub const TABLE: &str = "| When | Event | Key |\n| --- | --- | --- |\n";

/// A new signers file's body, before its signature: the root, and its first release key, both
/// public keys as hex, made on `date` (`2027-01-10`).
pub fn first(date: &str, root: &str, signer: &str) -> String {
    format!("# Wrenway signers\n\n{TABLE}| {date} | signer | `{KEY}{signer}` |\n| {date} | root | `{KEY}{root}` |\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::new_key;

    fn first_file(root: &[u8], signer: &[u8]) -> String {
        let body = first("2027-01-10", &public_key(root).unwrap(), &public_key(signer).unwrap());
        sign(&body, root).unwrap()
    }

    /// `file` with `rows` added at the top of its table, signed again with `root`.
    fn with_rows(file: &str, rows: &str, root: &[u8]) -> String {
        let body = &file[..file.rfind(SIGNATURE_LINE).unwrap()];
        sign(&body.replacen(TABLE, &format!("{TABLE}{rows}"), 1), root).unwrap()
    }

    #[test]
    fn a_signers_file_names_its_root_and_its_release_keys() {
        let (root, signer) = (new_key(), new_key());
        let file = first_file(&root, &signer);
        assert!(file.starts_with("# Wrenway signers\n\n| When | Event | Key |"), "{file}");
        let signers = Signers::parse(file.as_bytes()).unwrap();
        assert_eq!(signers.root(), public_key(&root).unwrap());
        assert_eq!(signers.keys(), [public_key(&signer).unwrap()]);
    }

    #[test]
    fn a_signers_file_changed_or_signed_by_another_key_is_refused() {
        let (root, signer, other) = (new_key(), new_key(), new_key());
        let file = first_file(&root, &signer);
        let changed = file.replacen("2027-01-10", "2027-01-11", 1);
        assert_eq!(Signers::parse(changed.as_bytes()).unwrap_err(), "isn't signed by the root it names");

        let body = &file[..file.rfind(SIGNATURE_LINE).unwrap()];
        let by_other = sign(body, &other).unwrap();
        assert_eq!(Signers::parse(by_other.as_bytes()).unwrap_err(), "is signed by another key than its root");

        let manifest_signature = crate::sign(body.as_bytes(), &root).unwrap();
        let without_purpose =
            format!("{body}{SIGNATURE_LINE}{} {} -->\n", public_key(&root).unwrap(), hex(&manifest_signature));
        assert_eq!(Signers::parse(without_purpose.as_bytes()).unwrap_err(), "isn't signed by the root it names");

        assert!(Signers::parse(file.replace('\n', "\r\n").as_bytes()).is_err());
        assert!(Signers::parse(b"").is_err());
        assert!(Signers::parse(body.as_bytes()).is_err());
    }

    #[test]
    fn unknown_events_and_columns_are_read_past() {
        let (root, signer) = (new_key(), new_key());
        let body = format!(
            "# Wrenway signers\n\nSome words for people.\n\n| When | Event | Key | Why |\n| --- | :-: | --- | --- |\n\
             | 2027-05-01 | withdrawn | | Loses its leases |\n\
             | 2027-01-10 | signer | `ed25519:{}` | First |\n\
             | 2027-01-10 | root | `ed25519:{}` | |\n\nMore words.\n\n",
            public_key(&signer).unwrap(),
            public_key(&root).unwrap()
        );
        let signers = Signers::parse(sign(&body, &root).unwrap().as_bytes()).unwrap();
        assert_eq!(signers.keys(), [public_key(&signer).unwrap()]);
    }

    #[test]
    fn a_signers_file_whose_known_rows_are_malformed_is_refused() {
        let root = new_key();
        let r = public_key(&root).unwrap();
        let parse = |rows: &str| {
            let body = format!("# Wrenway signers\n\n{TABLE}{rows}");
            Signers::parse(sign(&body, &root).unwrap().as_bytes())
        };
        assert!(parse(&format!("| 2027 | signer | `rsa:{r}` |\n| 2027 | root | `ed25519:{r}` |\n\n")).is_err());
        assert!(parse(&format!("| 2027 | signer |\n| 2027 | root | `ed25519:{r}` |\n\n")).is_err());
        assert!(parse(&format!("| 2027 | root | `ed25519:{r}` |\n| 2027 | signer | `ed25519:{r}` |\n\n")).is_err());
        assert!(parse("\n").is_err(), "no rows");
        assert!(parse(&format!("| 2027 | root | `ed25519:{r}` |\n\n")).is_ok());
    }

    #[test]
    fn a_carried_signers_file_is_taken_only_when_it_extends_the_images_own() {
        let (root, first_key, second_key, other_root) = (new_key(), new_key(), new_key(), new_key());
        let own = first_file(&root, &first_key);
        let mine = Signers::parse(own.as_bytes()).unwrap();
        let row = format!("| 2027-03-01 | signer | `ed25519:{}` |\n", public_key(&second_key).unwrap());
        let newer = with_rows(&own, &row, &root);

        let taken = mine.newer(newer.as_bytes()).unwrap();
        assert_eq!(taken.keys(), [public_key(&second_key).unwrap(), public_key(&first_key).unwrap()]);

        assert_eq!(mine.newer(own.as_bytes()), None, "the same file");
        assert_eq!(mine.newer(b""), None, "none carried");
        let theirs = Signers::parse(newer.as_bytes()).unwrap();
        assert_eq!(theirs.newer(own.as_bytes()), None, "an older one");

        let other_first = first_file(&other_root, &first_key);
        assert_eq!(mine.newer(with_rows(&other_first, &row, &other_root).as_bytes()), None, "another root");
        let disagreeing = with_rows(&own.replace("2027-01-10 | signer", "2026-12-31 | signer"), &row, &root);
        assert_eq!(mine.newer(disagreeing.as_bytes()), None, "rewrites the image's rows");
    }
}
