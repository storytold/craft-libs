//! A transferable secret key (RFC 9580 §10.2) read for the window to import: what it
//! is (its fingerprint and addresses, its public half for the key ring), whether every secret
//! part of it is protected by a passphrase, whether any part is RSA, and whether it can sign.
//! Nothing is signed or decrypted with a private key here, and the secret bytes are not kept:
//! an unprotected secret part is only read, its numbers checked against its public half, within
//! the caps on parts and on the size of a file. The one thing decrypted is a trial: each
//! secret part of a key with no RSA part is tried with an empty passphrase (the passphrase's key
//! derivation and a symmetric decryption, within caps), so that a key "protected" by an empty
//! one is told as unprotected. The file is hostile: the caps of the Public keys' reader hold, a
//! file holds exactly one secret key, and nothing here panics on any bytes.

use pgp::composed::{Deserializable, SignedSecretKey};
use pgp::packet::{Packet, PacketParser, Signature, SignatureType};
use pgp::types::{KeyDetails, Password, S2kParams, SecretParams, StringToKey, Tag};

use crate::Error;
use crate::armour::{self, Kind};
use crate::keys::{
    Budget, Fingerprint, MARKER, MAX_CHECKS_PER_CALL, MAX_KEY_BYTES, MAX_REVOCATION_CHECKS, PADDING, PUBLIC_SUBKEY, PublicKey, SIGNATURE,
    USER_ATTRIBUTE, USER_ID, is_self, malformed, packet_tags, packets, usable_revocation,
};

/// How many packets a secret key may be made of.
const MAX_PACKETS: usize = 4_096;
/// The packet tags of a secret key and a secret subkey (RFC 9580 §5.5.1.3, §5.5.1.4).
const SECRET_KEY: u8 = 5;
const SECRET_SUBKEY: u8 = 7;
/// The tag of a trust packet (§5.10).
const TRUST: u8 = 12;
/// The most secret parts (the primary key and its subkeys) a key to import may have: each is
/// tried with an empty passphrase, which costs a key derivation.
pub const MAX_SECRET_PARTS: usize = 16;
/// The most memory an Argon2 derivation of that trial may ask for, as RFC 9580's exponent of
/// KiB (2^18 KiB: 256 MiB), and the most passes. A part asking for more isn't tried, and is
/// taken as protected: nobody sets so costly a derivation for an empty passphrase.
const MAX_ARGON2_MEMORY: u8 = 18;
const MAX_ARGON2_PASSES: u8 = 8;

/// What a secret key is, read without using anything secret.
#[derive(Clone, Debug)]
pub struct SecretKeyInfo {
    /// The primary key's fingerprint.
    pub fingerprint: Fingerprint,
    /// The addresses of the User IDs it certified itself, lower case.
    pub addresses: Vec<String>,
    /// Its public half, its self-signatures checked: for the key ring, and to keep for its
    /// addresses.
    pub public: PublicKey,
    /// Whether every secret part of it (the primary key's and each subkey's) is protected by a
    /// passphrase that isn't empty.
    pub protected: bool,
    /// Whether any secret part of it (the primary key or a subkey, whatever it is for) is RSA,
    /// whose private-key operations never run in this process.
    pub any_rsa: bool,
    /// Whether it can make Digital signatures: a key of it that may sign, isn't revoked, isn't
    /// of an algorithm no longer safe, and has its secret part here.
    pub can_sign: bool,
    /// The algorithm of the key it would sign with (the first that can): whether it may be
    /// used here. `None` when it can't sign.
    pub signing_kind: Option<SigningKind>,
}

/// What kind of key signs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigningKind {
    Rsa,
    /// EdDSA: Ed25519 (either way of writing it) or Ed448.
    EdDsa,
    Ecdsa,
    /// Any other (DSA, or one not known).
    Other,
}

impl SigningKind {
    fn of(algorithm: pgp::crypto::public_key::PublicKeyAlgorithm) -> SigningKind {
        use pgp::crypto::public_key::PublicKeyAlgorithm as A;
        match algorithm {
            A::RSA | A::RSASign | A::RSAEncrypt => SigningKind::Rsa,
            A::EdDSALegacy | A::Ed25519 | A::Ed448 => SigningKind::EdDsa,
            A::ECDSA => SigningKind::Ecdsa,
            _ => SigningKind::Other,
        }
    }
}

/// Reads the transferable secret key in `bytes`: armoured (`-----BEGIN PGP PRIVATE KEY
/// BLOCK-----`) or binary. [`Error::Unreadable`] when there is no secret key, its
/// self-signatures don't check, a secret part or public subkey of it can't be read or is bound by
/// no signature, or a signature of it can't be read or is a revocation by it that doesn't check;
/// [`Error::TooLarge`] past the size of any key or past [`MAX_SECRET_PARTS`];
/// [`Error::SeveralKeys`] when the file holds more than one key (two armour blocks, two secret
/// key packets, or anything after the key's packets): the whole file is what is kept, so the
/// key checked must be all there is in it. A revocation by another key, one the key names as its
/// Revocation Key included, is passed over (see [`PublicKey`]).
pub fn read(bytes: &[u8]) -> Result<SecretKeyInfo, Error> {
    if bytes.windows(15).filter(|w| *w == b"-----BEGIN PGP ").nth(1).is_some() {
        return Err(Error::SeveralKeys);
    }
    let block = match armour::blocks(bytes, Kind::PrivateKey, 1, MAX_KEY_BYTES).into_iter().next() {
        Some(block) => block,
        None if bytes.len() > MAX_KEY_BYTES => return Err(Error::TooLarge),
        None => bytes.to_vec(),
    };
    let (tags, end) = packets(&block, MAX_PACKETS.saturating_add(1));
    if tags.len() > MAX_PACKETS || tags.first() != Some(&SECRET_KEY) {
        return Err(Error::Unreadable);
    }
    if tags.iter().filter(|t| **t == SECRET_KEY).count() > 1 || end != block.len() || more_after_the_key(&tags) {
        return Err(Error::SeveralKeys);
    }
    let parts = tags.iter().filter(|t| matches!(**t, SECRET_KEY | SECRET_SUBKEY)).count();
    if parts > MAX_SECRET_PARTS {
        return Err(Error::TooLarge);
    }
    let parsed = crate::guard(|| SignedSecretKey::from_bytes_many(block.as_slice()).map(|mut it| (it.next(), it.next().is_some())));
    let key = match parsed {
        Some(Ok((Some(Ok(key)), false))) => key,
        Some(Ok((Some(Ok(_)), true))) => return Err(Error::SeveralKeys),
        _ => return Err(Error::Unreadable),
    };
    // rPGP leaves out a packet cut short or of a kind it doesn't read. A secret part left out was
    // never examined, and the whole file is what is kept: nothing can be said of its protection.
    // A public subkey is left out with the signatures after it, which may revoke a subkey.
    let public_subkeys = tags.iter().filter(|t| **t == PUBLIC_SUBKEY).count();
    if key.secret_subkeys.len().saturating_add(1) != parts || key.public_subkeys.len() != public_subkeys {
        return Err(Error::Unreadable);
    }
    let signatures = tags.iter().filter(|t| **t == SIGNATURE).count();
    if crate::guard(|| revocation_left_out(&block, signatures, &key)).unwrap_or(true) {
        return Err(Error::Unreadable);
    }
    crate::guard(|| info(&key)).flatten().ok_or(Error::Unreadable)
}

/// Whether one of the `signatures` signature packets of `block` may be a revocation by `key` that
/// doesn't count in what rPGP read: one that can't be read or is malformed, or one by the key
/// itself that doesn't check for the part it follows (RFC 9580 §10.2 gives each its place). A
/// signature of an unknown version is passed over: a key makes signatures of its own version.
fn revocation_left_out(block: &[u8], signatures: usize, key: &SignedSecretKey) -> bool {
    use SignatureType::{CertRevocation, KeyRevocation, SubkeyRevocation};
    let primary = key.primary_key.public_key();
    let (mut read, mut revocations) = (0usize, 0usize);
    for packet in PacketParser::new(block) {
        let Ok(Packet::Signature(sig)) = packet else { continue };
        if malformed(&sig) {
            return true;
        }
        read = read.saturating_add(1);
        if matches!(sig.typ(), Some(KeyRevocation | SubkeyRevocation | CertRevocation)) && is_self(&sig, primary) {
            revocations = revocations.saturating_add(1);
        }
    }
    // (A key with more revocations than are checked is refused in any case.)
    if read != signatures || revocations > MAX_REVOCATION_CHECKS {
        return true;
    }
    fn count(sigs: &[Signature], typ: SignatureType, checks: impl Fn(&Signature) -> bool) -> usize {
        sigs.iter().filter(|s| s.typ() == Some(typ) && checks(s)).count()
    }
    let own = |s: &Signature| is_self(s, primary) && usable_revocation(s);
    let details = &key.details;
    let mut counted = count(&details.revocation_signatures, KeyRevocation, |s| own(s) && s.verify_key(primary).is_ok());
    // One after the primary key revokes a signature on the key alone (§5.2.1.15): it says nothing
    // of what the key can do, and isn't checked.
    counted += count(&details.direct_signatures, CertRevocation, |s| is_self(s, primary));
    for user in &details.users {
        counted += count(&user.signatures, CertRevocation, |s| own(s) && s.verify_certification(primary, Tag::UserId, &user.id).is_ok());
    }
    for attribute in &details.user_attributes {
        let checks = |s: &Signature| own(s) && s.verify_certification(primary, Tag::UserAttribute, &attribute.attr).is_ok();
        counted += count(&attribute.signatures, CertRevocation, checks);
    }
    for sub in &key.secret_subkeys {
        counted += count(&sub.signatures, SubkeyRevocation, |s| own(s) && s.verify_subkey_binding(primary, sub.key.public_key()).is_ok());
    }
    for sub in &key.public_subkeys {
        counted += count(&sub.signatures, SubkeyRevocation, |s| own(s) && s.verify_subkey_binding(primary, &sub.key).is_ok());
    }
    counted != revocations
}

/// Whether the packets `tags`, a secret key's first, have anything after the point where rPGP
/// ends the key: at a packet that is no part of one, or a User ID or attribute after a subkey
/// (RFC 9580 §10.2). It passes over the rest, where a signature may be a revocation. Trust
/// packets, which old key rings have, end a key too, and may be the last ones.
fn more_after_the_key(tags: &[u8]) -> bool {
    let (mut subkeys, mut ended) = (false, false);
    for tag in tags {
        match *tag {
            // Passed over wherever it is (§4.3: an unknown one from 40 on isn't critical).
            MARKER | PADDING | 40.. => {}
            TRUST => ended = true,
            _ if ended => return true,
            SECRET_SUBKEY | PUBLIC_SUBKEY => subkeys = true,
            SECRET_KEY | SIGNATURE => {}
            USER_ID | USER_ATTRIBUTE if !subkeys => {}
            _ => return true,
        }
    }
    false
}

fn info(key: &SignedSecretKey) -> Option<SecretKeyInfo> {
    let public = PublicKey::checked(key.to_public_key(), &mut Budget::new(MAX_CHECKS_PER_CALL))?;
    let encrypted = key.primary_key.secret_params().is_encrypted() && key.secret_subkeys.iter().all(|s| s.key.secret_params().is_encrypted());
    let any_rsa = SigningKind::of(key.primary_key.algorithm()) == SigningKind::Rsa
        || key.secret_subkeys.iter().any(|s| SigningKind::of(s.key.algorithm()) == SigningKind::Rsa);
    // (An RSA key is refused whatever its passphrase: its secret parts are never decrypted here.)
    let protected = encrypted && (any_rsa || !opens_without_passphrase(key));
    let mut secret: Vec<Fingerprint> = vec![Fingerprint::of(&key.primary_key.fingerprint())];
    secret.extend(key.secret_subkeys.iter().map(|s| Fingerprint::of(&s.key.fingerprint())));
    // A revoked primary key undoes its subkeys too.
    let mut signers = public.signing.iter().filter(|s| s.may_sign && s.revoked.is_none() && s.weak.is_none() && !public.revoked());
    let signer = signers.find(|s| secret.contains(&s.fingerprint));
    let can_sign = signer.is_some();
    let signing_kind = signer.map(|s| SigningKind::of(s.algorithm));
    Some(SecretKeyInfo {
        fingerprint: public.fingerprint().clone(),
        addresses: public.addresses().to_vec(),
        public,
        protected,
        any_rsa,
        can_sign,
        signing_kind,
    })
}

/// Whether a secret part of `key` opens with an empty passphrase: its derivation and symmetric
/// decryption run (within [`MAX_ARGON2_MEMORY`] and [`MAX_ARGON2_PASSES`]; a part asking for more
/// isn't tried) and its checksum or authentication tag checks. Only for a key with no RSA part.
fn opens_without_passphrase(key: &SignedSecretKey) -> bool {
    let empty = Password::empty();
    let tried = |params: &SecretParams| matches!(params, SecretParams::Encrypted(e) if bounded(e.string_to_key_params()));
    let primary = tried(key.primary_key.secret_params()) && matches!(key.primary_key.unlock(&empty, |_, _| Ok(())), Ok(Ok(())));
    primary || key.secret_subkeys.iter().any(|s| tried(s.key.secret_params()) && matches!(s.key.unlock(&empty, |_, _| Ok(())), Ok(Ok(()))))
}

/// Whether a passphrase's derivation is cheap enough to try.
pub(crate) fn bounded(params: &S2kParams) -> bool {
    let s2k = match params {
        S2kParams::Unprotected => return false,
        S2kParams::LegacyCfb { .. } => return true,
        S2kParams::Aead { s2k, .. } | S2kParams::Cfb { s2k, .. } | S2kParams::MalleableCfb { s2k, .. } => s2k,
    };
    match s2k {
        StringToKey::Argon2 { t, m_enc, .. } => *m_enc <= MAX_ARGON2_MEMORY && *t <= MAX_ARGON2_PASSES,
        _ => true,
    }
}

/// Whether `bytes` hold OpenPGP secret key material: an armoured `PRIVATE KEY BLOCK`, or binary
/// packets among which is a secret key or subkey, after encrypted or other data too. So that a
/// secret key is never taken for a Public key to import.
pub fn holds_secret(bytes: &[u8]) -> bool {
    if bytes.windows(25).any(|w| w == b"BEGIN PGP PRIVATE KEY BLO") {
        return true;
    }
    let secret = |packets: &[u8]| packet_tags(packets, MAX_PACKETS).iter().any(|t| matches!(*t, SECRET_KEY | SECRET_SUBKEY));
    secret(bytes) || armour::blocks(bytes, Kind::PublicKey, crate::keys::MAX_KEYS_PER_BLOCK, MAX_KEY_BYTES).iter().any(|b| secret(b))
}
