//! The limits on hostile input, each at its edge: what one more packet, part, byte or bit than
//! allowed does, with the packets as rPGP reads them.

use pgp::composed::{SignedPublicKey, SignedSecretKey};
use pgp::packet::PacketTrait;
use pgp::ser::Serialize;
use pgp::types::{KeyDetails, Password, RsaPublicParams, S2kParams, StringToKey};
use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::fixtures::*;
use crate::secret::{MAX_SECRET_PARTS, bounded, read};
use crate::vector_tests::packet;
use crate::{CantCheck, Error, KeyRing, Outcome, PublicKey, verify};

const ALICE: &str = "Alice <alice@example.org>";

fn public_bytes(secret: &SignedSecretKey) -> Vec<u8> {
    SignedPublicKey::from(secret.clone()).to_bytes().unwrap()
}

/// The outcome of a message from Alice over [`SIGNED_PART`] with the signature packets `sigs`.
fn outcome(sigs: &[u8], keys: &KeyRing) -> Outcome {
    let armour = format!("-----BEGIN PGP SIGNATURE-----\n\n{}\n-----END PGP SIGNATURE-----", base64(sigs));
    verify(&pgp_mime("alice@example.org", SIGNED_PART, &armour), ALICE, keys, LATER, |_, _| true).unwrap().outcome
}

/// A signature packet by `secret` over [`SIGNED_PART`], made `after` its key was.
fn signature(secret: &SignedSecretKey, after: u32) -> Vec<u8> {
    let sig = config(&secret.primary_key, pgp::packet::SignatureType::Binary, made(secret) + after, vec![])
        .sign(&secret.primary_key, &Password::empty(), SIGNED_PART.as_bytes())
        .unwrap();
    pgp::composed::DetachedSignature::new(sig).to_bytes().unwrap()
}

#[test]
fn a_key_with_more_subkeys_than_allowed_is_refused() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let mut key = SignedPublicKey::from(alice);
    let sub = key.public_subkeys[0].clone();
    key.public_subkeys = vec![sub.clone(); 32];
    assert_eq!(PublicKey::parse(&key.to_bytes().unwrap()).unwrap().len(), 1, "as many as allowed");
    key.public_subkeys.push(sub);
    assert_eq!(PublicKey::parse(&key.to_bytes().unwrap()).err(), Some(Error::Unreadable), "one more");
}

#[test]
fn a_key_with_more_user_ids_than_allowed_is_refused() {
    let mut key = SignedPublicKey::from(secret(ALICE, Make::default()));
    // (Each with its certification: rPGP leaves out one with none.)
    let user = key.details.users[0].clone();
    key.details.users = vec![user.clone(); 64];
    assert_eq!(PublicKey::parse(&key.to_bytes().unwrap()).unwrap()[0].addresses(), ["alice@example.org".to_string()], "as many as allowed");
    key.details.users.push(user);
    assert_eq!(PublicKey::parse(&key.to_bytes().unwrap()).err(), Some(Error::Unreadable), "one more");
}

/// A public subkey rPGP can't read is passed over with its signatures: any number of them costs
/// no check and adds nothing to the key, and the cap on packets still ends the block.
#[test]
fn subkeys_that_cant_be_read_add_nothing_and_are_capped_as_packets() {
    let alice = secret(ALICE, Make::default());
    let mut bytes = public_bytes(&alice);
    let own = crate::keys::packet_tags(&bytes, 100).len();
    // Version 4, a time, X25519 (algorithm 25), and 3 of its 32 bytes; then a signature "on" it.
    let broken = packet(14, &[4, 0, 0, 0, 1, 25, 1, 2, 3]);
    let sig = signature(&alice, 1);
    let mut packets = own;
    while packets + 2 <= 4_096 {
        bytes.extend(&broken);
        bytes.extend(&sig);
        packets += 2;
    }
    if packets < 4_096 {
        bytes.extend(&broken);
    }
    let keys = PublicKey::parse(&bytes).unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].to_bytes(), public(&alice).to_bytes(), "nothing of them is kept");
    bytes.extend(&broken);
    assert_eq!(PublicKey::parse(&bytes).err(), Some(Error::Unreadable), "one packet too many");
}

/// A version 4 key has version 4 subkeys only (RFC 9580 §10.1.3): one with another isn't read.
#[test]
fn a_key_with_a_subkey_of_another_version_is_refused() {
    let bytes = public_bytes(&secret(ALICE, Make::default()));
    assert_eq!(PublicKey::parse(&bytes).unwrap().len(), 1);
    // Version 3: a time, no expiry, RSA and two small numbers. Version 6: a time, X25519, its length.
    let v3 = vec![3u8, 0, 0, 0, 1, 0, 0, 1, 0, 16, 0x80, 1, 0, 2, 3];
    let v6 = [&[6u8, 0, 0, 0, 1, 25, 0, 0, 0, 32][..], &[9; 32]].concat();
    for (body, what) in [(v3, "version 3"), (v6, "version 6")] {
        let made = [&bytes[..], &packet(14, &body)].concat();
        assert_eq!(PublicKey::parse(&made).err(), Some(Error::Unreadable), "{what}");
    }
}

/// A malformed signature on a key may be its revocation: the key isn't read without it.
#[test]
fn a_key_with_a_malformed_signature_is_refused() {
    let alice = secret(ALICE, Make::default());
    let bytes = public_bytes(&alice);
    let mut key = Vec::new();
    alice.primary_key.public_key().to_writer_with_header(&mut key).unwrap();
    assert!(bytes.starts_with(&key));
    let revocation = config(&alice.primary_key, pgp::packet::SignatureType::KeyRevocation, made(&alice) + 1, vec![])
        .sign_key(&alice.primary_key, &Password::empty(), alice.primary_key.public_key())
        .unwrap();
    let mut body = revocation.to_bytes().unwrap();
    let with = |body: &[u8]| [&key, &packet(2, body), &bytes[key.len()..]].concat();
    let keys = PublicKey::parse(&with(&body)).unwrap();
    assert_ne!(keys[0].to_bytes(), public(&alice).to_bytes(), "the revocation is kept");
    body.push(0);
    assert_eq!(PublicKey::parse(&with(&body)).err(), Some(Error::Unreadable), "a byte more in it");
}

/// A revocation of version 2 or 3 is read as one of version 4 is: one that doesn't check is passed
/// over, and a malformed one refuses the key.
#[test]
fn a_revocation_of_an_old_version_that_doesnt_check_is_passed_over_and_a_malformed_one_refuses_the_key() {
    let alice = secret(ALICE, Make::default());
    let bytes = public_bytes(&alice);
    let mut key = Vec::new();
    alice.primary_key.public_key().to_writer_with_header(&mut key).unwrap();
    let after_the_key = |body: &[u8]| [&key, &packet(2, body), &bytes[key.len()..]].concat();
    let after_the_user_id = |body: &[u8]| [&bytes[..], &packet(2, body)].concat();
    for version in [2, 3] {
        // The length, the type, a time, a key id, RSA with SHA-256, two bytes of the hash, a number.
        let body = |typ: u8, more: &[u8]| [&[version, 5, typ, 0, 0, 0, 1][..], &[7; 8], &[1, 8, 0, 0, 0, 1, 1], more].concat();
        // Of the whole key (0x20), and of its User ID (0x30).
        for made in [after_the_key(&body(0x20, &[])), after_the_user_id(&body(0x30, &[]))] {
            assert_eq!(PublicKey::parse(&made).unwrap()[0].to_bytes(), public(&alice).to_bytes(), "version {version}");
        }
        for made in [after_the_key(&body(0x20, &[0])), after_the_user_id(&body(0x30, &[0]))] {
            assert_eq!(PublicKey::parse(&made).err(), Some(Error::Unreadable), "version {version}, a byte more");
        }
    }
}

/// rPGP ends a key at a trust packet, or at a User ID after a subkey, and reads no signature after
/// it: with a revocation by the key there, the key isn't read without it.
#[test]
fn a_revocation_after_the_end_of_the_key_refuses_it() {
    use pgp::packet::SignatureType;
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let bob = secret("Bob <bob@example.org>", Make { seed: 2, ..Make::default() });
    let bytes = public_bytes(&alice);
    let id = &alice.details.users[0].id;
    let revocation = |by: &SignedSecretKey| {
        config(&by.primary_key, SignatureType::CertRevocation, made(&alice) + 1, vec![])
            .sign_certification_third_party(&by.primary_key, &Password::empty(), alice.primary_key.public_key(), pgp::types::Tag::UserId, id)
            .unwrap()
            .to_bytes()
            .unwrap()
    };
    let (own, by_bob) = (packet(2, &revocation(&alice)), packet(2, &revocation(&bob)));
    let malformed = packet(2, &[revocation(&alice), vec![0]].concat());
    // Of version 3, with a length that isn't 5 before its type.
    let unread = packet(2, &[&[3, 6, 0x30, 0, 0, 0, 1][..], &[7; 8], &[1, 8, 0, 0, 0, 1, 1]].concat());
    let key_id = alice.primary_key.legacy_key_id();
    let key_id_bytes: &[u8] = key_id.as_ref();
    let short_body = packet(2, &[&[3, 5, 0x30, 0, 0, 0, 1][..], &key_id_bytes[..5]].concat());
    assert_eq!(PublicKey::parse(&[&bytes[..], &short_body].concat()).err(), Some(Error::Unreadable));
    let mut user_id = Vec::new();
    id.to_writer_with_header(&mut user_id).unwrap();
    for (end, what) in [(packet(12, &[6]), "a trust packet"), (user_id, "a User ID after the subkey")] {
        let with = |after: &[u8]| PublicKey::parse(&[&bytes[..], &end, after].concat());
        for after in [&[][..], &by_bob] {
            assert_eq!(with(after).unwrap()[0].to_bytes(), public(&alice).to_bytes(), "nothing by the key after {what}");
        }
        assert_eq!(with(&own).err(), Some(Error::Unreadable), "after {what}");
        assert_eq!(with(&malformed).err(), Some(Error::Unreadable), "malformed, after {what}");
        assert_eq!(with(&unread).err(), Some(Error::Unreadable), "one rPGP doesn't read, after {what}");
        assert_eq!(with(&short_body).err(), Some(Error::Unreadable), "complete packet with a short body, after {what}");
        assert_eq!(with(&own[..own.len() - 1]).unwrap()[0].to_bytes(), public(&alice).to_bytes(), "cut short, after {what}");
        // The key after it in the block is read.
        let keys = with(&[&own[..], &public_bytes(&bob)].concat()).unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].to_bytes(), public(&bob).to_bytes());
    }
    let block = [&bytes[..], &packet(12, &[6]), &packet(2, &[3]), &packet(60, &[0; 0x30])].concat();
    assert_eq!(PublicKey::parse(&block).unwrap()[0].to_bytes(), public(&alice).to_bytes());
}

#[test]
fn a_key_revocation_after_a_user_attribute_and_trust_packet_refuses_the_key() {
    let alice = secret(ALICE, Make::default());
    let bytes = public_bytes(&alice);
    let block = [&bytes[..], &packet(17, &[4, 100, 1, 2, 3]), &packet(12, &[6])].concat();
    assert_eq!(PublicKey::parse(&block).unwrap()[0].to_bytes(), public(&alice).to_bytes());
    let revocation = config(&alice.primary_key, pgp::packet::SignatureType::KeyRevocation, made(&alice) + 1, vec![])
        .sign_key(&alice.primary_key, &Password::empty(), alice.primary_key.public_key())
        .unwrap()
        .to_bytes()
        .unwrap();
    let block = [&block[..], &packet(2, &revocation)].concat();
    assert_eq!(PublicKey::parse(&block).err(), Some(Error::Unreadable));
}

/// rPGP leaves a malformed signature after a User ID or a subkey out of the key it reads: when it
/// is a revocation, the key isn't read without it there either.
#[test]
fn a_malformed_revocation_after_a_user_id_or_a_subkey_refuses_the_key() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let bob = secret("Bob <bob@example.org>", Make { seed: 2, ..Make::default() });
    let bytes = public_bytes(&alice);
    let mut subkey = Vec::new();
    alice.secret_subkeys[0].key.public_key().to_writer_with_header(&mut subkey).unwrap();
    let at = bytes.windows(subkey.len()).position(|w| w == subkey).unwrap();
    let with = |place: usize, body: &[u8]| [&bytes[..place], &packet(2, body), &bytes[place..]].concat();
    let mut body = config(&alice.primary_key, pgp::packet::SignatureType::SubkeyRevocation, made(&alice) + 1, vec![])
        .sign_subkey_binding(&alice.primary_key, alice.primary_key.public_key(), &Password::empty(), alice.secret_subkeys[0].key.public_key())
        .unwrap()
        .to_bytes()
        .unwrap();
    let revoked = PublicKey::parse(&with(bytes.len(), &body)).unwrap();
    assert_ne!(revoked[0].to_bytes(), public(&alice).to_bytes(), "well formed, the revocation is kept");
    body.push(0);
    for (place, what) in [(at, "a User ID"), (bytes.len(), "a subkey")] {
        let made = with(place, &body);
        assert_eq!(PublicKey::parse(&made).err(), Some(Error::Unreadable), "after {what}");
        // The other keys of the block are read, a good copy of the same one too.
        for other in [&public_bytes(&bob), &bytes] {
            for block in [[&made[..], other].concat(), [&other[..], &made].concat()] {
                let keys = PublicKey::parse(&block).unwrap();
                assert_eq!(keys.len(), 1, "after {what}");
                assert_eq!(keys[0].to_bytes(), PublicKey::parse(other).unwrap()[0].to_bytes(), "after {what}");
            }
        }
    }
    // One that says nothing of the parts that are kept is passed over.
    let malformed = packet(2, &body);
    // A subkey of version 4, a time, X25519 (algorithm 25), and 3 of its 32 bytes.
    let subkey = packet(14, &[4, 0, 0, 0, 1, 25, 1, 2, 3]);
    let attribute = [&bytes[..at], &packet(17, &[4, 100, 1, 2, 3]), &malformed, &bytes[at..]].concat();
    // Somebody else's certification of the User ID, with a byte more.
    let id = pgp::packet::UserId::from_str(Default::default(), ALICE).unwrap();
    let mut certification = config(&bob.primary_key, pgp::packet::SignatureType::CertGeneric, made(&alice) + 1, vec![])
        .sign_certification_third_party(&bob.primary_key, &Password::empty(), alice.primary_key.public_key(), pgp::types::Tag::UserId, &id)
        .unwrap()
        .to_bytes()
        .unwrap();
    certification.push(0);
    for (made, what) in [
        (with(at, &certification), "a User ID, no revocation"),
        ([&bytes[..], &subkey, &malformed].concat(), "a subkey that can't be read"),
        (attribute, "a user attribute"),
    ] {
        assert_eq!(PublicKey::parse(&made).unwrap()[0].to_bytes(), public(&alice).to_bytes(), "after {what}");
    }
    // A revocation of the whole key that checks isn't lost for a malformed one of a part of it.
    let mut key = SignedPublicKey::from(alice.clone());
    let revocation = config(&alice.primary_key, pgp::packet::SignatureType::KeyRevocation, made(&alice) + 1, vec![])
        .sign_key(&alice.primary_key, &Password::empty(), alice.primary_key.public_key())
        .unwrap();
    key.details.revocation_signatures.push(revocation);
    let keys = PublicKey::parse(&[key.to_bytes().unwrap(), malformed].concat()).unwrap();
    assert!(keys[0].revoked());
}

/// What follows a packet of partial or indeterminate length can't be counted from the headers
/// alone, so no block of keys is read with one in it (RFC 9580 §4.2.1.4: data only).
#[test]
fn a_key_with_a_packet_of_no_definite_length_is_refused() {
    let alice = secret(ALICE, Make::default());
    let bytes = public_bytes(&alice);
    // Literal data (tag 11) of a first part of 512 bytes, then a last one of none.
    let partial = [&[0xC0 | 11, 0xE0 | 9][..], &[0; 512], &[0]].concat();
    // Tag 11 again, of length type 3 in the old format: up to the end.
    let indeterminate = [0x80 | 11 << 2 | 3, 0];
    for (made, what) in [
        ([&partial, &bytes[..]].concat(), "partial, before the key"),
        ([&bytes[..], &partial].concat(), "partial, after the key"),
        ([&bytes[..], &indeterminate].concat(), "indeterminate"),
    ] {
        assert_eq!(PublicKey::parse(&made).err(), Some(Error::Unreadable), "{what}");
    }
}

/// A packet that says it is four gigabytes long, with a few bytes there: read as cut short.
#[test]
fn a_packet_longer_than_what_is_there_is_refused() {
    let alice = secret(ALICE, Make::default());
    for tag in [2u8, 5, 6, 7, 13, 14] {
        let mut bytes = vec![0xC0 | tag, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        bytes.extend([4, 0, 0, 0, 1, 1, 0xFF, 0xFF, 1]);
        assert!(PublicKey::parse(&bytes).is_err(), "tag {tag}");
        assert!(read(&bytes).is_err(), "tag {tag}");
        assert!(matches!(outcome(&bytes, &KeyRing::new()), Outcome::CantCheck { why: CantCheck::Unreadable, .. }), "tag {tag}");
        // After a whole secret key: something in the file that wasn't read.
        let mut after = alice.to_bytes().unwrap();
        after.extend(&bytes);
        assert_eq!(read(&after).err(), Some(Error::SeveralKeys), "tag {tag}");
    }
}

#[test]
fn signatures_past_the_eighth_or_past_their_size_are_not_checked() {
    let alice = secret(ALICE, Make::default());
    let mallory = secret("Mallory <mallory@example.org>", Make { seed: 6, ..Make::default() });
    let keys: KeyRing = std::iter::once(public(&alice)).collect();
    let good = signature(&alice, 1);
    let others = |n: u32| -> Vec<u8> { (0..n).flat_map(|i| signature(&mallory, i)).collect() };
    assert!(matches!(outcome(&[others(7), good.clone()].concat(), &keys), Outcome::Verified(_)), "the eighth");
    assert!(matches!(outcome(&[others(8), good.clone()].concat(), &keys), Outcome::CantCheck { .. }), "the ninth");
    // Filled up to the limit with an experimental packet (tag 60), which is passed over.
    let filled = |size: usize| {
        let body = size - good.len() - 6;
        let mut bytes = good.clone();
        bytes.extend([0xC0 | 60, 0xFF]);
        bytes.extend((body as u32).to_be_bytes());
        bytes.resize(size, 0);
        bytes
    };
    let max = crate::check::MAX_SIGNATURE_BYTES;
    let check = |sigs: &[u8]| crate::check::check(sigs, SIGNED_PART.as_bytes(), &crate::tests::context(&keys));
    assert!(matches!(check(&filled(max)), Outcome::Verified(_)), "as large as allowed");
    assert!(matches!(check(&filled(max + 1)), Outcome::CantCheck { why: CantCheck::Unreadable, .. }), "a byte more");
}

/// What an RSA check costs grows with the cube of the modulus: rPGP reads none above 8192 bits.
#[test]
fn an_rsa_modulus_above_8192_bits_is_not_read() {
    let key = |bits: usize| {
        // The top bit and the lowest: an odd number of exactly `bits` bits. Then 65537.
        let mut n = vec![0u8; bits.div_ceil(8)];
        n[0] |= 1 << ((bits - 1) % 8);
        *n.last_mut().unwrap() |= 1;
        let mut bytes = (bits as u16).to_be_bytes().to_vec();
        bytes.extend(n);
        bytes.extend([0, 17, 1, 0, 1]);
        RsaPublicParams::try_from_reader(&bytes[..])
    };
    assert!(key(8192).is_ok());
    assert!(key(8193).is_err());
    assert!(key(16_384).is_err());
}

#[test]
fn a_secret_key_with_more_parts_than_allowed_is_refused() {
    let mut key = secret(ALICE, Make { subkey: true, ..Make::default() });
    let sub = key.secret_subkeys[0].clone();
    key.secret_subkeys = vec![sub.clone(); MAX_SECRET_PARTS - 1];
    assert!(read(&key.to_bytes().unwrap()).is_ok(), "as many as allowed");
    key.secret_subkeys.push(sub);
    assert_eq!(read(&key.to_bytes().unwrap()).err(), Some(Error::TooLarge), "one more");
}

/// rPGP passes over a secret subkey of a version it doesn't read, and one no signature binds:
/// the file still holds it, so it isn't said to be protected.
#[test]
fn a_secret_part_that_cant_be_examined_refuses_the_key() {
    let mut key = secret(ALICE, Make { subkey: true, ..Make::default() });
    let mut unbound = Vec::new();
    key.secret_subkeys[0].key.to_writer_with_header(&mut unbound).unwrap();
    let password: Password = "correct horse".into();
    let s2k = |seed| {
        let mut iv = [0u8; 16];
        rand::Rng::fill_bytes(&mut StdRng::seed_from_u64(seed), &mut iv);
        S2kParams::Cfb {
            sym_alg: pgp::crypto::sym::SymmetricKeyAlgorithm::AES256,
            s2k: StringToKey::new_iterated(&mut StdRng::seed_from_u64(seed), Default::default(), 0),
            iv: iv.to_vec().into(),
        }
    };
    key.primary_key.set_password_with_s2k(&password, s2k(3)).unwrap();
    key.secret_subkeys[0].key.set_password_with_s2k(&password, s2k(4)).unwrap();
    let bytes = key.to_bytes().unwrap();
    assert!(read(&bytes).unwrap().protected);
    for (part, what) in [(packet(7, &[9, 0, 0, 0, 1, 27, 1, 2, 3]), "of a version not known"), (unbound, "bound by no signature")] {
        assert_eq!(read(&[bytes.clone(), part].concat()).err(), Some(Error::Unreadable), "{what}");
    }
}

/// An Argon2 derivation costs what the file says it does: only a cheap one is tried.
#[test]
fn a_costly_derivation_is_not_tried() {
    let params = |t, m_enc| S2kParams::Aead {
        sym_alg: pgp::crypto::sym::SymmetricKeyAlgorithm::AES256,
        aead_mode: pgp::crypto::aead::AeadAlgorithm::Ocb,
        s2k: StringToKey::new_argon2(&mut StdRng::seed_from_u64(5), t, 1, m_enc),
        nonce: vec![0; 15].into(),
    };
    assert!(bounded(&params(8, 18)));
    assert!(!bounded(&params(9, 18)), "a pass more");
    assert!(!bounded(&params(8, 19)), "twice the memory");
}
