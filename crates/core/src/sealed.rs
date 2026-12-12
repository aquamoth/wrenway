//! A short secret sealed to a key made for it alone, so that it can cross a channel that is logged
//! without being readable there: the hands-on lab asks the debug box's serial console for its admin
//! password, and QEMU logs everything the console prints (ADR 0008).
//!
//! The reader makes an X25519 key pair for this one secret ([`Opener::new`]) and sends its public
//! half. The sealer makes a pair of its own, agrees a shared secret with the reader's public half,
//! derives a ChaCha20-Poly1305 key from it with HKDF-SHA256, and prints its own public half and the
//! sealed secret ([`seal`]). Only the reader's private half, which never leaves the reader's
//! memory, opens it ([`Opener::open`]). Each key seals one secret, so the nonce can be fixed.
//!
//! The core seals and `cargo xtask lab password` opens. xtask takes this very file as a module of
//! its own (`#[path]`), so both ends are the same code.

#![allow(dead_code)] // Each of the core and xtask uses one end.

use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey},
    agreement::{self, EphemeralPrivateKey, UnparsedPublicKey, X25519},
    hkdf::{HKDF_SHA256, Salt},
    rand::SystemRandom,
};

/// What the key is derived for, so it is never the key of anything else.
const INFO: &[u8] = b"wrenway sealed secret v1";

/// The reader's end: a key pair for one secret.
pub struct Opener {
    private: EphemeralPrivateKey,
    public: String,
}

impl Opener {
    pub fn new() -> Self {
        let private = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new()).expect("the OS gives random bytes");
        let public = hex(private.compute_public_key().expect("an X25519 public key").as_ref());
        Opener { private, public }
    }

    /// The public half, in hex, for the sealer.
    pub fn public(&self) -> &str {
        &self.public
    }

    /// The secret in `sealed`, as [`seal`] made it to this opener's public half.
    pub fn open(self, sealed: &str) -> Result<String, String> {
        let (theirs, sealed) = sealed.trim().split_once(':').ok_or("not a sealed secret")?;
        let theirs = unhex(theirs).ok_or("not a sealed secret")?;
        let mut sealed = unhex(sealed).ok_or("not a sealed secret")?;
        let key = agreement::agree_ephemeral(self.private, &UnparsedPublicKey::new(&X25519, theirs), key)
            .map_err(|_| "not a sealed secret")?;
        let opened = key
            .open_in_place(Nonce::assume_unique_for_key([0; 12]), Aad::empty(), &mut sealed)
            .map_err(|_| "the sealed secret doesn't open: it was sealed to another key, or changed")?;
        String::from_utf8(opened.to_vec()).map_err(|_| "the sealed secret isn't text".into())
    }
}

impl Default for Opener {
    fn default() -> Self {
        Self::new()
    }
}

/// `secret` sealed to `to`, an opener's public half in hex: the sealer's own public half and the
/// sealed secret, both in hex, joined by a colon.
pub fn seal(secret: &str, to: &str) -> Result<String, String> {
    let to = unhex(to).filter(|key| key.len() == 32).ok_or("the key to seal to isn't an X25519 public key in hex")?;
    let mine = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new()).expect("the OS gives random bytes");
    let public = hex(mine.compute_public_key().expect("an X25519 public key").as_ref());
    let key = agreement::agree_ephemeral(mine, &UnparsedPublicKey::new(&X25519, to), key)
        .map_err(|_| "the key to seal to isn't an X25519 public key")?;
    let mut sealed = secret.as_bytes().to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key([0; 12]), Aad::empty(), &mut sealed)
        .expect("ChaCha20-Poly1305 seals any short secret");
    Ok(format!("{public}:{}", hex(&sealed)))
}

/// The ChaCha20-Poly1305 key the shared secret gives.
fn key(shared: &[u8]) -> LessSafeKey {
    let prk = Salt::new(HKDF_SHA256, &[]).extract(shared);
    let okm = prk.expand(&[INFO], &CHACHA20_POLY1305).expect("a 32-byte key");
    LessSafeKey::new(UnboundKey::from(okm))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_opener_it_was_sealed_to_opens_a_secret() {
        let opener = Opener::new();
        let other = Opener::new();
        let sealed = seal("harbor-violet-quartz-meadow-208", opener.public()).unwrap();

        assert!(!sealed.contains("harbor"), "{sealed}");
        assert!(!sealed.contains(opener.public()), "the sealer's public half is its own");
        assert!(other.open(&sealed).is_err());
        assert_eq!(opener.open(&sealed).unwrap(), "harbor-violet-quartz-meadow-208");
    }

    #[test]
    fn the_same_secret_never_seals_the_same_twice() {
        let opener = Opener::new();
        assert_ne!(seal("harbor-violet", opener.public()).unwrap(), seal("harbor-violet", opener.public()).unwrap());
    }

    #[test]
    fn a_changed_or_mangled_seal_doesnt_open() {
        let opener = Opener::new();
        let sealed = seal("harbor-violet", opener.public()).unwrap();
        let last = sealed.chars().last().unwrap();
        let changed = format!("{}{}", &sealed[..sealed.len() - 1], if last == '0' { '1' } else { '0' });

        assert!(Opener::new().open("not sealed").is_err());
        assert!(opener.open(&changed).is_err());
    }

    #[test]
    fn a_key_that_isnt_one_is_refused() {
        assert!(seal("harbor-violet", "").is_err());
        assert!(seal("harbor-violet", "zz").is_err());
        assert!(seal("harbor-violet", &"ab".repeat(31)).is_err());
    }
}
