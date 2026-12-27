//! Public keys: read from their bytes (armoured or not), their self-signatures checked once
//! when they are read, and kept in a [`KeyRing`] that finds them by fingerprint, key id or
//! address. A key's addresses are those of the User IDs it signed itself (RFC 9580 §5.2.1,
//! §10.1); nothing here is a web of trust: whether a key is Verified is the caller's to say.

use pgp::composed::{Deserializable, SignedKeyDetails, SignedPublicKey, SignedPublicSubKey};
use pgp::crypto::hash::HashAlgorithm;
use pgp::crypto::public_key::PublicKeyAlgorithm;
use pgp::packet::{KeyFlags, Packet, PacketParser, RevocationCode, Signature, SignatureType, SignatureVersion, Subpacket, SubpacketData};
use pgp::ser::Serialize;
use pgp::types::{KeyDetails, KeyVersion, PublicParams, SignedUser, Tag};

use crate::armour::{self, Kind};
use crate::{Error, mime};

/// How many bytes a block of Public keys may hold, decoded.
pub(crate) const MAX_KEY_BYTES: usize = 1 << 20;
/// How many keys one block (a file, an attachment) is read for.
pub(crate) const MAX_KEYS_PER_BLOCK: usize = 16;
/// How many User IDs and subkeys one key may have, each copy counted as it is read: more is not a
/// key anybody sends.
const MAX_USERS: usize = 64;
const MAX_SUBKEYS: usize = 32;
/// How long a User ID may be: a name and an address are far shorter. (User attributes, such as
/// pictures, are never checked or kept, so cost nothing.)
const MAX_USER_ID: usize = 4 * 1024;
/// How many signature checks reading one key may cost (third-party certifications are never
/// checked, so a real key needs a handful). Room for two copies of the largest key kept, merged:
/// two self-signatures for each User ID, and four with a back-signature each for each subkey.
const MAX_CHECKS: usize = 512;

#[cfg(not(test))]
pub(super) fn max_checks() -> usize {
    MAX_CHECKS
}

#[cfg(test)]
std::thread_local! {
    static TEST_MAX_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_CHECKS) };
}

#[cfg(test)]
pub(super) fn max_checks() -> usize {
    TEST_MAX_CHECKS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(super) fn with_max_checks<T>(limit: usize, run: impl FnOnce() -> T) -> T {
    struct Restore(usize);

    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_MAX_CHECKS.with(|value| value.set(self.0));
        }
    }

    let _restore = Restore(TEST_MAX_CHECKS.with(|value| value.replace(limit)));
    run()
}

/// How many packets one block is read for before it is given up on.
const MAX_PACKETS: usize = 4_096;
/// The packet tags of a Public key (RFC 9580 §5.5.1.1), of the other packets of a key, and of
/// those that are passed over in one (§5).
const PUBLIC_KEY: u8 = 6;
pub(crate) const SIGNATURE: u8 = 2;
pub(crate) const MARKER: u8 = 10;
pub(crate) const USER_ID: u8 = 13;
pub(crate) const PUBLIC_SUBKEY: u8 = 14;
pub(crate) const USER_ATTRIBUTE: u8 = 17;
pub(crate) const PADDING: u8 = 21;

/// A key's fingerprint (RFC 9580 §5.5.4): 20 bytes for a version 4 key, 32 for version 6.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint(Vec<u8>);

impl Fingerprint {
    /// The fingerprint written as hexadecimal digits (spaces and a `0x` in front allowed).
    pub fn from_hex(text: &str) -> Option<Fingerprint> {
        let text = text.trim();
        let text = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(text);
        let digits: Vec<u32> = text.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16)).collect::<Option<_>>()?;
        if !matches!(digits.len(), 40 | 64) {
            return None;
        }
        Some(Fingerprint(digits.chunks(2).map(|p| p.iter().fold(0u8, |acc, d| (acc << 4) | (*d as u8))).collect()))
    }

    /// The fingerprint's bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Upper-case hexadecimal, no spaces: what [`Fingerprint::from_hex`] reads back.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02X}")).collect()
    }

    /// Upper-case hexadecimal in groups of four, for an owner to compare by eye.
    pub fn grouped(&self) -> String {
        let hex = self.to_hex();
        let groups: Vec<&str> = (0..hex.len()).step_by(4).filter_map(|i| hex.get(i..i.saturating_add(4).min(hex.len()))).collect();
        groups.join(" ")
    }

    pub(crate) fn of(fp: &pgp::types::Fingerprint) -> Fingerprint {
        Fingerprint(fp.as_bytes().to_vec())
    }
}

impl std::fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// A key id (RFC 9580 §5.5.4): eight bytes that a signature names its signer by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyId(pub [u8; 8]);

impl KeyId {
    /// Upper-case hexadecimal, sixteen digits.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02X}")).collect()
    }

    pub(crate) fn of(id: &pgp::types::KeyId) -> KeyId {
        let mut bytes = [0u8; 8];
        for (to, from) in bytes.iter_mut().zip(id.as_ref()) {
            *to = *from;
        }
        KeyId(bytes)
    }
}

impl std::fmt::Display for KeyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// A public-key algorithm's name, as an owner may see it in the details.
pub(crate) fn algorithm_name(algorithm: PublicKeyAlgorithm) -> &'static str {
    match algorithm {
        PublicKeyAlgorithm::RSA | PublicKeyAlgorithm::RSASign | PublicKeyAlgorithm::RSAEncrypt => "RSA",
        PublicKeyAlgorithm::DSA => "DSA",
        PublicKeyAlgorithm::ECDSA => "ECDSA",
        PublicKeyAlgorithm::EdDSALegacy => "EdDSA",
        PublicKeyAlgorithm::Ed25519 => "Ed25519",
        PublicKeyAlgorithm::Ed448 => "Ed448",
        PublicKeyAlgorithm::ECDH => "ECDH",
        PublicKeyAlgorithm::X25519 => "X25519",
        PublicKeyAlgorithm::X448 => "X448",
        PublicKeyAlgorithm::Elgamal | PublicKeyAlgorithm::ElgamalEncrypt => "Elgamal",
        _ => "unknown",
    }
}

/// A hash algorithm's name, as an owner may see it in the details.
pub(crate) fn hash_name(hash: HashAlgorithm) -> &'static str {
    match hash {
        HashAlgorithm::Md5 => "MD5",
        HashAlgorithm::Sha1 => "SHA-1",
        HashAlgorithm::Ripemd160 => "RIPEMD-160",
        HashAlgorithm::Sha224 => "SHA-224",
        HashAlgorithm::Sha256 => "SHA-256",
        HashAlgorithm::Sha384 => "SHA-384",
        HashAlgorithm::Sha512 => "SHA-512",
        HashAlgorithm::Sha3_256 => "SHA3-256",
        HashAlgorithm::Sha3_512 => "SHA3-512",
        _ => "unknown",
    }
}

/// Hashes no longer safe for a signature: MD5, SHA-1 and RIPEMD-160 (RFC 9580 §9.5).
pub(crate) fn is_weak(hash: HashAlgorithm) -> bool {
    matches!(hash, HashAlgorithm::Md5 | HashAlgorithm::Sha1 | HashAlgorithm::Ripemd160)
}

/// Why a key may not be trusted to make a Digital signature at all, whatever its signature
/// says: DSA, and RSA under 2048 bits (RFC 9580 §12.4, §12.5).
pub(crate) fn weak_key(key: &impl KeyDetails) -> Option<&'static str> {
    match key.public_params() {
        PublicParams::DSA(_) => Some("DSA"),
        PublicParams::RSA(params) => {
            // An MPI starts with its length in bits (RFC 9580 §3.2): n comes first.
            let bytes = params.to_bytes().unwrap_or_default();
            let bits = u16::from_be_bytes([bytes.first().copied().unwrap_or(0), bytes.get(1).copied().unwrap_or(0)]);
            (bits < 2048).then_some("RSA under 2048 bits")
        }
        _ => None,
    }
}

/// A revocation of a key or subkey (RFC 9580 §5.2.3.31): a hard one (compromised, or no reason
/// a reader knows) undoes every signature the key made; a soft one (superseded, retired) only
/// those made at or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Revoked {
    pub(crate) hard: bool,
    pub(crate) at: u64,
}

impl Revoked {
    fn of(sig: &Signature) -> Revoked {
        let soft = matches!(sig.revocation_reason_code(), Some(RevocationCode::KeySuperseded | RevocationCode::KeyRetired));
        Revoked { hard: !soft, at: u64::from(created(sig)) }
    }

    /// Whether it undoes a signature made at `when` (`None`: unknown, so yes).
    pub(crate) fn covers(&self, when: Option<u64>) -> bool {
        self.hard || when.is_none_or(|t| t >= self.at)
    }
}

/// One key of a [`PublicKey`] that may make Digital signatures: the primary key or a subkey.
#[derive(Clone, Debug)]
pub(crate) struct Signing {
    /// `None` for the primary key, else the subkey's place in the key.
    pub(crate) subkey: Option<usize>,
    pub(crate) fingerprint: Fingerprint,
    pub(crate) key_id: KeyId,
    pub(crate) version: KeyVersion,
    pub(crate) algorithm: PublicKeyAlgorithm,
    pub(crate) created: u32,
    /// When it stops being valid, in seconds since 1970 (its own expiry, or that of the
    /// self-signature that binds it); `None` when never.
    pub(crate) expires: Option<u64>,
    /// Its own revocation; a subkey is also undone by the primary key's.
    pub(crate) revoked: Option<Revoked>,
    /// Whether its self-signature lets it sign (subkeys say so; a primary key that says nothing
    /// may, as RFC 9580 §5.2.3.29 leaves it).
    pub(crate) may_sign: bool,
    /// Why it isn't strong enough to be trusted, if it isn't.
    pub(crate) weak: Option<&'static str>,
}

impl Signing {
    /// Whether it was valid at `when`: not before it was made, not after it expired.
    pub(crate) fn expired_at(&self, when: u64) -> bool {
        self.expires.is_some_and(|end| when >= end)
    }
}

/// A Public key (an OpenPGP certificate, RFC 9580 §10.1) whose self-signatures check.
///
/// Only revocations made by the key itself are read. A key may name another one that can revoke
/// it (a Revocation Key, deprecated: RFC 9580 §5.2.3.23); a revocation made by that other key is
/// passed over, and [`PublicKey::revoked`] stays false.
#[derive(Clone, Debug)]
pub struct PublicKey {
    key: SignedPublicKey,
    fingerprint: Fingerprint,
    addresses: Vec<String>,
    /// For each address, when its User ID's self-signature stops being valid.
    address_until: Vec<Option<u64>>,
    /// The primary key first, then each subkey that may sign.
    pub(crate) signing: Vec<Signing>,
}

/// How many signature checks one call that reads keys may cost in all ([`PublicKey::parse`],
/// [`crate::keys_in_message`]).
pub(crate) const MAX_CHECKS_PER_CALL: usize = 1_024;
/// How many revocations of one key are checked: never cut short; a key with more is refused.
/// Room for two of each part of two merged copies of the largest key kept.
pub(crate) const MAX_REVOCATION_CHECKS: usize = 256;

/// How many signature checks some reading may cost.
pub(crate) struct Budget {
    left: usize,
    /// A check was wanted and refused.
    pub(crate) starved: bool,
}

impl Budget {
    pub(crate) fn new(left: usize) -> Budget {
        Budget { left, starved: false }
    }

    /// Whether one more check may be made, counting it.
    fn spend(&mut self) -> bool {
        if self.left == 0 {
            self.starved = true;
            return false;
        }
        self.left -= 1;
        true
    }
}

impl PublicKey {
    /// Every Public key in `bytes`: armoured (`-----BEGIN PGP PUBLIC KEY BLOCK-----`, as many
    /// blocks as there are) or binary, at most 16 in all. A key whose self-signatures don't
    /// check, of a version before 4, or larger than a key anybody sends, is left out. So is one
    /// with a malformed revocation, or with one after a packet that ends the key (a trust packet, or
    /// a User ID after a subkey), unless another revocation that checks revokes the whole key.
    /// [`Error::Unreadable`] when no key at all could be read.
    pub fn parse(bytes: &[u8]) -> Result<Vec<PublicKey>, Error> {
        Self::parse_with(bytes, &mut Budget::new(MAX_CHECKS_PER_CALL))
    }

    pub(crate) fn parse_with(bytes: &[u8], total: &mut Budget) -> Result<Vec<PublicKey>, Error> {
        let mut out = Vec::new();
        let blocks = armour::blocks(bytes, Kind::PublicKey, MAX_KEYS_PER_BLOCK, MAX_KEY_BYTES);
        if blocks.is_empty() {
            if bytes.len() > MAX_KEY_BYTES {
                return Err(Error::TooLarge);
            }
            out.extend(Self::binary(bytes, MAX_KEYS_PER_BLOCK, total));
        } else {
            for block in blocks {
                let room = MAX_KEYS_PER_BLOCK.saturating_sub(out.len());
                if room == 0 {
                    break;
                }
                out.extend(Self::binary(&block, room, total));
            }
        }
        if out.is_empty() { Err(Error::Unreadable) } else { Ok(out) }
    }

    /// At most `room` keys in binary packets.
    pub(crate) fn binary(bytes: &[u8], room: usize, total: &mut Budget) -> Vec<PublicKey> {
        if room == 0 || !few_packets(bytes) {
            return Vec::new();
        }
        // Each key is read by itself, so that nothing wrong with one of them touches another.
        let read = |block: &[u8]| {
            let key = crate::guard(|| SignedPublicKey::from_bytes(block))?.ok()?;
            let left_out = crate::guard(|| revocation_left_out(block, &key.primary_key)).unwrap_or(true);
            Some((key, left_out))
        };
        let checked = |(key, left_out): (SignedPublicKey, bool)| {
            let key = crate::guard(|| PublicKey::checked(key, total)).flatten()?;
            // Without a revocation that isn't read, a key would look better than it is, unless
            // another one that is read revokes all of it.
            (!left_out || key.revoked()).then_some(key)
        };
        key_blocks(bytes).into_iter().filter_map(read).take(room).filter_map(checked).collect()
    }

    /// The key, once its self-signatures check: its addresses from the User IDs it certified,
    /// its revocations, and the keys of it that may sign. `None` when it is no key to trust:
    /// nothing certifies it, it is too large, its version is before 4, or a budget ran out
    /// before all of it was checked. What is kept of it is what checked and is used: for the
    /// key, each User ID and each subkey, its newest self-signature and its strongest
    /// revocation; nothing that anybody but the key's owner could have added, but the issuer that
    /// each signature names ([`trimmed`]). A subkey whose newest
    /// self-signature lacks its signature back to the primary key also keeps another one that has
    /// it. A User ID or subkey that is there more than once is kept once, with what the signatures
    /// on all its copies say.
    pub(crate) fn checked(key: SignedPublicKey, total: &mut Budget) -> Option<PublicKey> {
        if !matches!(key.primary_key.version(), KeyVersion::V4 | KeyVersion::V6)
            || key.details.users.len() > MAX_USERS
            || key.public_subkeys.len() > MAX_SUBKEYS
        {
            return None;
        }
        let primary = &key.primary_key;
        let mut local = Budget::new(max_checks());
        let mut revocations = Budget::new(MAX_REVOCATION_CHECKS);
        let spend = |budget: &mut Budget, total: &mut Budget| budget.spend() && total.spend();

        // Revocations first, on a budget of their own, so that none is ever left unchecked.
        let mut key_revocation: Option<&Signature> = None;
        for sig in key.details.revocation_signatures.iter().chain(&key.details.direct_signatures) {
            if sig.typ() == Some(SignatureType::KeyRevocation)
                && usable_revocation(sig)
                && is_self(sig, primary)
                && spend(&mut revocations, total)
                && sig.verify_key(primary).is_ok()
            {
                key_revocation = stronger(key_revocation, sig);
            }
        }

        // The newest valid self-signature on the key or one of its User IDs: its key flags and
        // expiry are the primary key's (RFC 9580 §5.2.3.10, §10.1.1).
        let mut newest: Option<&Signature> = None;
        let mut direct: Option<&Signature> = None;
        for sig in &key.details.direct_signatures {
            if sig.typ() == Some(SignatureType::Key)
                && usable(sig)
                && is_self(sig, primary)
                && spend(&mut local, total)
                && sig.verify_key(primary).is_ok()
            {
                consider(sig, &mut direct);
            }
        }
        if let Some(sig) = direct {
            consider(sig, &mut newest);
        }
        let keep = |sig: &Signature| trimmed(sig, primary, None);
        let (mut addresses, mut address_until, mut users) = (Vec::new(), Vec::new(), Vec::new());
        for (id, user, signatures) in each_once(key.details.users.iter(), |u| u.id.id(), |u| &u.signatures) {
            // Every check of a User ID hashes all of it: a longer one than anybody's is left
            // out with its signatures, unhashed.
            if id.len() > MAX_USER_ID {
                continue;
            }
            let mut certified: Option<&Signature> = None;
            let mut user_revocation: Option<&Signature> = None;
            for sig in signatures {
                let Some(typ) = sig.typ() else { continue };
                if !is_self(sig, primary) {
                    continue;
                }
                if typ == SignatureType::CertRevocation {
                    if usable_revocation(sig) && spend(&mut revocations, total) && sig.verify_certification(primary, Tag::UserId, &user.id).is_ok() {
                        consider(sig, &mut user_revocation);
                    }
                    continue;
                }
                let certification =
                    matches!(typ, SignatureType::CertGeneric | SignatureType::CertPersona | SignatureType::CertCasual | SignatureType::CertPositive);
                if certification && usable(sig) && spend(&mut local, total) && sig.verify_certification(primary, Tag::UserId, &user.id).is_ok() {
                    consider(sig, &mut certified);
                }
            }
            if certified.is_some() || user_revocation.is_some() {
                users.push(SignedUser::new(user.id.clone(), certified.into_iter().chain(user_revocation).map(keep).collect()));
            }
            let Some(cert) = certified else { continue };
            consider(cert, &mut newest);
            // RFC 9580 §5.2.3.31: the newest self-signature on a User ID is what holds, so a
            // certification after its revocation takes it back (one at the same second doesn't).
            let revoked = user_revocation.is_some_and(|r| created(r) >= created(cert));
            let address = mime::address(&String::from_utf8_lossy(id));
            if revoked || address.is_empty() {
                continue;
            }
            // Two User IDs may hold one address: it is the key's for as long as either says so.
            let until = signature_until(cert);
            match addresses.iter().position(|a| *a == address).and_then(|i| address_until.get_mut(i)) {
                Some(held) => *held = later(*held, until),
                None => {
                    addresses.push(address);
                    address_until.push(until);
                }
            }
        }
        let newest = newest?;
        let primary_created = primary.created_at().as_secs();
        let mut signing = vec![Signing {
            subkey: None,
            fingerprint: Fingerprint::of(&primary.fingerprint()),
            key_id: KeyId::of(&primary.legacy_key_id()),
            version: primary.version(),
            algorithm: primary.algorithm(),
            created: primary_created,
            expires: earlier(expiry(primary_created, newest), signature_until(newest)),
            revoked: key_revocation.map(Revoked::of),
            may_sign: flags(newest).is_none_or(|f| f.sign()),
            weak: weak_key(primary),
        }];
        let mut subkeys = Vec::new();
        let known = key.public_subkeys.iter().filter(|s| matches!(s.key.version(), KeyVersion::V4 | KeyVersion::V6));
        for (fingerprint, sub, signatures) in each_once(known, |s| Fingerprint::of(&s.key.fingerprint()), |s| &s.signatures) {
            let mut bindings: Vec<&Signature> = Vec::new();
            let mut sub_revocation: Option<&Signature> = None;
            for sig in signatures {
                if !is_self(sig, primary) {
                    continue;
                }
                let checks = |budget: &mut Budget, total: &mut Budget| spend(budget, total) && sig.verify_subkey_binding(primary, &sub.key).is_ok();
                match sig.typ() {
                    Some(SignatureType::SubkeyRevocation) if usable_revocation(sig) && checks(&mut revocations, total) => {
                        sub_revocation = stronger(sub_revocation, sig);
                    }
                    Some(SignatureType::SubkeyBinding) if usable(sig) && checks(&mut local, total) => bindings.push(sig),
                    _ => {}
                }
            }
            // The newest binding says when the subkey ends and whether it signs. Of those of one
            // second it is one that doesn't let the subkey sign, then the one that ends first,
            // whatever order they come in, and of equal ones the first, so that a copy never pushes
            // out what the ring holds.
            let sub_created = sub.key.created_at().as_secs();
            let until = |binding: &Signature| earlier(expiry(sub_created, binding), signature_until(binding));
            let signs = |binding: &Signature| flags(binding).is_some_and(|f| f.sign());
            let rank = |binding: &Signature| (std::cmp::Reverse(created(binding)), signs(binding), until(binding).unwrap_or(u64::MAX));
            bindings.sort_by_cached_key(|binding| rank(binding));
            let Some(latest) = bindings.first().copied() else {
                // Its revocation is kept: it counts for a copy of the key that binds the subkey.
                subkeys.extend(sub_revocation.map(|sig| SignedPublicSubKey::new(sub.key.clone(), vec![keep(sig)])));
                continue;
            };
            // A subkey that signs must sign back that it belongs to this key (§5.2.1): else
            // anybody's key could claim somebody else's subkey. That signature names the two keys
            // and nothing of the binding it is in, and it may be where anybody can take it away
            // from a copy, so any binding may bring it. One that isn't as good as the newest is
            // kept for it alone, also when the newest doesn't let the subkey sign: a later one may.
            let backed = bindings.iter().copied().find(|binding| {
                binding
                    .embedded_signature()
                    .is_some_and(|back| usable(back) && spend(&mut local, total) && back.verify_primary_key_binding(&sub.key, primary).is_ok())
            });
            let (binding, other) = match backed {
                Some(backed) if rank(backed) == rank(latest) => (backed, None),
                backed => (latest, backed),
            };
            let place = subkeys.len();
            let back = backed.and_then(Signature::embedded_signature).map(|back| trimmed(back, &sub.key, None));
            // (The one with the signature back is the other, when there is one.)
            let kept = match other {
                Some(other) => [Some(keep(binding)), Some(trimmed(other, primary, back)), sub_revocation.map(keep)],
                None => [Some(trimmed(binding, primary, back)), None, sub_revocation.map(keep)],
            };
            let kept = kept.into_iter().flatten().collect();
            subkeys.push(SignedPublicSubKey::new(sub.key.clone(), kept));
            if !signs(binding) {
                continue;
            }
            signing.push(Signing {
                subkey: Some(place),
                fingerprint,
                key_id: KeyId::of(&sub.key.legacy_key_id()),
                version: sub.key.version(),
                algorithm: sub.key.algorithm(),
                created: sub_created,
                expires: until(binding),
                revoked: sub_revocation.map(Revoked::of),
                may_sign: backed.is_some(),
                weak: weak_key(&sub.key),
            });
        }
        // A revocation that couldn't be checked, or a key not checked whole, is no key at all:
        // never a key with a part of it left out.
        if revocations.starved || local.starved || total.starved {
            return None;
        }
        let details =
            SignedKeyDetails::new(key_revocation.map(keep).into_iter().collect(), direct.map(keep).into_iter().collect(), users, Vec::new());
        let kept = SignedPublicKey::new(key.primary_key.clone(), details, subkeys);
        Some(PublicKey { fingerprint: Fingerprint::of(&key.fingerprint()), key: kept, addresses, address_until, signing })
    }

    /// The primary key's fingerprint: what the owner compares, and marks Verified.
    pub fn fingerprint(&self) -> &Fingerprint {
        &self.fingerprint
    }

    /// The primary key's key id.
    pub fn key_id(&self) -> KeyId {
        KeyId::of(&self.key.primary_key.legacy_key_id())
    }

    /// The addresses of the User IDs the key certified itself (lower case), in its order.
    pub fn addresses(&self) -> &[String] {
        &self.addresses
    }

    /// Whether `address` (an address, or a From field's value) is one of the key's own.
    pub fn has_address(&self, address: &str) -> bool {
        let address = mime::address(address);
        !address.is_empty() && self.addresses.contains(&address)
    }

    /// Whether `address` was one of the key's own at `when`: its self-signature hadn't expired.
    pub(crate) fn has_address_at(&self, address: &str, when: u64) -> bool {
        let address = mime::address(address);
        !address.is_empty() && self.addresses.iter().zip(&self.address_until).any(|(a, until)| *a == address && until.is_none_or(|end| when < end))
    }

    /// When the primary key was made, in seconds since 1970.
    pub fn created(&self) -> u64 {
        u64::from(self.key.primary_key.created_at().as_secs())
    }

    /// The primary key's algorithm, by name ("RSA", "Ed25519", …).
    pub fn algorithm(&self) -> &'static str {
        algorithm_name(self.key.primary_key.algorithm())
    }

    /// Whether the key's owner revoked it with the key itself. A revocation by a Revocation Key
    /// isn't told (see [`PublicKey`]).
    pub fn revoked(&self) -> bool {
        self.primary().is_some_and(|s| s.revoked.is_some())
    }

    /// When the primary key stops being valid, in seconds since 1970; `None` when never.
    pub fn expires(&self) -> Option<u64> {
        self.primary().and_then(|s| s.expires)
    }

    pub(crate) fn primary(&self) -> Option<&Signing> {
        self.signing.first()
    }

    /// The key as binary OpenPGP packets, to be kept and read back with [`PublicKey::parse`].
    pub fn to_bytes(&self) -> Vec<u8> {
        self.key.to_bytes().unwrap_or_default()
    }

    pub(crate) fn inner(&self) -> &SignedPublicKey {
        &self.key
    }
}

/// Each of a key's `parts` (its User IDs or its subkeys) once, by the `name` that tells one from
/// another: that name, the first copy, and the signatures of every copy. So a revocation on one
/// copy counts for the part, and copies take no room from the key's other parts.
fn each_once<'a, T, N: PartialEq>(
    parts: impl Iterator<Item = &'a T>,
    name: impl Fn(&'a T) -> N,
    signatures: impl Fn(&'a T) -> &'a [Signature],
) -> Vec<(N, &'a T, Vec<&'a Signature>)> {
    let mut each: Vec<(N, &'a T, Vec<&'a Signature>)> = Vec::new();
    for part in parts {
        let this = name(part);
        match each.iter_mut().find(|(n, _, _)| *n == this) {
            Some((_, _, all)) => all.extend(signatures(part)),
            None => each.push((this, part, signatures(part).iter().collect())),
        }
    }
    each
}

/// The packets of each Public key in `bytes`: from its primary key's up to the next one's.
fn key_blocks(bytes: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = walk(bytes, MAX_PACKETS, false).0.into_iter().filter(|(tag, _)| *tag == PUBLIC_KEY).map(|(_, at)| at).collect();
    let ends = starts.iter().copied().skip(1).chain([bytes.len()]);
    starts.iter().copied().zip(ends).filter_map(|(start, end)| bytes.get(start..end)).collect()
}

/// Checks whether the parsed public key omits a revocation from `block`. The scan looks for
/// malformed revocations and, after the key ends, usable revocations that name `primary` as
/// their issuer. A trust packet or an out-of-order packet can end the key (RFC 9580 §10.1).
/// The scan skips revocations after a user attribute or an unreadable subkey, except for
/// whole-key revocations after the key ends. It also skips a signature packet cut short at
/// the end of the block.
fn revocation_left_out(block: &[u8], primary: &impl KeyDetails) -> bool {
    use SignatureType::{CertRevocation, KeyRevocation, SubkeyRevocation};
    let (mut subkeys, mut counts, mut ended) = (false, true, false);
    let (found, end) = walk(block, MAX_PACKETS, false);
    let last = found.last().copied();
    for ((tag, at), packet) in found.into_iter().zip(PacketParser::new(block)).skip(1) {
        let revokes = || match signature_type(block, at) {
            Some(KeyRevocation) => counts || ended,
            Some(SubkeyRevocation | CertRevocation) => counts,
            _ => false,
        };
        let unread = |sig: &Signature| malformed(sig) || (ended && usable_revocation(sig) && is_self(sig, primary));
        match (tag, packet) {
            (SIGNATURE, Ok(Packet::Signature(sig))) if revokes() && unread(&sig) => return true,
            // A complete signature packet with an unreadable body counts. A packet cut short at the end of the block is skipped.
            (SIGNATURE, Err(_)) if (end <= block.len() || last != Some((tag, at))) && revokes() => return true,
            // All but a signature are passed over wherever they are (§4.3 for those from 40 on).
            (SIGNATURE | MARKER | PADDING | 40.., _) => {}
            (USER_ID | USER_ATTRIBUTE, _) => (ended, counts) = (ended || subkeys, tag == USER_ID),
            (PUBLIC_SUBKEY, packet) => (subkeys, counts) = (true, packet.is_ok()),
            _ => ended = true,
        }
    }
    false
}

/// The type of the signature whose packet starts at `at`, which rPGP doesn't tell of a malformed
/// one: the octet after its version, or in versions 2 and 3 the one after the length that follows
/// the version (RFC 9580 §5.2.2, §5.2.3).
fn signature_type(bytes: &[u8], at: usize) -> Option<SignatureType> {
    let tag = *bytes.get(at)?;
    let mut body = at.saturating_add(1);
    let length = if tag & 0x40 != 0 { new_length(bytes, &mut body) } else { old_length(tag, bytes, &mut body) };
    let end = match length {
        Length::Fixed(length) => body.saturating_add(length).min(bytes.len()),
        _ => bytes.len(),
    };
    let body = bytes.get(body..end)?;
    let before = if matches!(body.first()?, 2 | 3) { 2 } else { 1 };
    body.get(before).map(|typ| SignatureType::from(*typ))
}

/// The later of two times something ends, `None` being never.
fn later(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a.zip(b).map(|(a, b)| a.max(b))
}

/// `sig`, a signature by `signer`, as it is kept. Its unhashed area isn't signed, so anybody can
/// fill it in a copy of the key: of what is there, only what names `signer` as the issuer stays,
/// and `back`, a subkey's signature back to the primary key, when the hashed area has none.
fn trimmed(sig: &Signature, signer: &impl KeyDetails, back: Option<Signature>) -> Signature {
    let (Some(config), Some(hash), Some(signature)) = (sig.config(), sig.signed_hash_value(), sig.signature()) else {
        return sig.clone();
    };
    let unhashed = |wanted: &dyn Fn(&SubpacketData) -> bool| config.unhashed_subpackets.iter().find(|p| wanted(&p.data)).cloned();
    let key_id = unhashed(&|data| matches!(data, SubpacketData::IssuerKeyId(id) if *id == signer.legacy_key_id()));
    let fingerprint = unhashed(&|data| matches!(data, SubpacketData::IssuerFingerprint(fp) if *fp == signer.fingerprint()));
    let back = back
        .filter(|_| !config.hashed_subpackets.iter().any(|p| matches!(p.data, SubpacketData::EmbeddedSignature(_))))
        .and_then(|back| Subpacket::regular(SubpacketData::EmbeddedSignature(Box::new(back))).ok());
    let mut config = config.clone();
    config.unhashed_subpackets = key_id.into_iter().chain(fingerprint).chain(back).collect();
    Signature::from_config(config, hash, signature.clone()).unwrap_or_else(|_| sig.clone())
}

/// The earlier of two optional times.
fn earlier(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// When a signature stops being valid by its own expiry (RFC 9580 §5.2.3.18).
fn signature_until(sig: &Signature) -> Option<u64> {
    let after = sig.signature_expiration_time()?.as_secs()?;
    Some(u64::from(created(sig)).saturating_add(u64::from(after)))
}

/// Makes `sig` the `newest` when it is at least as new.
fn consider<'a>(sig: &'a Signature, newest: &mut Option<&'a Signature>) {
    if newest.is_none_or(|n| created(sig) >= created(n)) {
        *newest = Some(sig);
    }
}

/// A signature's creation time, 0 when it has none.
fn created(sig: &Signature) -> u32 {
    sig.created().map_or(0, |t| t.as_secs())
}

/// A self-signature with a hash that may still be trusted for one: everything but MD5 (SHA-1
/// self-signatures are still on many keys, and rPGP checks SHA-1 for collision attacks), and
/// of version 4 or 6.
pub(crate) fn usable(sig: &Signature) -> bool {
    usable_revocation(sig) && matches!(sig.version(), SignatureVersion::V4 | SignatureVersion::V6)
}

/// [`usable`] for a revocation, which may be of version 2 or 3 too (RFC 9580 §5.2.2: no longer made,
/// and still read): a key without it would look better than it is.
pub(crate) fn usable_revocation(sig: &Signature) -> bool {
    sig.hash_alg().is_some_and(|h| h != HashAlgorithm::Md5)
}

/// Whether `sig` is of a version that is read and still has no fields: rPGP gives one with bytes
/// left over after its value so (malformed: RFC 9580 §5.2.5).
pub(crate) fn malformed(sig: &Signature) -> bool {
    sig.config().is_none() && matches!(sig.version(), SignatureVersion::V2 | SignatureVersion::V3 | SignatureVersion::V4 | SignatureVersion::V6)
}

/// Whether `sig` names `key` as its issuer, or names nobody (a hint only: the check decides).
pub(crate) fn is_self(sig: &Signature, key: &impl KeyDetails) -> bool {
    let (ids, fps) = (sig.issuer_key_id(), sig.issuer_fingerprint());
    (ids.is_empty() && fps.is_empty()) || ids.iter().any(|id| **id == key.legacy_key_id()) || fps.iter().any(|fp| **fp == key.fingerprint())
}

/// The key flags a self-signature states, if it states any.
fn flags(sig: &Signature) -> Option<KeyFlags> {
    sig.config()?.hashed_subpackets.iter().find_map(|p| match &p.data {
        SubpacketData::KeyFlags(flags) => Some(flags.clone()),
        _ => None,
    })
}

/// When a key made at `created` stops being valid by self-signature `sig`.
fn expiry(created: u32, sig: &Signature) -> Option<u64> {
    let after = sig.key_expiration_time()?.as_secs()?;
    Some(u64::from(created).saturating_add(u64::from(after)))
}

/// Whether `bytes` holds at most [`MAX_PACKETS`] packets, counted from their headers without
/// reading them (RFC 9580 §4.2): a cap on work for a block of many tiny packets. A packet of
/// partial or indeterminate length hides how many follow it, and none is in a key (partial ones
/// are for data only, §4.2.1.4): a block with one is over the cap.
fn few_packets(bytes: &[u8]) -> bool {
    let (tags, end) = packets(bytes, MAX_PACKETS.saturating_add(1));
    // Under the cap, the count stops at a packet's header only for such a length.
    tags.len() <= MAX_PACKETS && bytes.get(end).is_none_or(|b| b & 0x80 == 0)
}

/// The tags of the first `max` packets of `bytes` (RFC 9580 §4.2), read from their headers
/// alone, as far as a header reads. A packet of partial length counts as one, and what follows
/// its last part is read too; one of indeterminate length has all the rest as its data.
pub(crate) fn packet_tags(bytes: &[u8], max: usize) -> Vec<u8> {
    walk(bytes, max, true).0.into_iter().map(|(tag, _)| tag).collect()
}

/// The tags of the first `max` packets of `bytes`, up to the first of partial or indeterminate
/// length and with it, and where the packets read end: the length of `bytes` when they are all
/// there is, short of it when something follows that isn't a packet (or a packet of partial or
/// indeterminate length, or more than `max`), past it when the last says more than is there.
pub(crate) fn packets(bytes: &[u8], max: usize) -> (Vec<u8>, usize) {
    let (found, end) = walk(bytes, max, false);
    (found.into_iter().map(|(tag, _)| tag).collect(), end)
}

/// [`packets`], each tag with where its packet starts, reading on after a packet of partial length
/// when `through`. Each step goes forward at least a byte, whatever the lengths say.
fn walk(bytes: &[u8], max: usize, through: bool) -> (Vec<(u8, usize)>, usize) {
    let mut at = 0usize;
    let mut found = Vec::new();
    while let Some(&tag) = bytes.get(at) {
        if tag & 0x80 == 0 || found.len() >= max {
            break;
        }
        found.push((if tag & 0x40 != 0 { tag & 0x3f } else { (tag >> 2) & 0x0f }, at));
        let mut next = at.saturating_add(1);
        let mut length = if tag & 0x40 != 0 { new_length(bytes, &mut next) } else { old_length(tag, bytes, &mut next) };
        while let Length::Partial(part) = length {
            next = next.saturating_add(part);
            // The next length has to be there: without one, the packet is cut short.
            if !through || next >= bytes.len() {
                break;
            }
            length = new_length(bytes, &mut next);
        }
        let Length::Fixed(body) = length else { break };
        at = next.saturating_add(body);
    }
    (found, at)
}

/// How long a packet's body, or the next part of it, is (RFC 9580 §4.2.1, §4.2.2).
#[derive(Clone, Copy)]
enum Length {
    /// This many bytes, the last of the packet.
    Fixed(usize),
    /// This many bytes, then another length.
    Partial(usize),
    /// Up to the end of the file.
    Indeterminate,
}

/// The new format's length at `at`, which moves past it. An octet that isn't there reads as 0.
fn new_length(bytes: &[u8], at: &mut usize) -> Length {
    let octet = |o: usize| bytes.get(at.saturating_add(o)).copied().map_or(0usize, usize::from);
    let (octets, length) = match octet(0) {
        n @ 0..=191 => (1, Length::Fixed(n)),
        n @ 192..=223 => (2, Length::Fixed(((n - 192) << 8) + octet(1) + 192)),
        255 => (5, Length::Fixed((octet(1) << 24) | (octet(2) << 16) | (octet(3) << 8) | octet(4))),
        n => (1, Length::Partial(1 << (n & 0x1f))),
    };
    *at = at.saturating_add(octets);
    length
}

/// The old format's length at `at`, which moves past it, of the type `tag` says.
fn old_length(tag: u8, bytes: &[u8], at: &mut usize) -> Length {
    let octet = |o: usize| bytes.get(at.saturating_add(o)).copied().map_or(0usize, usize::from);
    let (octets, length) = match tag & 0x03 {
        0 => (1, Length::Fixed(octet(0))),
        1 => (2, Length::Fixed((octet(0) << 8) | octet(1))),
        2 => (4, Length::Fixed((octet(0) << 24) | (octet(1) << 16) | (octet(2) << 8) | octet(3))),
        _ => (0, Length::Indeterminate),
    };
    *at = at.saturating_add(octets);
    length
}

/// Of two revocations of one thing, the one that counts for more: a hard one (it undoes
/// everything), else the earlier.
fn stronger<'a>(a: Option<&'a Signature>, b: &'a Signature) -> Option<&'a Signature> {
    Some(match a {
        Some(a) if Revoked::of(a).hard => a,
        _ if Revoked::of(b).hard => b,
        Some(a) if created(a) <= created(b) => a,
        _ => b,
    })
}

/// `a`, then what of `b` isn't in it: each signature once, `a`'s first. Both are what a check
/// kept of a key (signatures its owner made, at most two of a kind for each part), so nothing
/// is cut, and no date anybody wrote decides what stays.
fn union(a: &[Signature], b: &[Signature]) -> Vec<Signature> {
    let mut all = a.to_vec();
    for sig in b {
        if !all.contains(sig) {
            all.push(sig.clone());
        }
    }
    all
}

/// Two checked copies of one certificate as one (RFC 9580 §10.1): every User ID, subkey and
/// self-signature of either, the old copy's first, so that a new copy can only add to it.
fn merge(old: &SignedPublicKey, new: &SignedPublicKey) -> SignedPublicKey {
    let mut merged = old.clone();
    merged.details.revocation_signatures = union(&old.details.revocation_signatures, &new.details.revocation_signatures);
    merged.details.direct_signatures = union(&old.details.direct_signatures, &new.details.direct_signatures);
    for user in &new.details.users {
        let users = &mut merged.details.users;
        // (By its text: a User ID packet's header may be written in two ways.)
        match users.iter().position(|u| u.id.id() == user.id.id()) {
            Some(i) => {
                if let Some(mine) = users.get_mut(i) {
                    mine.signatures = union(&mine.signatures, &user.signatures);
                }
            }
            None if users.len() < MAX_USERS => users.push(user.clone()),
            None => {}
        }
    }
    for sub in &new.public_subkeys {
        let fingerprint = sub.key.fingerprint();
        let subs = &mut merged.public_subkeys;
        match subs.iter().position(|s| s.key.fingerprint() == fingerprint) {
            Some(i) => {
                if let Some(mine) = subs.get_mut(i) {
                    mine.signatures = union(&mine.signatures, &sub.signatures);
                }
            }
            None if subs.len() < MAX_SUBKEYS => subs.push(sub.clone()),
            None => {}
        }
    }
    merged
}

/// Keeps the revocations in `key`. If `keep_certifications` is true, it also keeps the
/// certifications that take back a User ID revocation.
fn revocations_only(key: &SignedPublicKey, keep_certifications: bool) -> SignedPublicKey {
    use SignatureType::{CertCasual, CertGeneric, CertPersona, CertPositive, CertRevocation};
    let mut only = key.clone();
    only.details.direct_signatures.clear();
    only.details.users.retain_mut(|user| {
        let Some(newest) = user.signatures.iter().filter(|s| s.typ() == Some(CertRevocation)).map(created).max() else { return false };
        user.signatures.retain(|s| match s.typ() {
            Some(CertRevocation) => true,
            Some(CertCasual | CertGeneric | CertPersona | CertPositive) => keep_certifications && created(s) > newest,
            _ => false,
        });
        true
    });
    only.details.user_attributes.clear();
    for sub in &mut only.public_subkeys {
        sub.signatures.retain(|s| s.typ() == Some(SignatureType::SubkeyRevocation));
    }
    only
}

/// The Public keys the caller holds: by address, fingerprint and key id. Linear look-ups; the
/// caller decides how many keys it keeps.
#[derive(Clone, Debug, Default)]
pub struct KeyRing {
    keys: Vec<PublicKey>,
}

impl KeyRing {
    /// An empty ring.
    pub fn new() -> KeyRing {
        KeyRing::default()
    }

    /// Adds `key` and returns whether the ring changed. If the ring holds a key with the same
    /// fingerprint, this method merges the copies and checks the result. If the check fails or
    /// the result exceeds the size limit of [`PublicKey::parse`], it retries with the incoming
    /// revocations and the certifications that take them back. If that attempt fails either
    /// condition, it retries with the incoming revocations alone and accepts any checked size.
    pub fn insert(&mut self, key: PublicKey) -> bool {
        let Some(old) = self.keys.iter_mut().find(|k| k.fingerprint == key.fingerprint) else {
            self.keys.push(key);
            return true;
        };
        let recheck = |merged: SignedPublicKey| crate::guard(|| PublicKey::checked(merged, &mut Budget::new(MAX_CHECKS_PER_CALL))).flatten();
        let within_limit = |merged| recheck(merged).filter(|merged| merged.to_bytes().len() <= MAX_KEY_BYTES);
        let merged = within_limit(merge(&old.key, &key.key))
            .or_else(|| within_limit(merge(&old.key, &revocations_only(&key.key, true))))
            .or_else(|| recheck(merge(&old.key, &revocations_only(&key.key, false))));
        match merged {
            Some(merged) if merged.to_bytes() != old.to_bytes() => {
                *old = merged;
                true
            }
            _ => false,
        }
    }

    /// Every key in the ring.
    pub fn keys(&self) -> &[PublicKey] {
        &self.keys
    }

    /// The keys that have `address` (an address, or a From field's value) as one of their own.
    pub fn for_address<'a>(&'a self, address: &str) -> impl Iterator<Item = &'a PublicKey> + 'a {
        let address = mime::address(address);
        self.keys.iter().filter(move |k| !address.is_empty() && k.addresses.contains(&address))
    }

    /// The key with primary fingerprint `fingerprint`.
    pub fn get(&self, fingerprint: &Fingerprint) -> Option<&PublicKey> {
        self.keys.iter().find(|k| &k.fingerprint == fingerprint)
    }

    /// How many keys the ring holds.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the ring holds no key.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The signing keys (primary or subkey) named by fingerprint or key id.
    pub(crate) fn signers<'a>(&'a self, fps: &'a [Fingerprint], ids: &'a [KeyId]) -> impl Iterator<Item = (&'a PublicKey, &'a Signing)> + 'a {
        self.keys
            .iter()
            .flat_map(move |k| k.signing.iter().filter(move |s| fps.contains(&s.fingerprint) || ids.contains(&s.key_id)).map(move |s| (k, s)))
    }
}

impl FromIterator<PublicKey> for KeyRing {
    fn from_iter<I: IntoIterator<Item = PublicKey>>(iter: I) -> KeyRing {
        let mut ring = KeyRing::new();
        for key in iter {
            ring.insert(key);
        }
        ring
    }
}
