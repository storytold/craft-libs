//! Sealing: encrypting a text to OpenPGP public keys, so that nobody without one of their secret keys can read it. Moved from WebCraft's
//! `crates/seal`, which encrypts what a visitor sends through a site's form to the site's keys, by way of Sneakernet's copy.
//!
//! Nothing here knows about sites, files or the clock: the caller hands in the key file's bytes, the text and the time. The split:
//!
//! - **The rest of this crate parses the keys** and checks every self-signature. What it hands back ([`PublicKey::to_bytes`]) holds only
//!   signatures that checked: for the key, each User ID and each subkey, the newest self-signature and the strongest revocation. It
//!   **doesn't judge** whether an encryption subkey is expired or revoked.
//! - **This module judges that** ([`Recipient::standing`]), and chooses the key to encrypt to as a mail program would: a primary key that is
//!   expired or revoked makes the whole key unusable; otherwise the newest encryption subkey that is valid now; otherwise the primary key,
//!   when it may encrypt.
//! - **rPGP encrypts** ([`Recipients::seal`]): one encrypted session key for each recipient, then integrity-protected data version 1 (RFC 9580
//!   §5.13.1) with AES-256, armoured. That is the form GnuPG and every RFC 9580 program open. It is not compressed, names no file, has no
//!   date and isn't signed. Random numbers come from the operating system.
//!
//! **Nothing here decrypts**, outside the tests; opening is `hold`'s, behind the `hold` feature.
//! **Every call into rPGP is guarded**: a panic there is an error here. No error holds a User ID or any
//! of the text.
use std::fmt;
use std::io::Read as _;

use crate::PublicKey;
use pgp::armor::{BlockType, Dearmor};
use pgp::composed::{ArmorOptions, Deserializable, EncryptionSeipdV1, MessageBuilder, SignedPublicKey, SignedPublicSubKey};
use pgp::crypto::public_key::PublicKeyAlgorithm;
use pgp::crypto::sym::SymmetricKeyAlgorithm;
use pgp::packet::{Signature, SignatureType};
use pgp::ser::Serialize as _;
use pgp::types::{KeyDetails, PublicParams};
use rand::rngs::OsRng;

/// The most keys a file may hold.
pub const MAX_KEYS: usize = 8;

/// The sizes a text is padded to before it is sealed, in bytes; the last is the largest that is sealed.
pub const STEPS: [usize; 7] = [1 << 10, 1 << 11, 1 << 12, 1 << 13, 1 << 14, 1 << 15, 1 << 16];
/// The fewest bits of an RSA key that is encrypted to (RFC 9580 §12.4).
const MIN_RSA_BITS: u16 = 2048;
const PUBLIC_BLOCK: &str = "-----BEGIN PGP PUBLIC KEY BLOCK-----";
const PUBLIC_END: &str = "-----END PGP PUBLIC KEY BLOCK-----";
/// The most columns of a line of what is sealed, less its indent: the text is read in a terminal 80 wide or wider.
const WRAP: usize = 72;

/// Why a file of keys can't be used. The words follow the file's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysFault {
    /// It holds a secret key, which must never be on a server.
    Secret,
    /// It holds no armoured public key.
    NoKeys,
    /// It holds something besides whole public keys, or a key some part of which isn't known here or doesn't belong to it.
    Unreadable,
    TooMany,
    /// The same key twice.
    Twice,
}

impl fmt::Display for KeysFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeysFault::Secret => f.write_str(
                "holds a SECRET key, which must never be on a server. Remove it, make a new key on another machine, and put only its public part here",
            ),
            KeysFault::NoKeys => f.write_str("holds no armoured public key (gpg --armor --export writes one)"),
            KeysFault::Unreadable => f.write_str(
                "holds something besides whole public keys, or a key with a part that can't be used here (Ed448 and Curve448 keys made by GnuPG can't). \
                 Nothing in it was left out quietly: mend it, or take that key away",
            ),
            KeysFault::TooMany => write!(f, "holds more than {MAX_KEYS} keys"),
            KeysFault::Twice => f.write_str("holds one key twice"),
        }
    }
}

/// Why a key can't be encrypted to now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unusable {
    Revoked,
    Expired,
    /// It, or the part of it that encrypts, was made after now.
    NotYet,
    /// No part of it may encrypt, or the parts that may are expired or revoked.
    NoEncryptionKey,
}

impl fmt::Display for Unusable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unusable::Revoked => "it was revoked",
            Unusable::Expired => "it has expired",
            Unusable::NotYet => "it was made in the future: check the clock",
            Unusable::NoEncryptionKey => "no part of it can be encrypted to now",
        })
    }
}

/// Why a text wasn't sealed. Nothing of the text is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SealFault {
    /// No key can be encrypted to now.
    NoUsableKey,
    /// The encryption itself failed.
    Failed,
}

/// Runs `f`, giving `None` instead of letting a panic out of it, as craft-openpgp does: rPGP is a large library, and a panic in it must not
/// take a request down with no answer.
fn guard<T>(f: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

/// One message of `text`, encrypted to what `to` adds; `None` when `to` says it couldn't, or rPGP failed. The one place anything is encrypted.
fn encrypts(text: &str, to: impl FnOnce(&mut MessageBuilder<'_, std::io::Cursor<Vec<u8>>, EncryptionSeipdV1>) -> bool) -> Option<String> {
    guard(|| {
        let mut message = MessageBuilder::from_bytes("", text.as_bytes().to_vec()).seipd_v1(OsRng, SymmetricKeyAlgorithm::AES256);
        if !to(&mut message) {
            return None;
        }
        message.to_armored_string(OsRng, ArmorOptions::default()).ok()
    })
    .flatten()
}

/// One key of the file.
#[derive(Clone)]
pub struct Recipient {
    fingerprint: String,
    /// The primary key's own facts, as craft-openpgp judged them.
    created: i64,
    expires: Option<i64>,
    revoked: bool,
    /// Only what checked: see the module's words.
    key: SignedPublicKey,
    /// Which of `key`'s subkeys, and whether the primary key, rPGP can encrypt to, each tried once. Some kinds (the Brainpool curves) look like any
    /// other until then, and one that would be chosen a year from now is found today.
    able: (Vec<bool>, bool),
}

impl fmt::Debug for Recipient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recipient").field("fingerprint", &self.fingerprint).finish_non_exhaustive()
    }
}

/// The part of a key that is encrypted to.
enum Part<'a> {
    Subkey(&'a SignedPublicSubKey),
    Primary,
}

/// A time of rPGP's in seconds since 1970.
fn created(sig: &Signature) -> i64 {
    sig.created().map_or(i64::MAX, |t| i64::from(t.as_secs()))
}

/// When a self-signature, and with it what it says, ends; and when the key made at `key_created` ends by it. The sooner; `None` for never.
fn ends(sig: &Signature, key_created: i64) -> Option<i64> {
    let after = |from: i64, d: Option<pgp::types::Duration>| d.map(|d| i64::from(d.as_secs())).filter(|s| *s > 0).map(|s| from.saturating_add(s));
    sooner(after(key_created, sig.key_expiration_time()), after(created(sig), sig.signature_expiration_time()))
}

fn sooner(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Whether a self-signature says its key is for encrypting. One that says nothing doesn't.
fn for_encryption(sig: &Signature) -> bool {
    let flags = sig.key_flags();
    flags.encrypt_comms() || flags.encrypt_storage()
}

/// Whether the algorithm is one this encrypts with: RSA of enough bits, or a Diffie-Hellman over a curve. Never ElGamal.
fn strong(key: &impl KeyDetails) -> bool {
    match key.algorithm() {
        PublicKeyAlgorithm::ECDH | PublicKeyAlgorithm::X25519 | PublicKeyAlgorithm::X448 => true,
        PublicKeyAlgorithm::RSA | PublicKeyAlgorithm::RSAEncrypt => match key.public_params() {
            // An MPI starts with its length in bits (RFC 9580 §3.2), and n comes first.
            PublicParams::RSA(params) => {
                params.to_bytes().ok().and_then(|b| b.first_chunk::<2>().copied()).is_some_and(|n| u16::from_be_bytes(n) >= MIN_RSA_BITS)
            }
            _ => false,
        },
        _ => false,
    }
}

impl Recipient {
    fn of(key: &PublicKey) -> Option<Self> {
        let seconds = |t: u64| i64::try_from(t).unwrap_or(i64::MAX);
        let bytes = key.to_bytes();
        let parsed = guard(|| SignedPublicKey::from_bytes(&bytes[..]).ok())??;
        let able: (Vec<bool>, bool) = (
            parsed.public_subkeys.iter().map(|s| strong(&s.key) && encrypts("trial", |m| m.encrypt_to_key(OsRng, &s).is_ok()).is_some()).collect(),
            strong(&parsed.primary_key) && encrypts("trial", |m| m.encrypt_to_key(OsRng, &parsed.primary_key).is_ok()).is_some(),
        );
        // A part meant for encrypting that rPGP can't use would be passed over for an older one, or for none, with nothing said; GnuPG would
        // use it. A revoked one is never used anyway.
        let meant = |sigs: &[pgp::packet::Signature]| {
            !sigs.iter().any(|s| s.typ() == Some(SignatureType::SubkeyRevocation))
                && sigs.iter().any(|s| s.typ() == Some(SignatureType::SubkeyBinding) && for_encryption(s))
        };
        if parsed.public_subkeys.iter().zip(&able.0).any(|(s, able)| !able && meant(&s.signatures)) {
            return None;
        }
        Some(Self {
            fingerprint: key.fingerprint().to_hex(),
            created: seconds(key.created()),
            expires: key.expires().map(seconds),
            revoked: key.revoked(),
            key: parsed,
            able,
        })
    }

    /// The primary key's fingerprint, in hexadecimal.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The key as a binary transferable public key (RFC 9580 §10.1), holding only what checked, which [`Recipients::parse_binary`] reads back.
    /// `None` only if rPGP can't write it.
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        guard(|| self.key.to_bytes().ok()).flatten()
    }

    /// The part to encrypt to at `now` and when that ends (`None`: never), or why there is none.
    fn part(&self, now: i64) -> Result<(Part<'_>, Option<i64>), Unusable> {
        if self.revoked {
            return Err(Unusable::Revoked);
        }
        if self.expires.is_some_and(|end| now >= end) {
            return Err(Unusable::Expired);
        }
        if self.created > now {
            return Err(Unusable::NotYet);
        }
        let mut best: Option<(&SignedPublicSubKey, i64, Option<i64>)> = None;
        for (sub, able) in self.key.public_subkeys.iter().zip(&self.able.0) {
            // craft-openpgp keeps at most one binding and one revocation, both checked. Any revocation counts, whatever its reason.
            if sub.signatures.iter().any(|s| s.typ() == Some(SignatureType::SubkeyRevocation)) {
                continue;
            }
            let Some(binding) = sub.signatures.iter().find(|s| s.typ() == Some(SignatureType::SubkeyBinding)) else { continue };
            let made = i64::from(sub.key.created_at().as_secs());
            let end = ends(binding, made);
            if !for_encryption(binding) || !able || created(binding) > now || made > now || end.is_some_and(|e| now >= e) {
                continue;
            }
            if best.is_none_or(|(_, newest, _)| made > newest) {
                best = Some((sub, made, end));
            }
        }
        if let Some((sub, _, end)) = best {
            return Ok((Part::Subkey(sub), sooner(end, self.expires)));
        }
        // The primary key's flags are those of its newest self-signature, on itself or on a User ID.
        let certifications = self.key.details.users.iter().flat_map(|u| &u.signatures).filter(|s| s.typ() != Some(SignatureType::CertRevocation));
        let newest = self.key.details.direct_signatures.iter().chain(certifications).max_by_key(|s| created(s));
        match newest {
            Some(sig) if for_encryption(sig) && created(sig) <= now && self.able.1 => Ok((Part::Primary, self.expires)),
            _ => Err(Unusable::NoEncryptionKey),
        }
    }

    /// Whether what is sealed to this key at `now` would stay sealed against a large quantum computer: only when the part used is a post-quantum
    /// kind (ML-KEM with X25519 or X448). None is, today: no such key opens in both GnuPG and RFC 9580 programs yet, so a caller can say so of
    /// every key it seals to.
    pub fn post_quantum(&self, now: i64) -> bool {
        let algorithm = match self.part(now) {
            Ok((Part::Subkey(sub), _)) => sub.key.algorithm(),
            Ok((Part::Primary, _)) => self.key.primary_key.algorithm(),
            Err(_) => return false,
        };
        // By their numbers (RFC 9580's registry, the IETF draft), since rPGP names them only with a feature this crate doesn't turn on.
        matches!(u8::from(algorithm), 35 | 36)
    }

    /// Whether this key can be encrypted to at `now`: when that ends (`None`: never), or why it can't.
    pub fn standing(&self, now: i64) -> Result<Option<i64>, Unusable> {
        self.part(now).map(|(_, end)| end)
    }
}

/// The packets of a key that are counted, by their tags (RFC 9580 §5).
const SECRET_KEY: u8 = 5;
const PUBLIC_KEY: u8 = 6;
const SECRET_SUBKEY: u8 = 7;
const PUBLIC_SUBKEY: u8 = 14;

/// The armoured public key blocks of a file, as bytes. Anything else in it but blank lines is refused: a heading that was damaged on the way
/// would otherwise be a spare key that isn't there.
fn blocks(text: &str) -> Result<Vec<Vec<u8>>, KeysFault> {
    let mut out = Vec::new();
    // The lines of the block being read, or `None` between blocks.
    let mut inside: Option<String> = None;
    if !text.lines().any(|l| l.trim_end() == PUBLIC_BLOCK) {
        return Err(KeysFault::NoKeys);
    }
    for line in text.lines().map(str::trim_end) {
        match &mut inside {
            None if line.is_empty() => {}
            None if line == PUBLIC_BLOCK => inside = Some(format!("{line}\n")),
            None => return Err(KeysFault::Unreadable),
            Some(block) => {
                block.push_str(line);
                block.push('\n');
                if line == PUBLIC_END {
                    out.push(dearmour(block).ok_or(KeysFault::Unreadable)?);
                    inside = None;
                } else if line.starts_with("-----") {
                    return Err(KeysFault::Unreadable);
                }
            }
        }
    }
    if inside.is_some() { Err(KeysFault::Unreadable) } else { Ok(out) }
}

/// The bytes of one armoured block, its first and last line included (RFC 9580 §6.2): headers, a blank line, lines of base64, a checksum, and
/// nothing else. rPGP stops at the first end it sees, so what follows one (a second key, its heading lost on the way) would go unread. The
/// checksum isn't judged: §6.1 says not to rely on it, and every part of a key is covered by a signature that is checked.
fn dearmour(block: &str) -> Option<Vec<u8>> {
    let mut lines = block.lines().skip(1).skip_while(|l| l.contains(": ") || l.ends_with(':'));
    if lines.next() != Some("") {
        return None;
    }
    let mut characters = 0usize;
    // Padding ends the data, and the checksum ends everything but the last line.
    let (mut padded, mut summed) = (false, false);
    for line in lines {
        if line == PUBLIC_END {
            break;
        }
        let data = line.trim_end_matches('=');
        if summed {
            return None;
        } else if line.len() == 5 && line.starts_with('=') {
            summed = true;
        } else if padded || data.is_empty() || !data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')) {
            return None;
        } else {
            padded = line.len() != data.len();
            characters = characters.checked_add(data.len())?;
        }
    }
    let bytes = guard(|| {
        let mut armour = Dearmor::new(block.as_bytes());
        let mut bytes = Vec::new();
        armour.read_to_end(&mut bytes).ok()?;
        (armour.typ == Some(BlockType::PublicKey)).then_some(bytes)
    })??;
    // Every character was read: four make three bytes.
    (bytes.len() == characters.checked_mul(3)? / 4).then_some(bytes)
}

/// The first line of an armoured message, and the last.
const MESSAGE_HEAD: &str = "-----BEGIN PGP MESSAGE-----";
const MESSAGE_TAIL: &str = "-----END PGP MESSAGE-----";

/// Whether `text` is a sealed message by its packets, not only its armour: exactly one armoured block, with no headers and nothing around it; one or more session keys encrypted to public keys, then one
/// integrity-protected encrypted packet, and nothing else. An armoured message that holds its words in the clear (a literal or compressed
/// packet) fails, so it never travels as if it were sealed. For what [`Recipients::seal`] writes, which names its keys: a message
/// whose keys are hidden (the wildcard key ID) is never one of these.
pub fn is_sealed_message(text: &str) -> bool {
    session_keys(text).is_some()
}

/// Who each session key of a sealed message ([`is_sealed_message`]) is encrypted to: a key id, or a version 6 key's fingerprint, as bytes.
fn session_keys(text: &str) -> Option<Vec<Vec<u8>>> {
    use pgp::packet::{Packet, PacketParser};
    // One armoured block and nothing else: no words before or after it, no second block, and no armour headers (a header could carry
    // words in the clear). Only the base64 alphabet and line ends between the two lines. rPGP's `Dearmor` reads the first block and keeps
    // its headers, so this is checked here and not left to every caller.
    if text.len() > 1 << 20 {
        return None;
    }
    let body = text.strip_prefix(MESSAGE_HEAD).and_then(|t| t.trim_end().strip_suffix(MESSAGE_TAIL))?;
    let armour = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'\r' | b'\n');
    if !(body.starts_with(['\r', '\n']) && body.bytes().all(armour)) {
        return None;
    }
    guard(|| {
        let mut armour = Dearmor::new(text.as_bytes());
        let mut bytes = Vec::new();
        armour.read_to_end(&mut bytes).ok()?;
        if armour.typ != Some(BlockType::Message) {
            return None;
        }
        let mut keys = Vec::new();
        let mut sealed = false;
        for packet in PacketParser::new(bytes.as_slice()) {
            match packet.ok()? {
                Packet::PublicKeyEncryptedSessionKey(key) if !sealed => {
                    let to = match key.fingerprint() {
                        Ok(Some(fingerprint)) => fingerprint.as_bytes().to_vec(),
                        _ => key.id().ok()?.as_ref().to_vec(),
                    };
                    // A wildcard (anonymous) recipient names no key; sealing here never makes one.
                    if to.iter().all(|b| *b == 0) {
                        return None;
                    }
                    keys.push(to);
                }
                Packet::SymEncryptedProtectedData(_) if !keys.is_empty() && !sealed => sealed = true,
                _ => return None,
            }
        }
        sealed.then_some(keys)
    })
    .flatten()
}

/// The tag of every packet of `bytes`, from the headers alone (RFC 9580 §4.2). `None` unless they end exactly where `bytes` does; a length that is
/// partial or not given belongs to a message, never to a key.
fn packet_tags(mut bytes: &[u8]) -> Option<Vec<u8>> {
    /// Takes `n` bytes from the front, as a number.
    fn number(bytes: &mut &[u8], n: usize) -> Option<usize> {
        let (head, rest) = bytes.split_at_checked(n)?;
        *bytes = rest;
        head.iter().try_fold(0usize, |sum, b| sum.checked_mul(256)?.checked_add(usize::from(*b)))
    }
    let mut tags = Vec::new();
    while !bytes.is_empty() {
        let head = u8::try_from(number(&mut bytes, 1)?).ok()?;
        let (tag, len) = match head {
            0xc0.. => {
                let len = match number(&mut bytes, 1)? {
                    n @ 0..=191 => n,
                    n @ 192..=223 => (n - 192) * 256 + number(&mut bytes, 1)? + 192,
                    255 => number(&mut bytes, 4)?,
                    _ => return None,
                };
                (head & 0x3f, len)
            }
            0x80..=0xbf => {
                let size = match head & 3 {
                    0 => 1,
                    1 => 2,
                    2 => 4,
                    _ => return None,
                };
                ((head >> 2) & 0x0f, number(&mut bytes, size)?)
            }
            _ => return None,
        };
        bytes = bytes.get(len..)?;
        tags.push(tag);
    }
    Some(tags)
}

/// The keys a text is sealed to.
#[derive(Clone, Debug)]
pub struct Recipients(Vec<Recipient>);

impl Recipients {
    /// Reads armoured public keys: 1 to [`MAX_KEYS`], in one block or several, and nothing else but blank lines. **Every key in the file, and
    /// every part of it, must read**: a spare that was left out is said now and not when it is needed. Whether each can be encrypted to is
    /// [`Recipient::standing`].
    pub fn parse(bytes: &[u8]) -> Result<Self, KeysFault> {
        if guard(|| crate::secret::holds_secret(bytes)).unwrap_or(true) {
            return Err(KeysFault::Secret);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| KeysFault::NoKeys)?;
        Self::from_blocks(blocks(text)?, MAX_KEYS, KeysFault::TooMany)
    }

    /// Reads binary transferable public keys, one after another (what [`Recipient::to_bytes`] writes), 1 to [`MAX_KEYS`], by the same rules
    /// as [`Recipients::parse`]: each and every part of each must read, and a secret key is refused.
    pub fn parse_binary(bytes: &[u8]) -> Result<Self, KeysFault> {
        if guard(|| crate::secret::holds_secret(bytes)).unwrap_or(true) {
            return Err(KeysFault::Secret);
        }
        Self::from_blocks(vec![bytes.to_vec()], MAX_KEYS, KeysFault::TooMany)
    }

    /// The keys of blocks of binary key packets, 1 to `cap` in all.
    fn from_blocks(blocks: Vec<Vec<u8>>, cap: usize, too_many: KeysFault) -> Result<Self, KeysFault> {
        let mut keys: Vec<Recipient> = Vec::new();
        for block in blocks {
            // Both libraries leave out what they don't know (an Ed448 key, a Curve448 subkey) without saying so, so what is there is counted
            // from the packets' own headers, which neither has read.
            let tags = packet_tags(&block).ok_or(KeysFault::Unreadable)?;
            if tags.iter().any(|t| matches!(*t, SECRET_KEY | SECRET_SUBKEY)) {
                return Err(KeysFault::Secret);
            }
            let there = |tag: u8| tags.iter().filter(|t| **t == tag).count();
            if keys.len().saturating_add(there(PUBLIC_KEY)) > cap {
                return Err(too_many);
            }
            let read = PublicKey::parse(&block).map_err(|_| KeysFault::Unreadable)?;
            let read = read.iter().map(Recipient::of).collect::<Option<Vec<_>>>().ok_or(KeysFault::Unreadable)?;
            let subkeys: usize = read.iter().map(|k| k.key.public_subkeys.len()).sum();
            if read.is_empty() || read.len() != there(PUBLIC_KEY) || subkeys != there(PUBLIC_SUBKEY) {
                return Err(KeysFault::Unreadable);
            }
            keys.extend(read);
        }
        if keys.iter().enumerate().any(|(i, k)| keys.iter().take(i).any(|before| before.fingerprint == k.fingerprint)) {
            return Err(KeysFault::Twice);
        }
        Ok(Self(keys))
    }

    pub fn keys(&self) -> &[Recipient] {
        &self.0
    }

    /// Whether `message` is a sealed message ([`is_sealed_message`]) with a session key encrypted to one of these keys, or a part of one: so
    /// one of them opens it, if it wasn't changed. Only parts that can be encrypted to count.
    pub fn sealed_to_these(&self, message: &str) -> bool {
        let Some(to) = session_keys(message) else { return false };
        // Only the parts this crate found it can encrypt to: a session key for a sign-only primary would name these keys, but none opens it,
        // either.
        self.0.iter().any(|r| {
            let key = &r.key;
            let mut ours = Vec::new();
            if r.able.1 {
                ours.push(key.primary_key.legacy_key_id().as_ref().to_vec());
                ours.push(key.primary_key.fingerprint().as_bytes().to_vec());
            }
            for (sub, able) in key.public_subkeys.iter().zip(&r.able.0) {
                if *able {
                    ours.push(sub.key.legacy_key_id().as_ref().to_vec());
                    ours.push(sub.key.fingerprint().as_bytes().to_vec());
                }
            }
            to.iter().any(|t| ours.contains(t))
        })
    }

    /// The key `fingerprint` of these, alone: what a key's own test is sealed to, so that only it can open it.
    pub fn only(&self, fingerprint: &str) -> Option<Recipients> {
        self.0.iter().find(|k| k.fingerprint == fingerprint).map(|k| Recipients(vec![k.clone()]))
    }

    /// Encrypts `text` to every key that can be encrypted to at `now`, as one armoured message any one of them opens. A key that can't is
    /// left out; when none can, nothing is made. If encrypting to a key that should work fails, the whole fails: a key is never dropped
    /// without a reason [`Recipient::standing`] gives.
    pub fn seal(&self, text: &str, now: i64) -> Result<String, SealFault> {
        let parts: Vec<(&Recipient, Part<'_>)> = self.0.iter().filter_map(|k| k.part(now).ok().map(|(part, _)| (k, part))).collect();
        if parts.is_empty() {
            return Err(SealFault::NoUsableKey);
        }
        encrypts(text, |message| {
            parts.iter().all(|(key, part)| match part {
                Part::Subkey(sub) => message.encrypt_to_key(OsRng, sub).is_ok(),
                Part::Primary => message.encrypt_to_key(OsRng, &key.key.primary_key).is_ok(),
            })
        })
        .ok_or(SealFault::Failed)
    }
}

/// Lays out named values as the text to seal, padded with spaces to the next of [`STEPS`]; `None` when it is over the last.
///
/// Each value is its name and a colon on a line of their own, then the value with every line indented four spaces, so nothing in a value
/// can pass for another name. The text is read in a terminal, so what the *screen* shows is held to that too:
/// - a line over 72 columns is wrapped here, before the terminal would wrap it to its left edge. It goes on after two spaces, a
///   backslash and a space, which begin no line otherwise, so what was sent is had back by taking those and the line end before them out;
/// - every character that ends a line in some program starts an indented line;
/// - what moves, reorders or hides text becomes `U+FFFD`.
///
/// A value that is `None` is its name alone.
pub fn layout<'a>(fields: impl IntoIterator<Item = (&'a str, Option<&'a str>)>) -> Option<String> {
    let most = STEPS.last().copied().unwrap_or_default();
    let mut text = String::new();
    for (name, value) in fields {
        text.push_str(name);
        text.push_str(":\n");
        let Some(value) = value else { continue };
        let value = value.replace("\r\n", "\n");
        for line in value.split(['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}']) {
            text.push_str("    ");
            wrap(line, &mut text);
            text.push('\n');
            if text.len() >= most {
                return None;
            }
        }
    }
    let size = STEPS.into_iter().find(|s| *s > text.len())?;
    let spaces = size.saturating_sub(text.len()).saturating_sub(1);
    text.extend(std::iter::repeat_n(' ', spaces));
    text.push('\n');
    Some(text)
}

/// Writes one line of a value, wrapped at [`WRAP`] columns: after a space when there is one, else where it stands. A character that isn't
/// ASCII counts as two columns and a tab as eight, the most either takes.
fn wrap(line: &str, out: &mut String) {
    let mut width = 0usize;
    // Where in `out` this piece could break, and how wide what follows that is.
    let mut space: Option<(usize, usize)> = None;
    for c in line.chars() {
        let columns = match c {
            '\t' => 8,
            c if c.is_ascii() => 1,
            _ => 2,
        };
        if width.saturating_add(columns) > WRAP {
            match space.take() {
                Some((at, after)) => {
                    out.insert_str(at, WRAPPED);
                    width = after;
                }
                None => {
                    out.push_str(WRAPPED);
                    width = 0;
                }
            }
        }
        out.push(if hides(c) { '\u{fffd}' } else { c });
        width = width.saturating_add(columns);
        match &mut space {
            _ if c == ' ' => space = Some((out.len(), 0)),
            Some((_, after)) => *after = after.saturating_add(columns),
            None => {}
        }
    }
}

/// What a wrapped line goes on after.
const WRAPPED: &str = "\n  \\ ";

/// Whether a character moves, reorders or hides what is shown: control characters but a tab, the bidirectional embeddings, overrides and
/// isolates, what shows as nothing, tags, and the variation selectors, which can carry hidden data (but not the two that choose how an emoji is
/// drawn). The joiners and marks that some scripts are written with are kept.
fn hides(c: char) -> bool {
    (c.is_control() && c != '\t')
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}' | '\u{fe00}'..='\u{fe0d}' | '\u{e0100}'..='\u{e01ef}' | '\u{200b}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

#[cfg(feature = "hold")]
pub mod hold;

#[cfg(test)]
#[path = "seal_tests.rs"]
mod tests;
