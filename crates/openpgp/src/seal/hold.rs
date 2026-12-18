//! Holding a key (the `hold` feature, off by default): making one, reading one back and unlocking all of it, and opening what was sealed to
//! it. For a machine that keeps the secret half, such as an offline one that opens what a server sealed; a server that only seals never
//! turns this on.
//!
//! Moved from WebCraft's `crates/offline` (`make_key`, `read_secret`, `open`, `import_key`, `public_of`), by way of Sneakernet's copy. What
//! it does:
//!
//! - **Keys** ([`make_key`]): version 4, Ed25519 to certify and sign, with a Curve25519 subkey to encrypt to, each part protected with the
//!   passphrase (AES-256 with an iterated and salted SHA-256, which GnuPG 2.4 reads). **Not post-quantum**.
//! - **Opening** ([`open`]): what was sealed to a key, and what GnuPG wrote, which it compresses.
//!
//! Every call into rPGP is guarded, so a panic there is an error here.

use std::io::BufReader;

use pgp::composed::{
    ArmorOptions, Deserializable, EncryptionCaps, KeyType, Message, SecretKeyParamsBuilder, SignedPublicKey, SignedSecretKey, SubkeyParamsBuilder,
};
use pgp::crypto::ecc_curve::ECCCurve;
use pgp::crypto::hash::HashAlgorithm;
use pgp::crypto::public_key::PublicKeyAlgorithm;
use pgp::crypto::sym::SymmetricKeyAlgorithm;
use pgp::types::CompressionAlgorithm;
use pgp::types::{KeyDetails, KeyVersion, Password, SecretParams};
use rand::rngs::OsRng;

use super::guard;

/// The fewest characters of a passphrase.
pub const MIN_PASSPHRASE: usize = 12;
/// The most bytes of a message opened, and of what it says once opened: a message can say far more than it is long, when it is compressed.
const MAX_MESSAGE: usize = 8 * 1024 * 1024;
const MAX_OPENED: u64 = 16 * 1024 * 1024;
/// How much room is made up front for what a message says, so growing the buffer rarely leaves a copy behind.
const ROOM: u64 = 1024 * 1024 + 1;

/// A key made here: its secret part, armoured and passphrase-protected, its public part, and its fingerprint.
#[non_exhaustive]
pub struct Made {
    pub secret: String,
    pub public: String,
    pub fingerprint: String,
}

impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Made").field("fingerprint", &self.fingerprint).finish_non_exhaustive()
    }
}

/// Why something couldn't be done. It never holds a passphrase, a User ID or anything a message said; its words follow nothing, and an
/// app that wants its own words matches on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SecretError {
    /// A passphrase shorter than [`MIN_PASSPHRASE`] characters.
    ShortPassphrase,
    /// A key to make with no name.
    NoName,
    /// rPGP couldn't make the key.
    NotMade,
    /// Not exactly one secret key that can be read: a file of several, or of a public key.
    NotOneSecretKey,
    /// Some secret part isn't protected by a passphrase.
    Unprotected,
    /// Some part is of a kind not used here: RSA (rPGP's RSA isn't safe against timing, RUSTSEC-2023-0071), DSA, ElGamal, or one not
    /// supported yet, such as the post-quantum kinds.
    OtherKind,
    /// Deriving the key from the passphrase would cost more than [`MAX_ARGON2_MEMORY`] or [`MAX_ARGON2_PASSES`] allow.
    CostlyPassphrase,
    /// The passphrase doesn't unlock every part.
    WrongPassphrase,
    /// The key's public part can't be read whole, or sealed to.
    Unreadable,
    /// A message larger than is opened.
    TooLarge,
    /// A message that says more than the bound given, or isn't text.
    SaysTooMuch,
    /// A message this key doesn't open: sealed to other keys, to too many, or changed.
    NotForThisKey,
}

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SecretError::ShortPassphrase => {
                write!(f, "A passphrase needs at least {MIN_PASSPHRASE} characters. Several words you'll remember are best.")
            }
            SecretError::NoName => f.write_str("The key needs a name, like \"Letters 2027\"."),
            SecretError::NotMade => f.write_str("The key couldn't be made."),
            SecretError::NotOneSecretKey => f.write_str("That isn't one secret key that can be read: a file of several, or of a public key, isn't."),
            SecretError::Unprotected => f.write_str("That key isn't protected by a passphrase, all of it. Protect it first: gpg --edit-key, then passwd."),
            SecretError::OtherKind => f.write_str(
                "That key has a part of a kind that isn't used (RSA, DSA, ElGamal, or one not supported yet). Make a new key, or one of GnuPG's default kind: gpg --quick-gen-key \"Name\" future-default.",
            ),
            SecretError::CostlyPassphrase => f.write_str("That key's passphrase takes more work to check than is done: protect it again with gpg --edit-key, then passwd."),
            SecretError::WrongPassphrase => f.write_str("The passphrase doesn't unlock all of that key."),
            SecretError::Unreadable => f.write_str("That key couldn't be read whole."),
            SecretError::TooLarge => f.write_str("That message is too large to open."),
            SecretError::SaysTooMuch => f.write_str("That message says more than can be shown, or isn't text."),
            SecretError::NotForThisKey => f.write_str("This key can't open that message: it was sealed to other keys, or it was changed."),
        }
    }
}

impl std::error::Error for SecretError {}

/// The most memory and passes an Argon2 derivation of a passphrase may ask for: the bounds craft-openpgp tries an empty passphrase
/// within ([`crate::secret`]). A key asking for more is refused before its passphrase is tried, since rPGP allows up to 2 GiB and 32 passes
/// for each part, and running out of memory can't be caught (found in reviewing this move).
pub use crate::secret::{MAX_ARGON2_MEMORY, MAX_ARGON2_PASSES};
/// The most session keys a message opened may carry: rPGP tries the key against every one that might fit, unlocking it each time, and an
/// anonymous one fits every key, so thousands would take minutes (found in reviewing this move). [`super::Recipients::seal`]
/// writes one for each of at most [`super::MAX_KEYS`] keys.
pub const MAX_SESSION_KEYS: usize = 32;

/// Makes a key named `label` (what the person calls it: no address is asked for), protected with `passphrase`.
pub fn make_key(label: &str, passphrase: &str) -> Result<Made, SecretError> {
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(SecretError::ShortPassphrase);
    }
    let label: String = label.chars().filter(|c| !c.is_control()).take(100).collect();
    if label.trim().is_empty() {
        return Err(SecretError::NoName);
    }
    let made = guard(|| {
        let mut sub = SubkeyParamsBuilder::default();
        sub.version(KeyVersion::V4).key_type(KeyType::ECDH(ECCCurve::Curve25519Legacy)).can_sign(false).can_encrypt(EncryptionCaps::All);
        let mut params = SecretKeyParamsBuilder::default();
        params.version(KeyVersion::V4).key_type(KeyType::Ed25519Legacy).can_certify(true).can_sign(true).primary_user_id(label);
        // What a sender should use, which GnuPG warns of when it isn't said: AES first, SHA-2, and compression it reads.
        params
            .preferred_symmetric_algorithms([SymmetricKeyAlgorithm::AES256, SymmetricKeyAlgorithm::AES128].into_iter().collect())
            .preferred_hash_algorithms([HashAlgorithm::Sha512, HashAlgorithm::Sha256].into_iter().collect())
            .preferred_compression_algorithms([CompressionAlgorithm::ZLIB, CompressionAlgorithm::ZIP].into_iter().collect());
        params.subkeys(vec![sub.build().ok()?]);
        let mut key = params.build().ok()?.generate(OsRng).ok()?;
        let password = Password::from(passphrase);
        key.primary_key.set_password(OsRng, &password).ok()?;
        for s in &mut key.secret_subkeys {
            s.key.set_password(OsRng, &password).ok()?;
        }
        let public = SignedPublicKey::from(key.clone());
        Some(Made {
            secret: key.to_armored_string(ArmorOptions::default()).ok()?,
            public: public.to_armored_string(ArmorOptions::default()).ok()?,
            fingerprint: crate::Fingerprint::of(&public.fingerprint()).to_hex(),
        })
    })
    .flatten();
    made.ok_or(SecretError::NotMade)
}

/// A secret key read back and known to unlock whole.
pub struct Secret {
    pub(crate) key: SignedSecretKey,
    pub(crate) fingerprint: String,
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secret").field("fingerprint", &self.fingerprint).finish_non_exhaustive()
    }
}

/// Reads an armoured secret key (one made here, or one GnuPG exported) and checks that `passphrase` unlocks **every** part of it, so that a
/// spare is known to work before it is put away. craft-openpgp reads it first: exactly one key, every secret part protected by a passphrase
/// that isn't empty, and no part of it RSA.
pub fn read_secret(armoured: &str, passphrase: &str) -> Result<Secret, SecretError> {
    let info = guard(|| crate::secret::read(armoured.as_bytes())).and_then(Result::ok);
    let Some(info) = info else { return Err(SecretError::NotOneSecretKey) };
    if !info.protected {
        return Err(SecretError::Unprotected);
    }
    // craft-openpgp never runs an RSA private-key operation (rPGP's RSA isn't safe against timing, RUSTSEC-2023-0071), and neither does this:
    // a key with an RSA part is refused before anything is unlocked.
    if info.any_rsa {
        return Err(SecretError::OtherKind);
    }
    let key = guard(|| SignedSecretKey::from_armor_single(BufReader::new(armoured.as_bytes())).ok().map(|(k, _)| k))
        .flatten()
        .ok_or(SecretError::NotOneSecretKey)?;
    // Only the kinds this makes and GnuPG makes by default, whatever the part is for (found in reviewing this move: DSA got past
    // a check for RSA alone); and a passphrase whose derivation is bounded.
    let kinds = std::iter::once(key.primary_key.algorithm()).chain(key.secret_subkeys.iter().map(|s| s.key.algorithm()));
    if !kinds.into_iter().all(used_kind) {
        return Err(SecretError::OtherKind);
    }
    let params = std::iter::once(key.primary_key.secret_params()).chain(key.secret_subkeys.iter().map(|s| s.key.secret_params()));
    if !params.into_iter().all(bounded) {
        return Err(SecretError::CostlyPassphrase);
    }
    let password = Password::from(passphrase);
    let unlocks = guard(|| {
        key.primary_key.unlock(&password, |_, _| Ok(())).is_ok_and(|r| r.is_ok())
            && key.secret_subkeys.iter().all(|s| s.key.unlock(&password, |_, _| Ok(())).is_ok_and(|r| r.is_ok()))
    })
    .unwrap_or(false);
    if !unlocks {
        return Err(SecretError::WrongPassphrase);
    }
    let fingerprint = guard(|| crate::Fingerprint::of(&key.fingerprint()).to_hex()).ok_or(SecretError::NotOneSecretKey)?;
    Ok(Secret { key, fingerprint })
}

/// Opens a sealed message with `secret`, whichever of its parts it was sealed to, and gives what it says.
pub fn open(secret: &Secret, passphrase: &str, sealed: &[u8]) -> Result<String, SecretError> {
    opened(&secret.key, &Password::from(passphrase), sealed, MAX_OPENED)
}

/// A key with its passphrase taken off every part, held only in memory, to open many messages with one unlocking ([`Secret::unlock`]):
/// deriving the key from the passphrase takes a moment, and over hundreds of messages, minutes. rPGP wipes its secret parameters when it is
/// let go, **best effort**: the key is moved on its way here, and a move can leave a copy on the stack that nothing wipes. The primary key, the signing key, is unlocked too, so the passphrase is
/// known to unlock every part; it is held only as long as this is.
pub struct Unlocked {
    key: SignedSecretKey,
    fingerprint: String,
}

impl std::fmt::Debug for Unlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unlocked").field("fingerprint", &self.fingerprint).finish_non_exhaustive()
    }
}

impl Secret {
    /// The primary key's fingerprint, in 40 hex digits.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The key unlocked by `passphrase`, every part of it; refused unless the passphrase unlocks all of it.
    pub fn unlock(&self, passphrase: &str) -> Result<Unlocked, SecretError> {
        let unlocked = guard(|| {
            let password = Password::from(passphrase);
            let mut key = self.key.clone();
            key.primary_key.remove_password(&password).ok()?;
            for sub in &mut key.secret_subkeys {
                sub.key.remove_password(&password).ok()?;
            }
            Some(key)
        })
        .flatten();
        match unlocked {
            Some(key) => Ok(Unlocked { key, fingerprint: self.fingerprint.clone() }),
            None => Err(SecretError::WrongPassphrase),
        }
    }
}

impl Unlocked {
    /// The key's fingerprint, in 40 hex digits.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Opens a sealed message as [`open`] does, to at most `most` bytes of what it says (and never more than [`open`] would): a caller that
    /// knows what it expects, such as a tip from a form, gives a smaller bound, so a message made to fill memory is refused.
    pub fn open(&self, sealed: &[u8], most: u64) -> Result<String, SecretError> {
        opened(&self.key, &Password::empty(), sealed, most.min(MAX_OPENED))
    }
}

/// Opens `sealed` with `key`, to at most `most` bytes of text. What it reads goes into a buffer wiped when it is let go, made large enough
/// up front (to a mebibyte) that growing it rarely leaves a copy behind; rPGP's own buffers are not wiped, so wiping is best effort.
fn opened(key: &SignedSecretKey, password: &Password, sealed: &[u8], most: u64) -> Result<String, SecretError> {
    if sealed.len() > MAX_MESSAGE {
        return Err(SecretError::TooLarge);
    }
    let opened = guard(|| {
        let (message, _) = Message::from_armor(BufReader::new(sealed)).ok()?;
        if !few_session_keys(&message) {
            return None;
        }
        let message = message.decrypt(password, key).ok()?;
        let message = if message.is_compressed() { message.decompress().ok()? } else { message };
        let room = usize::try_from(most.saturating_add(1).min(ROOM)).unwrap_or(0);
        let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(room));
        std::io::Read::read_to_end(&mut std::io::Read::take(message, most.saturating_add(1)), &mut bytes).ok()?;
        if bytes.len() as u64 > most {
            return Some(Err(()));
        }
        Some(String::from_utf8(std::mem::take(&mut *bytes)).map_err(|e| zeroize::Zeroize::zeroize(&mut e.into_bytes())))
    })
    .flatten();
    match opened {
        Some(Ok(text)) => Ok(text),
        Some(Err(())) => Err(SecretError::SaysTooMuch),
        None => Err(SecretError::NotForThisKey),
    }
}

/// Reads an exported secret key that `passphrase` unlocks all of, and gives it as a [`Made`]: its secret part as it will be kept (armoured
/// again from what was read, so nothing that came with it but the key is kept), its public part and its fingerprint.
pub fn import_key(armoured: &str, passphrase: &str) -> Result<Made, SecretError> {
    let secret = read_secret(armoured, passphrase)?;
    let made = (|| {
        let armoured = guard(|| secret.key.to_armored_string(ArmorOptions::default()).ok()).flatten()?;
        let public = public_of(&secret)?;
        Some(Made { secret: armoured, public, fingerprint: secret.fingerprint.clone() })
    })();
    made.ok_or(SecretError::Unreadable)
}

/// The armoured public part of a key held here.
pub fn public_of(secret: &Secret) -> Option<String> {
    guard(|| SignedPublicKey::from(secret.key.clone()).to_armored_string(ArmorOptions::default()).ok()).flatten()
}

/// Whether `message` is encrypted with at most [`MAX_SESSION_KEYS`] session keys.
pub(crate) fn few_session_keys(message: &Message<'_>) -> bool {
    matches!(message, Message::Encrypted { esk, .. } if esk.len() <= MAX_SESSION_KEYS)
}

/// Whether a secret part is of a kind used here: EdDSA, ECDSA, or a Diffie-Hellman over a curve. Never RSA, DSA or ElGamal.
fn used_kind(algorithm: PublicKeyAlgorithm) -> bool {
    matches!(
        algorithm,
        PublicKeyAlgorithm::EdDSALegacy
            | PublicKeyAlgorithm::Ed25519
            | PublicKeyAlgorithm::Ed448
            | PublicKeyAlgorithm::ECDSA
            | PublicKeyAlgorithm::ECDH
            | PublicKeyAlgorithm::X25519
            | PublicKeyAlgorithm::X448
    )
}

/// Whether deriving the key from a passphrase stays within [`MAX_ARGON2_MEMORY`] and [`MAX_ARGON2_PASSES`], as craft-openpgp judges it
/// ([`crate::secret`]); an unprotected part has nothing to derive. The other kinds of derivation are bounded by their own encoding.
fn bounded(params: &SecretParams) -> bool {
    match params {
        SecretParams::Encrypted(encrypted) => crate::secret::bounded(encrypted.string_to_key_params()),
        SecretParams::Plain(_) => true,
    }
}

#[cfg(test)]
#[path = "hold_tests.rs"]
mod tests;
