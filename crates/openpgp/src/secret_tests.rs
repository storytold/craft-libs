//! Secret keys read for import (#30 R13), without anything decrypted: synthetic `example.org`
//! keys only.

use pgp::composed::{ArmorOptions, DetachedSignature, SignedPublicKey, SignedSecretKey};
use pgp::packet::{PacketTrait, SignatureType};
use pgp::ser::Serialize;
use pgp::types::{KeyVersion, Password, S2kParams, StringToKey, Tag};
use proptest::prelude::*;
use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::fixtures::{Make, armoured_public, base64, config, made, public, secret};
use crate::secret::{SigningKind, holds_secret, read};
use crate::vector_tests::packet;
use crate::{Error, KeyRing};

// Accept/reject fixtures keep the same V4 protection, with less derivation work. The default API is exercised below.
fn test_s2k(seed: u64) -> S2kParams {
    let mut params = S2kParams::new_default(&mut StdRng::seed_from_u64(seed), KeyVersion::V4);
    let reduced = if let S2kParams::Cfb { s2k: StringToKey::IteratedAndSalted { count, .. }, .. } = &mut params {
        *count = 0;
        true
    } else {
        false
    };
    assert!(reduced, "the synthetic fixtures use V4 iterated-and-salted S2K");
    params
}

fn protect(key: &mut SignedSecretKey, primary: bool, subkeys: bool) {
    let password: Password = "correct horse".into();
    if primary {
        key.primary_key.set_password_with_s2k(&password, test_s2k(3)).unwrap();
    }
    if subkeys {
        for sub in &mut key.secret_subkeys {
            sub.key.set_password_with_s2k(&password, test_s2k(4)).unwrap();
        }
    }
}

#[test]
fn a_secret_key_is_read_armoured_or_binary_without_being_decrypted() {
    let key = secret("Ada <ada@example.org>", Make::default());
    let armoured = key.to_armored_string(ArmorOptions::default()).unwrap();
    for bytes in [armoured.as_bytes().to_vec(), key.to_bytes().unwrap()] {
        let info = read(&bytes).unwrap();
        assert_eq!(info.addresses, vec!["ada@example.org".to_string()]);
        assert_eq!(&info.fingerprint, public(&key).fingerprint());
        assert!(!info.protected, "a key with no passphrase");
        assert!(info.can_sign);
        assert_eq!(info.signing_kind, Some(SigningKind::EdDsa));
        // Its public half goes in a ring and finds its signatures.
        let ring: KeyRing = std::iter::once(info.public).collect();
        assert_eq!(ring.for_address("ada@example.org").count(), 1);
        assert!(holds_secret(&bytes));
    }
}

#[test]
fn whether_every_secret_part_is_protected_is_told() {
    let mut key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    protect(&mut key, true, false);
    let info = read(&key.to_bytes().unwrap()).unwrap();
    assert!(!info.protected, "its subkey isn't");
    assert!(info.can_sign, "its signing subkey is here");
    protect(&mut key, false, true);
    assert!(read(&key.to_bytes().unwrap()).unwrap().protected);
}

#[test]
fn a_key_whose_signing_subkey_isnt_here_cant_sign() {
    let mut key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    key.secret_subkeys.clear();
    let info = read(&key.to_bytes().unwrap()).unwrap();
    assert!(!info.can_sign, "the primary key may only certify");
    assert_eq!(info.signing_kind, None);
}

#[test]
fn an_rsa_key_says_so() {
    // (RSA keys are never used in this process: the window refuses them.)
    let key = secret("Ada <ada@example.org>", Make { rsa: Some(2048), ..Make::default() });
    let info = read(&key.to_bytes().unwrap()).unwrap();
    assert_eq!(info.signing_kind, Some(SigningKind::Rsa));
    assert!(info.any_rsa);
}

/// An Ed25519 key that signs, with an RSA subkey for encryption: an RSA part all the same.
#[test]
fn an_rsa_encryption_subkey_says_so_too() {
    let key = secret("Ada <ada@example.org>", Make { rsa_encryption: true, ..Make::default() });
    let info = read(&key.to_bytes().unwrap()).unwrap();
    assert_eq!(info.signing_kind, Some(SigningKind::EdDsa));
    assert!(info.any_rsa);
    let plain = read(&secret("Ada <ada@example.org>", Make::default()).to_bytes().unwrap()).unwrap();
    assert!(!plain.any_rsa);
}

/// The whole file is kept, so the one key checked must be all there is in it.
#[test]
fn a_file_with_more_than_one_key_is_refused() {
    let ada = secret("Ada <ada@example.org>", Make::default());
    let mut bea = secret("Bea <bea@example.org>", Make { seed: 2, ..Make::default() });
    protect(&mut bea, true, true);
    let (a, b) = (ada.to_armored_string(ArmorOptions::default()).unwrap(), bea.to_armored_string(ArmorOptions::default()).unwrap());
    assert_eq!(read(format!("{b}\n{a}").as_bytes()).err(), Some(Error::SeveralKeys), "two armour blocks");
    assert_eq!(read(format!("{b}\n{}", armoured_public(&ada)).as_bytes()).err(), Some(Error::SeveralKeys), "a key and another block");
    let mut both = bea.to_bytes().unwrap();
    both.extend(ada.to_bytes().unwrap());
    assert_eq!(read(&both).err(), Some(Error::SeveralKeys), "two binary keys");
    let mut trailing = bea.to_bytes().unwrap();
    trailing.extend(b"\0and then something else");
    assert_eq!(read(&trailing).err(), Some(Error::SeveralKeys), "something after the key");
    assert!(read(&bea.to_bytes().unwrap()).is_ok());
    assert!(read(b.as_bytes()).is_ok());
}

/// A passphrase that is empty protects nothing.
#[test]
fn an_empty_passphrase_is_no_protection() {
    let mut key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    let empty = Password::empty();
    key.primary_key.set_password_with_s2k(&empty, test_s2k(3)).unwrap();
    for sub in &mut key.secret_subkeys {
        sub.key.set_password_with_s2k(&empty, test_s2k(4)).unwrap();
    }
    assert!(key.primary_key.secret_params().is_encrypted());
    assert!(!read(&key.to_bytes().unwrap()).unwrap().protected, "it opens with nothing typed");
    // Only the subkey's empty: still not protected.
    let mut key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    protect(&mut key, true, false);
    for sub in &mut key.secret_subkeys {
        sub.key.set_password_with_s2k(&empty, test_s2k(4)).unwrap();
    }
    assert!(!read(&key.to_bytes().unwrap()).unwrap().protected);
    for sub in &mut key.secret_subkeys {
        sub.key.remove_password(&empty).unwrap();
    }
    protect(&mut key, false, true);
    assert!(read(&key.to_bytes().unwrap()).unwrap().protected);
}

/// The production-default derivation still recognizes an empty passphrase as no protection.
#[test]
fn a_default_s2k_empty_passphrase_is_no_protection() {
    let mut key = secret("Ada <ada@example.org>", Make::default());
    key.primary_key.set_password(&mut StdRng::seed_from_u64(3), &Password::empty()).unwrap();
    assert!(key.primary_key.secret_params().is_encrypted());
    assert!(!read(&key.to_bytes().unwrap()).unwrap().protected, "the default derivation opens with nothing typed");
}

#[test]
fn a_public_key_is_no_secret_key() {
    let key = secret("Ada <ada@example.org>", Make::default());
    let public = armoured_public(&key);
    assert_eq!(read(public.as_bytes()).err(), Some(Error::Unreadable));
    assert!(!holds_secret(public.as_bytes()));
    assert_eq!(read(&vec![0x95; crate::keys::MAX_KEY_BYTES + 1]).err(), Some(Error::TooLarge));
    assert!(read(b"").is_err());
}

/// A secret key wearing a Public key's armour is still told for one.
#[test]
fn a_secret_key_in_a_public_keys_armour_is_told() {
    let key = secret("Ada <ada@example.org>", Make::default());
    let armoured = key.to_armored_string(ArmorOptions::default()).unwrap().replace("PRIVATE KEY BLOCK", "PUBLIC KEY BLOCK");
    assert!(holds_secret(armoured.as_bytes()));
}

/// The packet of a revocation of `key`'s first subkey by its primary key.
fn subkey_revocation(key: &SignedSecretKey) -> Vec<u8> {
    let sig = config(&key.primary_key, SignatureType::SubkeyRevocation, made(key) + 1, vec![])
        .sign_subkey_binding(&key.primary_key, key.primary_key.public_key(), &Password::empty(), key.secret_subkeys[0].key.public_key())
        .unwrap();
    DetachedSignature::new(sig).to_bytes().unwrap()
}

/// rPGP passes over a public subkey it can't read, with the signatures after it, and one no
/// signature binds: what a signature there says of the key isn't known.
#[test]
fn a_public_subkey_that_cant_be_read_refuses_the_key() {
    let key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    let bytes = key.to_bytes().unwrap();
    let revocation = subkey_revocation(&key);
    assert!(read(&bytes).unwrap().can_sign);
    assert!(!read(&[&bytes[..], &revocation].concat()).unwrap().can_sign, "its signing subkey is revoked");
    // Version 4, a time, X25519 (algorithm 25), and 3 of its 32 bytes; then a version not known.
    for broken in [packet(14, &[4, 0, 0, 0, 1, 25, 1, 2, 3]), packet(14, &[9, 0, 0, 0, 1, 27, 1, 2, 3])] {
        assert_eq!(read(&[&bytes[..], &broken, &revocation].concat()).err(), Some(Error::Unreadable), "its revocation is after it");
        assert_eq!(read(&[&bytes[..], &broken].concat()).err(), Some(Error::Unreadable), "nothing after it");
    }
    let mut public = Vec::new();
    key.secret_subkeys[0].key.public_key().to_writer_with_header(&mut public).unwrap();
    assert_eq!(read(&[&bytes[..], &public].concat()).err(), Some(Error::Unreadable), "bound by no signature");
}

/// rPGP leaves a revocation out when it follows another part than the one it is for, and a
/// malformed signature after a User ID or a subkey.
#[test]
fn a_revocation_out_of_its_place_or_malformed_refuses_the_key() {
    let key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    let bytes = key.to_bytes().unwrap();
    let mut primary = Vec::new();
    key.primary_key.to_writer_with_header(&mut primary).unwrap();
    let mut subkey = Vec::new();
    key.secret_subkeys[0].key.to_writer_with_header(&mut subkey).unwrap();
    let at = bytes.windows(subkey.len()).position(|w| w == subkey).unwrap();
    let with = |place: usize, sig: &[u8]| [&bytes[..place], sig, &bytes[place..]].concat();
    let of_subkey = subkey_revocation(&key);
    let revocation = config(&key.primary_key, SignatureType::KeyRevocation, made(&key) + 1, vec![])
        .sign_key(&key.primary_key, &Password::empty(), key.primary_key.public_key())
        .unwrap();
    let of_key = DetachedSignature::new(revocation).to_bytes().unwrap();
    // In their places: they are read.
    assert!(read(&with(primary.len(), &of_key)).unwrap().public.revoked());
    assert!(!read(&with(bytes.len(), &of_subkey)).unwrap().can_sign);
    for (place, sig, what) in [
        (at, &of_key, "the key's after a User ID"),
        (bytes.len(), &of_key, "the key's after a subkey"),
        (primary.len(), &of_subkey, "a subkey's after the primary key"),
        (at, &of_subkey, "a subkey's after a User ID"),
    ] {
        assert_eq!(read(&with(place, sig)).err(), Some(Error::Unreadable), "{what}");
    }
    let mut body = config(&key.primary_key, SignatureType::SubkeyRevocation, made(&key) + 1, vec![])
        .sign_subkey_binding(&key.primary_key, key.primary_key.public_key(), &Password::empty(), key.secret_subkeys[0].key.public_key())
        .unwrap()
        .to_bytes()
        .unwrap();
    assert!(!read(&with(bytes.len(), &packet(2, &body))).unwrap().can_sign);
    body.push(0);
    for (place, what) in [(primary.len(), "the primary key"), (at, "a User ID"), (bytes.len(), "a subkey")] {
        assert_eq!(read(&with(place, &packet(2, &body))).err(), Some(Error::Unreadable), "a byte more, after {what}");
        assert_eq!(read(&with(place, &packet(2, &body[..20]))).err(), Some(Error::Unreadable), "cut short, after {what}");
    }
}

/// A revocation by the key itself has to check for the part it follows. Anybody else's is passed
/// over, as before.
#[test]
fn a_revocation_after_another_subkey_or_user_id_refuses_the_key() {
    let key = secret("Ada <ada@example.org>", Make { subkey: true, rsa_encryption: true, alias: true, ..Make::default() });
    // Generating the RSA subkey can take over a second, and the certifications are signed after
    // it, so a revocation stamped a second after the primary key may still predate the
    // certification it revokes — and the newest self-signature on a User ID is the one that
    // holds. Stamp the revocations after every signature the key was made with.
    let after = key
        .details
        .users
        .iter()
        .flat_map(|user| user.signatures.iter())
        .chain(key.secret_subkeys.iter().flat_map(|sub| sub.signatures.iter()))
        .filter_map(|sig| sig.created())
        .map(|at| at.as_secs())
        .max()
        .unwrap_or_else(|| made(&key))
        + 1;
    let mut one = key.clone();
    let of_signing = config(&key.primary_key, SignatureType::SubkeyRevocation, after, vec![])
        .sign_subkey_binding(&key.primary_key, key.primary_key.public_key(), &Password::empty(), key.secret_subkeys[0].key.public_key())
        .unwrap();
    one.secret_subkeys[0].signatures.push(of_signing.clone());
    assert!(!read(&one.to_bytes().unwrap()).unwrap().can_sign, "after its subkey");
    let mut other = key.clone();
    other.secret_subkeys[1].signatures.push(of_signing);
    assert_eq!(read(&other.to_bytes().unwrap()).err(), Some(Error::Unreadable), "after the other subkey");

    let of_user = config(&key.primary_key, SignatureType::CertRevocation, after, vec![])
        .sign_certification(&key.primary_key, key.primary_key.public_key(), &Password::empty(), Tag::UserId, &key.details.users[1].id)
        .unwrap();
    let mut one = key.clone();
    one.details.users[1].signatures.push(of_user.clone());
    assert_eq!(read(&one.to_bytes().unwrap()).unwrap().addresses, ["ada@example.org"], "after its User ID");
    let mut other = key.clone();
    other.details.users[0].signatures.push(of_user);
    assert_eq!(read(&other.to_bytes().unwrap()).err(), Some(Error::Unreadable), "after the other User ID");

    let bob = secret("Bob <bob@example.org>", Make { seed: 2, ..Make::default() });
    let by_bob = config(&bob.primary_key, SignatureType::SubkeyRevocation, after, vec![])
        .sign_subkey_binding(&bob.primary_key, key.primary_key.public_key(), &Password::empty(), key.secret_subkeys[0].key.public_key())
        .unwrap();
    let mut with = key.clone();
    with.secret_subkeys[0].signatures.push(by_bob);
    assert!(read(&with.to_bytes().unwrap()).unwrap().can_sign, "by somebody else");
}

/// A subkey may be in the file twice, its secret part and its public one, each with signatures.
#[test]
fn a_revocation_on_another_copy_of_a_subkey_counts() {
    let key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    let copy = key.secret_subkeys[0].signed_public_key().to_bytes().unwrap();
    let bytes = [key.to_bytes().unwrap(), copy].concat();
    assert!(read(&bytes).unwrap().can_sign, "a public copy changes nothing");
    let info = read(&[bytes, subkey_revocation(&key)].concat()).unwrap();
    assert!(!info.can_sign, "revoked on its public copy");
    assert_eq!(info.signing_kind, None);
}

/// A User ID may be in the file twice, and be revoked on one copy.
#[test]
fn a_revocation_on_another_copy_of_a_user_id_counts() {
    let mut key = secret("Ada <ada@example.org>", Make::default());
    let mut copy = key.details.users[0].clone();
    let revocation = config(&key.primary_key, SignatureType::CertRevocation, made(&key) + 1, vec![])
        .sign_certification(&key.primary_key, key.primary_key.public_key(), &Password::empty(), Tag::UserId, &copy.id)
        .unwrap();
    copy.signatures.push(revocation);
    key.details.users.push(copy);
    assert!(read(&key.to_bytes().unwrap()).unwrap().addresses.is_empty());
}

#[test]
fn a_revoked_primary_key_cant_sign_with_its_subkey() {
    let mut key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    assert!(read(&key.to_bytes().unwrap()).unwrap().can_sign);
    let revocation = config(&key.primary_key, SignatureType::KeyRevocation, made(&key) + 1, vec![])
        .sign_key(&key.primary_key, &Password::empty(), key.primary_key.public_key())
        .unwrap();
    key.details.revocation_signatures.push(revocation);
    let info = read(&key.to_bytes().unwrap()).unwrap();
    assert!(info.public.revoked());
    assert!(!info.can_sign);
}

/// rPGP ends a key at the first packet out of its place (RFC 9580 §10.2) and passes over the
/// rest: a signature there isn't read, and may be a revocation.
#[test]
fn a_file_with_packets_past_the_end_of_the_key_is_refused() {
    let key = secret("Ada <ada@example.org>", Make { subkey: true, ..Make::default() });
    let bytes = key.to_bytes().unwrap();
    let revocation = subkey_revocation(&key);
    let public = SignedPublicKey::from(key.clone()).to_bytes().unwrap();
    for (after, what) in [(packet(13, b"Ada"), "a User ID"), (packet(11, b"b\0\0\0\0\0"), "literal data"), (public, "a Public key")] {
        assert_eq!(read(&[&bytes[..], &after].concat()).err(), Some(Error::SeveralKeys), "{what}");
    }
    // Trust packets may be the last ones only; none of the others below ends the key.
    let trust = packet(12, &[6]);
    assert!(read(&[&bytes[..], &trust, &trust].concat()).unwrap().can_sign);
    assert_eq!(read(&[&bytes[..], &trust, &revocation].concat()).err(), Some(Error::SeveralKeys));
    for (between, what) in [(packet(10, b"PGP"), "a marker"), (packet(21, &[0; 4]), "padding"), (packet(60, &[0; 4]), "experimental")] {
        assert!(!read(&[&bytes[..], &between, &revocation].concat()).unwrap().can_sign, "{what} doesn't end the key");
    }
}

/// A packet of partial length (RFC 9580 §4.2.1.4) of `tag`: `parts` of 2 to the power of each,
/// then a last one with the length octets `last` and as many bytes as they say. Every byte of
/// it reads as the header of a secret key.
fn partial(tag: u8, parts: &[u8], last: &[u8], size: usize) -> Vec<u8> {
    let mut out = vec![0xC0 | tag];
    for part in parts {
        out.push(0xE0 | part);
        out.resize(out.len() + (1 << part), 0xC5);
    }
    out.extend(last);
    out.resize(out.len() + size, 0xC5);
    out
}

#[test]
fn a_secret_key_after_a_packet_of_partial_length_is_told() {
    let key = secret("Ada <ada@example.org>", Make::default()).to_bytes().unwrap();
    let session = packet(1, &[3; 20]);
    // Every way to write the last length, and more parts than packets are ever read.
    for (data, what) in [
        (partial(18, &[9], &[0], 0), "one part and an empty one"),
        (partial(18, &[9, 13, 0, 1], &[191], 191), "one octet"),
        (partial(11, &[9], &[192, 0], 192), "two octets"),
        (partial(8, &[9], &[223, 255], 8383), "two octets, the most"),
        (partial(9, &[9], &[255, 0, 0, 1, 0], 256), "five octets"),
        (partial(18, &[0; 5_000], &[1], 1), "many parts"),
    ] {
        let encrypted = [&session[..], &data].concat();
        assert!(!holds_secret(&encrypted), "{what}: nothing after it");
        assert!(holds_secret(&[&encrypted[..], &key].concat()), "{what}: a secret key after it");
        assert!(holds_secret(&[&encrypted[..], &data, &key].concat()), "{what}: after two");
    }
    let both = base64(&[partial(11, &[9], &[0], 0), key].concat());
    let armoured = format!("-----BEGIN PGP PUBLIC KEY BLOCK-----\n\n{both}\n-----END PGP PUBLIC KEY BLOCK-----");
    assert!(holds_secret(armoured.as_bytes()), "in armour");
}

/// Data cut short, or with no end but the file's, holds nothing after it.
#[test]
fn a_packet_without_an_end_holds_no_secret_key() {
    let whole = partial(18, &[9, 4], &[255, 0, 0, 0, 3], 3);
    for end in 1..=whole.len() {
        assert!(!holds_secret(&whole[..end]), "cut at {end}");
    }
    let key = secret("Ada <ada@example.org>", Make::default()).to_bytes().unwrap();
    // A last part, and a part, longer than what is there: the key is their data.
    assert!(!holds_secret(&[partial(18, &[9], &[255, 0xFF, 0xFF, 0xFF, 0xFF], 0), key.clone()].concat()));
    assert!(!holds_secret(&[partial(18, &[9], &[0xFE], 0), key.clone()].concat()));
    // Compressed data (tag 8) in the old format, of length type 3: all the rest is its data.
    assert!(!holds_secret(&[vec![0x80 | 8 << 2 | 3], key].concat()));
}

/// The packets looked at are capped; those of partial length count as one each.
#[test]
fn the_packets_searched_for_a_secret_key_are_capped() {
    let key = secret("Ada <ada@example.org>", Make::default()).to_bytes().unwrap();
    for one in [packet(10, b"PGP"), partial(11, &[9], &[0], 0)] {
        assert!(holds_secret(&[one.repeat(4_095), key.clone()].concat()), "the last one looked at");
        assert!(!holds_secret(&[one.repeat(4_096), key.clone()].concat()), "one more");
    }
}

proptest! {
    #[test]
    fn any_bytes_read_without_a_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = read(&bytes);
        let _ = holds_secret(&bytes);
    }

    #[test]
    fn a_damaged_secret_key_reads_without_a_panic(at in 0usize..400, byte in any::<u8>()) {
        static KEY: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| secret("Ada <ada@example.org>", Make::default()).to_bytes().unwrap());
        let mut bytes = KEY.clone();
        let len = bytes.len();
        if let Some(b) = bytes.get_mut(at % len) {
            *b = byte;
        }
        let _ = read(&bytes);
    }
}
