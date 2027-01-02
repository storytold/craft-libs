//! Keys over time: revocations that are never lost, expiry of the primary key and of
//! self-signatures, and the cost of reading keys.

use pgp::composed::{SignedPublicKey, SignedPublicSubKey, SignedSecretKey};
use pgp::packet::{RevocationCode, SignatureType, SubpacketData};
use pgp::ser::Serialize;
use pgp::types::{ExpirationDuration, PacketHeaderVersion, Password, SignedUser, Tag};

use crate::fixtures::*;
use crate::keys::{Budget, max_checks, with_max_checks};
use crate::{CantCheck, Fingerprint, KeyRing, NotVerified, Outcome, PublicKey, verify};

const ALICE: &str = "Alice <alice@example.org>";

/// An expiry `n` seconds after the time it counts from.
fn seconds(n: u32) -> ExpirationDuration {
    ExpirationDuration::from_secs(std::num::NonZero::new(n).unwrap())
}

fn yes(_: &Fingerprint, _: &str) -> bool {
    true
}

fn outcome(message: &[u8], from: &str, keys: &KeyRing) -> Outcome {
    verify(message, from, keys, LATER, yes).unwrap().outcome
}

fn revoked(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::CantCheck { why: CantCheck::KeyRevoked, .. })
}

/// The subkey that made the signature didn't sign back that it belongs to the key.
fn not_signing(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::CantCheck { why: CantCheck::NotASigningKey, .. })
}

/// `secret`'s public key revoked at `at`, for `reason` (none: no reason given).
fn key_revoked(secret: &SignedSecretKey, at: u32, reason: Option<RevocationCode>) -> SignedPublicKey {
    let mut key = SignedPublicKey::from(secret.clone());
    let extra = reason.map(|r| SubpacketData::RevocationReason(r, Vec::new().into())).into_iter().collect();
    let sig = config(&secret.primary_key, SignatureType::KeyRevocation, at, extra)
        .sign_key(&secret.primary_key, &Password::empty(), &key.primary_key)
        .unwrap();
    key.details.revocation_signatures.push(sig);
    key
}

/// `secret`'s public key with its first subkey revoked at `at`.
fn subkey_revoked(secret: &SignedSecretKey, at: u32) -> SignedPublicKey {
    let mut key = SignedPublicKey::from(secret.clone());
    let sig = config(&secret.primary_key, SignatureType::SubkeyRevocation, at, vec![])
        .sign_subkey_binding(&secret.primary_key, &key.primary_key, &Password::empty(), &key.public_subkeys[0].key)
        .unwrap();
    key.public_subkeys[0].signatures.push(sig);
    key
}

/// `secret`'s public key with a new self-signature on its User ID number `user`, made at `at`.
fn recertified(secret: &SignedSecretKey, key: &mut SignedPublicKey, user: usize, at: u32, extra: Vec<SubpacketData>) {
    let id = key.details.users[user].id.clone();
    let sig = config(&secret.primary_key, SignatureType::CertPositive, at, extra)
        .sign_certification(&secret.primary_key, &key.primary_key, &Password::empty(), Tag::UserId, &id)
        .unwrap();
    key.details.users[user].signatures.push(sig);
}

#[test]
fn a_copy_without_the_revocation_never_undoes_it() {
    let alice = secret(ALICE, Make::default());
    let mut keys = ring_of(&key_revoked(&alice, made(&alice), None));
    assert!(!keys.insert(public(&alice)), "nothing new in the copy");
    assert!(keys.keys()[0].revoked());
    assert!(revoked(&outcome(&signed_message(&alice, pgp::crypto::hash::HashAlgorithm::Sha256), ALICE, &keys)));
}

#[test]
fn a_copy_that_brings_a_revocation_always_counts() {
    let alice = secret(ALICE, Make::default());
    let mut keys = ring_of(&SignedPublicKey::from(alice.clone()));
    let copy = PublicKey::parse(&key_revoked(&alice, made(&alice), None).to_bytes().unwrap()).unwrap().remove(0);
    assert!(keys.insert(copy));
    assert!(keys.keys()[0].revoked());
}

#[test]
fn a_copy_with_a_subkey_revocation_stripped_never_undoes_it() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let mut keys = ring_of(&subkey_revoked(&alice, made(&alice)));
    let message = signed_at(&alice, made(&alice) + 100);
    assert!(revoked(&outcome(&message, ALICE, &keys)));
    keys.insert(public(&alice));
    assert!(revoked(&outcome(&message, ALICE, &keys)));
}

/// A copy may bring a subkey's revocation without the signature that binds the subkey.
#[test]
fn a_copy_that_brings_a_subkey_revocation_without_its_binding_counts() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let message = signed_at(&alice, made(&alice) + 100);
    let mut only = subkey_revoked(&alice, made(&alice));
    only.public_subkeys[0].signatures.retain(|s| s.typ() == Some(SignatureType::SubkeyRevocation));
    let copy = PublicKey::parse(&only.to_bytes().unwrap()).unwrap().remove(0);
    let mut keys = ring_of(&SignedPublicKey::from(alice.clone()));
    assert!(matches!(outcome(&message, ALICE, &keys), Outcome::Verified(_)));
    assert!(keys.insert(copy.clone()), "it is new");
    assert!(revoked(&outcome(&message, ALICE, &keys)));
    // The copy first, kept and read back, then the key.
    let mut keys: KeyRing = PublicKey::parse(&copy.to_bytes()).unwrap().into_iter().collect();
    assert!(keys.insert(public(&alice)));
    assert!(revoked(&outcome(&message, ALICE, &keys)));
}

/// One key with the same subkey in it twice, either copy the revoked one, with its binding
/// signature or without it.
#[test]
fn a_revocation_on_either_copy_of_a_subkey_counts() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let message = signed_at(&alice, made(&alice) + 100);
    let good = SignedPublicKey::from(alice.clone()).public_subkeys.remove(0);
    let key = subkey_revoked(&alice, made(&alice));
    let revoked_copy = key.public_subkeys[0].clone();
    let mut only = revoked_copy.clone();
    only.signatures.retain(|s| s.typ() == Some(SignatureType::SubkeyRevocation));
    let with = |copies: Vec<_>| ring_of(&SignedPublicKey { public_subkeys: copies, ..key.clone() });
    assert!(matches!(outcome(&message, ALICE, &with(vec![good.clone(), good.clone()])), Outcome::Verified(_)));
    for copies in [vec![good.clone(), revoked_copy.clone()], vec![revoked_copy, good.clone()], vec![good.clone(), only.clone()], vec![only, good]] {
        let keys = with(copies);
        assert!(revoked(&outcome(&message, ALICE, &keys)));
        // What is kept of it is revoked too, whichever copies those are.
        let kept = &keys.keys()[0].inner().public_subkeys;
        assert!(!kept.is_empty() && kept.iter().all(|s| s.signatures.iter().any(|s| s.typ() == Some(SignatureType::SubkeyRevocation))));
    }
}

#[test]
fn the_primary_keys_expiry_and_revocation_hold_for_its_subkeys() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let t = made(&alice);
    // The newest self-signature says the key expires 50 seconds after it was made.
    let mut key = SignedPublicKey::from(alice.clone());
    recertified(&alice, &mut key, 0, t + 10, vec![SubpacketData::KeyExpirationTime(seconds(50))]);
    let keys = ring_of(&key);
    assert!(matches!(outcome(&signed_at(&alice, t + 20), ALICE, &keys), Outcome::Verified(_)));
    assert!(matches!(outcome(&signed_at(&alice, t + 100), ALICE, &keys), Outcome::CantCheck { why: CantCheck::KeyExpired, .. }));
    // A revoked primary key undoes its subkey's signatures.
    assert!(revoked(&outcome(&signed_at(&alice, t + 20), ALICE, &ring_of(&key_revoked(&alice, t + 50, None)))));
}

#[test]
fn a_soft_revocation_undoes_only_what_was_signed_after_it() {
    let alice = secret(ALICE, Make::default());
    let t = made(&alice);
    for reason in [RevocationCode::KeySuperseded, RevocationCode::KeyRetired] {
        let keys = ring_of(&key_revoked(&alice, t + 50, Some(reason)));
        assert!(matches!(outcome(&signed_at(&alice, t + 20), ALICE, &keys), Outcome::Verified(_)));
        assert!(revoked(&outcome(&signed_at(&alice, t + 100), ALICE, &keys)));
    }
    // Compromised, or no reason: everything it ever signed.
    for reason in [Some(RevocationCode::KeyCompromised), None] {
        let keys = ring_of(&key_revoked(&alice, t + 50, reason));
        assert!(revoked(&outcome(&signed_at(&alice, t + 20), ALICE, &keys)));
    }
}

#[test]
fn an_expired_user_id_self_signature_takes_its_address_away() {
    let alice = secret(ALICE, Make { alias: true, ..Make::default() });
    let t = made(&alice);
    let mut key = SignedPublicKey::from(alice.clone());
    let alias = key.details.users.iter().position(|u| u.id.id().starts_with(b"Alias")).unwrap();
    // The alias's newest self-signature expires 50 seconds after it was made; then a newer one
    // on the primary User ID that doesn't, so that the key itself stays valid.
    recertified(&alice, &mut key, alias, t + 10, vec![SubpacketData::SignatureExpirationTime(seconds(50))]);
    recertified(&alice, &mut key, 1 - alias, t + 20, vec![]);
    let keys = ring_of(&key);
    let from_alias = |at| outcome(&signed_at(&alice, at), "alias@example.org", &keys);
    assert!(matches!(from_alias(t + 30), Outcome::Verified(_)));
    let Outcome::Valid { why, .. } = from_alias(t + 100) else { panic!() };
    assert_eq!(why, NotVerified { address_differs: true, ..NotVerified::default() });
}

#[test]
fn an_expired_subkey_binding_stops_the_subkey() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let t = made(&alice);
    let mut key = SignedPublicKey::from(alice.clone());
    let back = key.public_subkeys[0].signatures[0].embedded_signature().unwrap().clone();
    let mut flags = pgp::packet::KeyFlags::default();
    flags.set_sign(true);
    let extra =
        vec![SubpacketData::KeyFlags(flags), SubpacketData::SignatureExpirationTime(seconds(50)), SubpacketData::EmbeddedSignature(Box::new(back))];
    let binding = config(&alice.primary_key, SignatureType::SubkeyBinding, t + 10, extra)
        .sign_subkey_binding(&alice.primary_key, &key.primary_key, &Password::empty(), &key.public_subkeys[0].key)
        .unwrap();
    key.public_subkeys[0].signatures.push(binding);
    let keys = ring_of(&key);
    assert!(matches!(outcome(&signed_at(&alice, t + 30), ALICE, &keys), Outcome::Verified(_)));
    assert!(matches!(outcome(&signed_at(&alice, t + 100), ALICE, &keys), Outcome::CantCheck { why: CantCheck::KeyExpired, .. }));
}

#[test]
fn rsa_under_2048_bits_is_too_weak_to_trust() {
    use pgp::composed::SignedKeyDetails;
    use pgp::crypto::public_key::PublicKeyAlgorithm;
    use pgp::packet::{PubKeyInner, PublicKey as Packet, SecretKey, UserId};
    use pgp::types::{KeyVersion, PlainSecretParams, PublicParams, RsaPublicParams, SecretParams, SignedUser, Timestamp};
    use rand::SeedableRng;
    // rPGP won't make a key this small, so it is put together from one the rsa crate makes.
    let private = rsa::PrivateKey::new(&mut rand::rngs::StdRng::seed_from_u64(3), 1024).unwrap();
    let t = 1_704_067_200;
    let public_params = PublicParams::RSA(RsaPublicParams { key: private.to_public_key() });
    let inner = PubKeyInner::new(KeyVersion::V4, PublicKeyAlgorithm::RSA, Timestamp::from_secs(t), None, public_params).unwrap();
    let packet = Packet::from_inner(inner).unwrap();
    let secret = SecretKey::new(packet.clone(), SecretParams::Plain(PlainSecretParams::RSA(private.into()))).unwrap();
    let id = UserId::from_str(Default::default(), ALICE).unwrap();
    let mut flags = pgp::packet::KeyFlags::default();
    flags.set_sign(true);
    flags.set_certify(true);
    let cert = config(&secret, SignatureType::CertPositive, t, vec![SubpacketData::KeyFlags(flags)])
        .sign_certification(&secret, &packet, &Password::empty(), Tag::UserId, &id)
        .unwrap();
    let key = SignedPublicKey::new(packet, SignedKeyDetails::new(vec![], vec![], vec![SignedUser::new(id, vec![cert])], vec![]), vec![]);
    let keys = ring_of(&key);
    let sig = config(&secret, SignatureType::Binary, t + 1, vec![]).sign(&secret, &Password::empty(), SIGNED_PART.as_bytes()).unwrap();
    let armour = pgp::composed::DetachedSignature::new(sig).to_armored_string(Default::default()).unwrap();
    let out = outcome(&pgp_mime("alice@example.org", SIGNED_PART, &armour), ALICE, &keys);
    assert!(matches!(out, Outcome::CantCheck { why: CantCheck::WeakAlgorithm("RSA under 2048 bits"), .. }), "{out:?}");
}

#[test]
fn reading_keys_stops_when_its_budget_or_room_runs_out() {
    let block = armoured_public(&secret(ALICE, Make::default()));
    let many = block.repeat(20);
    // At most 16 keys from one call, however many blocks.
    assert_eq!(PublicKey::parse(many.as_bytes()).unwrap().len(), 16);
    // A budget of checks shared by everything one call reads: the key that would overspend it is
    // left out, whole, and so is every key after it.
    let mut budget = Budget::new(2);
    let read = PublicKey::parse_with(block.repeat(4).as_bytes(), &mut budget).unwrap();
    assert_eq!(read.len(), 2);
    assert!(budget.starved);
}

/// A signature of `typ` that names Alice's key as its issuer but is made by Mallory's: junk
/// anybody can add to a copy of Alice's key.
fn forged(
    alice: &SignedSecretKey,
    mallory: &SignedSecretKey,
    typ: SignatureType,
    at: u32,
    extra: Vec<SubpacketData>,
) -> pgp::packet::SignatureConfig {
    use pgp::types::KeyDetails;
    let mut config = config(&mallory.primary_key, typ, at, extra);
    for p in &mut config.hashed_subpackets {
        if matches!(p.data, SubpacketData::IssuerFingerprint(_)) {
            *p = pgp::packet::Subpacket::regular(SubpacketData::IssuerFingerprint(alice.primary_key.fingerprint())).unwrap();
        }
    }
    config
}

/// Inserts `bytes` as a copy of a key, when they read as one.
fn offer(keys: &mut KeyRing, bytes: &[u8]) {
    for key in PublicKey::parse(bytes).unwrap_or_default() {
        keys.insert(key);
    }
}

#[test]
fn a_copy_with_junk_subkey_bindings_from_the_future_never_pushes_out_the_real_one() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let mallory = secret("Mallory <mallory@example.org>", Make { seed: 6, ..Make::default() });
    let mut copy = SignedPublicKey::from(alice.clone());
    let mut flags = pgp::packet::KeyFlags::default();
    flags.set_sign(true);
    for i in 0..64 {
        // Dated 2096.
        let junk = forged(&alice, &mallory, SignatureType::SubkeyBinding, 4_000_000_000 + i, vec![SubpacketData::KeyFlags(flags.clone())])
            .sign_subkey_binding(&mallory.primary_key, &copy.primary_key, &Password::empty(), &copy.public_subkeys[0].key)
            .unwrap();
        copy.public_subkeys[0].signatures.push(junk);
    }
    let junk = copy.to_bytes().unwrap();
    let message = signed_at(&alice, made(&alice) + 10);
    // Either way round, the real key stays whole, and nothing of the junk is kept.
    for first_real in [true, false] {
        let mut keys = KeyRing::new();
        if first_real {
            keys.insert(public(&alice));
            offer(&mut keys, &junk);
        } else {
            offer(&mut keys, &junk);
            keys.insert(public(&alice));
        }
        assert!(matches!(outcome(&message, ALICE, &keys), Outcome::Verified(_)), "real first: {first_real}");
        assert_eq!(keys.keys()[0].to_bytes(), public(&alice).to_bytes());
    }
}

#[test]
fn a_copy_that_costs_more_checks_than_a_key_may_is_refused_not_cut_short() {
    // Forging and checking more signatures than the cap: nightly only. The revocation test below
    // proves the same refusal with a smaller cap at the gate.
    if !craft_testkit::hostile::full_run("a key with more signatures than one may cost checks") {
        return;
    }
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let mallory = secret("Mallory <mallory@example.org>", Make { seed: 6, ..Make::default() });
    assert_eq!(max_checks(), 512);
    let real = public(&alice);
    let message = signed_at(&alice, made(&alice) + 10);
    let nine_checks = with_max_checks(8, || {
        assert_eq!(max_checks(), 8);
        let mut copy = SignedPublicKey::from(alice.clone());
        assert_eq!(copy.details.users.len(), 1);
        assert_eq!(copy.public_subkeys.len(), 1);
        // Junk User IDs with junk certifications before the subkey: checking them all would leave
        // no checks for the subkey's binding. Five users with two forged certs need 13 slots,
        // including the real user's certification, the subkey binding and its back-signature.
        for n in 0..5 {
            let id = pgp::packet::UserId::from_str(Default::default(), format!("Alice {n} <alice@example.org>")).unwrap();
            let sigs = (0..2)
                .map(|i| {
                    forged(&alice, &mallory, SignatureType::CertPositive, made(&alice) + i, vec![])
                        .sign_certification(&mallory.primary_key, &copy.primary_key, &Password::empty(), Tag::UserId, &id)
                        .unwrap()
                })
                .collect();
            copy.details.users.push(pgp::types::SignedUser::new(id, sigs));
        }
        let junk = copy.to_bytes().unwrap();
        assert!(PublicKey::parse(&junk).is_err(), "a key not checked whole is no key");
        let mut keys = KeyRing::new();
        keys.insert(public(&alice));
        offer(&mut keys, &junk);
        assert!(matches!(outcome(&signed_at(&alice, made(&alice) + 10), ALICE, &keys), Outcome::Verified(_)));

        // Reuse one actual forged packet per junk user: five unsuccessful checks plus the
        // genuine key's three checks must still reach and verify the signing subkey.
        let mut exact = SignedPublicKey::from(alice.clone());
        for user in copy.details.users.iter().skip(1) {
            assert_eq!(user.signatures.len(), 2);
            exact.details.users.push(pgp::types::SignedUser::new(user.id.clone(), vec![user.signatures[0].clone()]));
        }
        let accepted = PublicKey::parse(&exact.to_bytes().unwrap()).unwrap();
        assert_eq!(accepted.len(), 1);
        assert_eq!(accepted[0].to_bytes(), real.to_bytes(), "discard only the forged certifications");
        let keys: KeyRing = accepted.into_iter().collect();
        assert!(matches!(outcome(&message, ALICE, &keys), Outcome::Verified(_)));

        // A sixth existing forged packet costs the last slot needed by the back-signature:
        // refuse the whole key, rather than returning one with an unusable signing subkey.
        exact.details.users[1].signatures.push(copy.details.users[1].signatures[1].clone());
        let nine = exact.to_bytes().unwrap();
        assert!(PublicKey::parse(&nine).is_err(), "nine checks do not fit an eight-check key budget");
        nine
    });
    // Leaving the scope restores the real default, through both its getter and its consumer.
    assert_eq!(max_checks(), 512);
    let restored = PublicKey::parse(&nine_checks).unwrap();
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].to_bytes(), real.to_bytes());
    let keys: KeyRing = restored.into_iter().collect();
    assert!(matches!(outcome(&message, ALICE, &keys), Outcome::Verified(_)));
}

#[test]
fn a_key_whose_revocations_or_the_calls_budget_run_out_is_refused() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let mallory = secret("Mallory <mallory@example.org>", Make { seed: 6, ..Make::default() });
    // More revocations than are checked: one left unchecked could be the real one.
    let mut copy = SignedPublicKey::from(alice.clone());
    for i in 0..257 {
        let junk = forged(&alice, &mallory, SignatureType::KeyRevocation, made(&alice) + i, vec![])
            .sign_key(&mallory.primary_key, &Password::empty(), &copy.primary_key)
            .unwrap();
        copy.details.revocation_signatures.push(junk);
    }
    assert!(PublicKey::parse(&copy.to_bytes().unwrap()).is_err());
    // The call's budget runs out after the User ID, before the subkey.
    let bytes = SignedPublicKey::from(alice).to_bytes().unwrap();
    assert!(PublicKey::parse_with(&bytes, &mut Budget::new(1)).is_err());
    assert!(PublicKey::parse_with(&bytes, &mut Budget::new(3)).is_ok());
}

#[test]
fn a_user_id_certified_again_after_its_revocation_is_the_keys_again() {
    let alice = secret(ALICE, Make::default());
    let t = made(&alice);
    let mut key = SignedPublicKey::from(alice.clone());
    let id = key.details.users[0].id.clone();
    let revocation = config(&alice.primary_key, SignatureType::CertRevocation, t + 10, vec![])
        .sign_certification(&alice.primary_key, &key.primary_key, &Password::empty(), Tag::UserId, &id)
        .unwrap();
    key.details.users[0].signatures.push(revocation);
    let revoked = ring_of(&key);
    assert!(revoked.keys()[0].addresses().is_empty(), "revoked");
    // Certified again in the same second as the revocation: which came last isn't known, so it
    // stays revoked.
    let mut tie = key.clone();
    recertified(&alice, &mut tie, 0, t + 10, vec![]);
    assert!(ring_of(&tie).keys()[0].addresses().is_empty(), "same second");
    recertified(&alice, &mut key, 0, t + 20, vec![]);
    assert_eq!(ring_of(&key).keys()[0].addresses(), ["alice@example.org".to_string()]);
}

/// Two User IDs of one key with the same address: it is the key's while either's self-signature
/// holds, whichever comes first.
#[test]
fn an_address_of_two_user_ids_holds_as_long_as_either() {
    let alice = secret(ALICE, Make::default());
    let t = made(&alice);
    let whole = SignedPublicKey::from(alice.clone());
    let user = |name: &str, expiry: Option<ExpirationDuration>| {
        let id = pgp::packet::UserId::from_str(Default::default(), format!("{name} <both@example.org>")).unwrap();
        let extra = expiry.map(SubpacketData::SignatureExpirationTime).into_iter().collect();
        let sig = config(&alice.primary_key, SignatureType::CertPositive, t, extra)
            .sign_certification(&alice.primary_key, &whole.primary_key, &Password::empty(), Tag::UserId, &id)
            .unwrap();
        SignedUser::new(id, vec![sig])
    };
    let (short, long, always) = (user("A", Some(seconds(50))), user("B", Some(seconds(100))), user("C", None));
    let has = |users: [&SignedUser; 2], at: u32| {
        let mut key = whole.clone();
        // (The key's own User ID has the newest self-signature, without an expiry.)
        recertified(&alice, &mut key, 0, t + 1, vec![]);
        key.details.users.extend(users.map(SignedUser::clone));
        let keys = ring_of(&key);
        assert_eq!(keys.keys()[0].addresses(), ["alice@example.org".to_string(), "both@example.org".to_string()]);
        keys.keys()[0].has_address_at("both@example.org", u64::from(t + at))
    };
    for users in [[&short, &long], [&long, &short]] {
        assert!(has(users, 70), "the one that ends later still holds");
        assert!(!has(users, 100), "both have ended");
    }
    for users in [[&short, &always], [&always, &short]] {
        assert!(has(users, 100), "one never ends");
    }
}

/// A revocation of version 3 or 2 (RFC 9580 §5.2.2) by the key itself counts, of the key, of a User
/// ID and of a subkey.
#[test]
fn a_revocation_of_an_old_version_counts() {
    use pgp::crypto::hash::HashAlgorithm;
    use pgp::packet::{Signature, SignatureConfig};
    use pgp::types::{KeyDetails, SigningKey};
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let key = SignedPublicKey::from(alice.clone());
    let primary = &alice.primary_key;
    // What a signature over a key hashes of it: 0x99, its length in two octets, its packet's body.
    let hashed = |body: Vec<u8>| [&[0x99][..], &(body.len() as u16).to_be_bytes(), &body].concat();
    let whole = hashed(key.primary_key.to_bytes().unwrap());
    let packets = |typ: SignatureType, over: &[u8]| {
        let at = made(&alice) + 1;
        let data = [over, &[u8::from(typ)], &at.to_be_bytes()].concat();
        let digest = HashAlgorithm::Sha256.digest(&data).unwrap();
        let config =
            SignatureConfig::v3(typ, primary.algorithm(), HashAlgorithm::Sha256, pgp::types::Timestamp::from_secs(at), primary.legacy_key_id());
        let made = primary.sign(&Password::empty(), HashAlgorithm::Sha256, &digest).unwrap();
        let body = Signature::from_config(config, [digest[0], digest[1]], made).unwrap().to_bytes().unwrap();
        // The version isn't signed: the same signature is one of version 2 as well.
        [body.clone(), [&[2][..], &body[1..]].concat()].map(|body| crate::vector_tests::packet(2, &body))
    };
    let mut start = Vec::new();
    pgp::packet::PacketTrait::to_writer_with_header(&key.primary_key, &mut start).unwrap();
    let bytes = key.to_bytes().unwrap();
    let message = signed_at(&alice, made(&alice) + 100);
    let read = |bytes: &[u8]| -> KeyRing { PublicKey::parse(bytes).unwrap().into_iter().collect() };
    for revocation in packets(SignatureType::KeyRevocation, &whole) {
        let keys = read(&[&start[..], &revocation, &bytes[start.len()..]].concat());
        assert!(keys.keys()[0].revoked());
        assert!(PublicKey::parse(&keys.keys()[0].to_bytes()).unwrap()[0].revoked(), "kept and read back");
    }
    let subkey = hashed(key.public_subkeys[0].key.to_bytes().unwrap());
    for revocation in packets(SignatureType::SubkeyRevocation, &[whole.clone(), subkey].concat()) {
        assert!(revoked(&outcome(&message, ALICE, &read(&[&bytes[..], &revocation].concat()))));
    }
    // (Without the subkey, so that the User ID's signatures are the last ones.)
    let bytes = SignedPublicKey { public_subkeys: Vec::new(), ..key.clone() }.to_bytes().unwrap();
    for revocation in packets(SignatureType::CertRevocation, &[&whole[..], key.details.users[0].id.id()].concat()) {
        assert!(read(&[&bytes[..], &revocation].concat()).keys()[0].addresses().is_empty());
    }
}

/// `alice`'s public key with User IDs number `range`, each certified with 60 000 bytes more: in the
/// unhashed area of the signature, or in the hashed one.
fn large(alice: &SignedSecretKey, range: std::ops::Range<u32>, unhashed: bool) -> SignedPublicKey {
    let mut key = SignedPublicKey::from(alice.clone());
    let notation =
        || SubpacketData::Notation(pgp::packet::Notation { readable: false, name: "large@example.org".into(), value: vec![7u8; 60_000].into() });
    for n in range {
        let id = pgp::packet::UserId::from_str(Default::default(), format!("Alice <a{n}@example.org>")).unwrap();
        let hashed = if unhashed { vec![] } else { vec![notation()] };
        let mut sig = config(&alice.primary_key, SignatureType::CertPositive, made(alice), hashed)
            .sign_certification(&alice.primary_key, &key.primary_key, &Password::empty(), Tag::UserId, &id)
            .unwrap();
        if unhashed {
            sig.unhashed_subpacket_push(pgp::packet::Subpacket::regular(notation()).unwrap()).unwrap();
        }
        key.details.users.push(SignedUser::new(id, vec![sig]));
    }
    key
}

/// The unhashed area of a signature isn't signed, so a copy of the key may have anything there:
/// what doesn't name the issuer isn't kept, and two copies join into a key that is read back.
#[test]
fn what_anybody_can_add_to_a_signature_is_not_kept() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let read = |key: &SignedPublicKey| PublicKey::parse(&key.to_bytes().unwrap()).unwrap().remove(0);
    let mut keys: KeyRing = std::iter::once(read(&large(&alice, 0..10, true))).collect();
    assert!(keys.insert(read(&large(&alice, 10..20, true))));
    let joined = &keys.keys()[0];
    let back = PublicKey::parse(&joined.to_bytes()).unwrap().remove(0);
    assert_eq!(back.addresses().len(), 21);
    assert_eq!(back.to_bytes(), joined.to_bytes());

    // The key id that names the issuer stays, and another one doesn't; so in the subkey's signature
    // back to the primary key, there or in the binding's unhashed area.
    let mut key = SignedPublicKey::from(alice.clone());
    let id = |id: pgp::types::KeyId| pgp::packet::Subpacket::regular(SubpacketData::IssuerKeyId(id)).unwrap();
    let own = pgp::types::KeyDetails::legacy_key_id(&key.primary_key);
    let other = pgp::types::KeyId::from([7; 8]);
    let ids = |key: &PublicKey| -> Vec<pgp::types::KeyId> {
        let config = key.inner().details.users[0].signatures[0].config().unwrap();
        let id = |p: &pgp::packet::Subpacket| match p.data {
            SubpacketData::IssuerKeyId(id) => id,
            _ => panic!("{p:?}"),
        };
        config.unhashed_subpackets().map(id).collect()
    };
    let mut flags = pgp::packet::KeyFlags::default();
    flags.set_sign(true);
    let sub = &key.public_subkeys[0];
    let mut back = sub.signatures[0].embedded_signature().unwrap().clone();
    back.unhashed_subpacket_push(id(other)).unwrap();
    let mut binding = config(&alice.primary_key, SignatureType::SubkeyBinding, made(&alice) + 1, vec![SubpacketData::KeyFlags(flags)])
        .sign_subkey_binding(&alice.primary_key, &key.primary_key, &Password::empty(), &sub.key)
        .unwrap();
    binding.unhashed_subpacket_push(pgp::packet::Subpacket::regular(SubpacketData::EmbeddedSignature(Box::new(back))).unwrap()).unwrap();
    key.public_subkeys[0].signatures = vec![binding];
    recertified(&alice, &mut key, 0, made(&alice) + 1, vec![]);
    let sig = key.details.users[0].signatures.last_mut().unwrap();
    for id in [id(other), id(own), id(own)] {
        sig.unhashed_subpacket_push(id).unwrap();
    }
    let kept = read(&key);
    assert_eq!(ids(&kept), [own]);
    let back = kept.inner().public_subkeys[0].signatures[0].embedded_signature().unwrap();
    assert!(!back.issuer_key_id().contains(&&other));
    let keys: KeyRing = std::iter::once(kept).collect();
    assert!(matches!(outcome(&signed_at(&alice, made(&alice) + 10), ALICE, &keys), Outcome::Verified(_)));
}

/// Two copies the owner signed that are too large as one key: the ring keeps the one it holds, and
/// takes the revocations from the other.
#[test]
fn copies_too_large_together_leave_the_key_readable_and_its_revocations_count() {
    let alice = secret(ALICE, Make::default());
    let read = |key: &SignedPublicKey| PublicKey::parse(&key.to_bytes().unwrap()).unwrap().remove(0);
    let mut keys: KeyRing = std::iter::once(read(&large(&alice, 0..10, false))).collect();
    let mut copy = large(&alice, 10..20, false);
    assert!(!keys.insert(read(&copy)), "too large with it");
    let own = copy.details.users[0].id.clone();
    let of_user = config(&alice.primary_key, SignatureType::CertRevocation, made(&alice) + 1, vec![])
        .sign_certification(&alice.primary_key, &copy.primary_key, &Password::empty(), Tag::UserId, &own)
        .unwrap();
    copy.details.users[0].signatures.push(of_user);
    assert!(keys.keys()[0].has_address(ALICE));
    assert!(keys.insert(read(&copy)));
    assert!(!keys.keys()[0].has_address(ALICE), "its User ID is revoked");
    recertified(&alice, &mut copy, 0, made(&alice) + 2, vec![]);
    assert!(keys.insert(read(&copy)));
    assert!(keys.keys()[0].has_address(ALICE));
    let revocation = config(&alice.primary_key, SignatureType::KeyRevocation, made(&alice) + 1, vec![])
        .sign_key(&alice.primary_key, &Password::empty(), &copy.primary_key)
        .unwrap();
    copy.details.revocation_signatures.push(revocation);
    assert!(keys.insert(read(&copy)));
    let back = PublicKey::parse(&keys.keys()[0].to_bytes()).unwrap().remove(0);
    assert!(back.revoked());
    assert!(back.has_address("a0@example.org") && !back.has_address("a10@example.org"));
}

#[test]
fn oversized_recertifications_leave_the_ring_key_readable() {
    let alice = secret(ALICE, Make::default());
    let read = |key: &SignedPublicKey| PublicKey::parse(&key.to_bytes().unwrap()).unwrap().remove(0);
    let mut keys: KeyRing = std::iter::once(read(&large(&alice, 0..10, false))).collect();
    let mut copy = large(&alice, 10..20, false);
    let value = vec![7u8; 60_000].into();
    let notation = SubpacketData::Notation(pgp::packet::Notation { readable: false, name: "large@example.org".into(), value });
    let at = made(&alice);
    for user in 1..copy.details.users.len() {
        let id = &copy.details.users[user].id;
        let revocation = config(&alice.primary_key, SignatureType::CertRevocation, at + 1, vec![])
            .sign_certification(&alice.primary_key, &copy.primary_key, &Password::empty(), Tag::UserId, id)
            .unwrap();
        copy.details.users[user].signatures = vec![revocation];
        recertified(&alice, &mut copy, user, at + 2, vec![notation.clone()]);
    }
    assert!(keys.insert(read(&copy)));
    let back = PublicKey::parse(&keys.keys()[0].to_bytes()).unwrap().remove(0);
    assert!(back.has_address("a0@example.org"));
    assert!(!back.has_address("a10@example.org"));
}

/// One key with the same User ID in it twice, its header written in either way: what the
/// signatures on both copies say holds for it.
#[test]
fn a_revocation_on_either_copy_of_a_user_id_counts() {
    let alice = secret(ALICE, Make::default());
    let t = made(&alice);
    let key = SignedPublicKey::from(alice.clone());
    let good = key.details.users[0].clone();
    let revocation = config(&alice.primary_key, SignatureType::CertRevocation, t + 10, vec![])
        .sign_certification(&alice.primary_key, &key.primary_key, &Password::empty(), Tag::UserId, &good.id)
        .unwrap();
    let mut both = good.clone();
    both.signatures.push(revocation.clone());
    let with = |copies: &[&SignedUser]| {
        let mut key = key.clone();
        key.details.users = copies.iter().map(|&u| u.clone()).collect();
        ring_of(&key)
    };
    let old_header = pgp::packet::UserId::from_str(PacketHeaderVersion::Old, ALICE).unwrap();
    for id in [good.id.clone(), old_header] {
        let only = SignedUser::new(id.clone(), vec![revocation.clone()]);
        let both = SignedUser::new(id, both.signatures.clone());
        for copies in [[&good, &both], [&both, &good], [&good, &only], [&only, &good]] {
            let keys = with(&copies);
            assert!(keys.keys()[0].addresses().is_empty());
            assert_eq!(keys.for_address(ALICE).count(), 0);
            assert_eq!(keys.keys()[0].inner().details.users.len(), 1, "kept once");
            // Kept, read back and joined with a copy that lacks the revocation, it stays revoked.
            let mut again: KeyRing = PublicKey::parse(&keys.keys()[0].to_bytes()).unwrap().into_iter().collect();
            again.insert(public(&alice));
            assert!(again.keys()[0].addresses().is_empty());
        }
    }
    // Certified again on one copy after the revocation on the other.
    let mut later = key.clone();
    recertified(&alice, &mut later, 0, t + 20, vec![]);
    let later = later.details.users.remove(0);
    for copies in [[&later, &both], [&both, &later]] {
        assert_eq!(with(&copies).keys()[0].addresses(), ["alice@example.org".to_string()]);
    }
}

/// A subkey's signature back to the primary key may be in the unhashed area, where anybody can
/// take it away: a copy without it doesn't stop the subkey.
#[test]
fn a_copy_of_a_subkey_without_its_back_signature_never_stops_it() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let message = signed_at(&alice, made(&alice) + 10);
    let key = SignedPublicKey::from(alice.clone());
    let sub = &key.public_subkeys[0];
    let back = sub.signatures[0].embedded_signature().unwrap().clone();
    let mut flags = pgp::packet::KeyFlags::default();
    flags.set_sign(true);
    let without = config(&alice.primary_key, SignatureType::SubkeyBinding, made(&alice), vec![SubpacketData::KeyFlags(flags)])
        .sign_subkey_binding(&alice.primary_key, &key.primary_key, &Password::empty(), &sub.key)
        .unwrap();
    let mut with = without.clone();
    with.unhashed_subpacket_push(pgp::packet::Subpacket::regular(SubpacketData::EmbeddedSignature(Box::new(back))).unwrap()).unwrap();
    let copy = |sig| SignedPublicSubKey::new(sub.key.clone(), vec![sig]);
    let of = |copies: Vec<SignedPublicSubKey>| SignedPublicKey { public_subkeys: copies, ..key.clone() };
    let (good, bad) = (copy(with), copy(without));
    assert!(matches!(outcome(&message, ALICE, &ring_of(&of(vec![good.clone()]))), Outcome::Verified(_)));
    assert!(not_signing(&outcome(&message, ALICE, &ring_of(&of(vec![bad.clone()])))));
    for [first, second] in [[good.clone(), bad.clone()], [bad, good]] {
        // Both in one key, then one after the other in the ring.
        assert!(matches!(outcome(&message, ALICE, &ring_of(&of(vec![first.clone(), second.clone()]))), Outcome::Verified(_)));
        let mut keys = ring_of(&of(vec![first]));
        offer(&mut keys, &of(vec![second]).to_bytes().unwrap());
        assert!(matches!(outcome(&message, ALICE, &keys), Outcome::Verified(_)));
    }
}

/// The newest binding of a subkey says when it ends and whether it signs, also when it lacks the
/// subkey's signature back to the primary key and another binding brings that: an older one, or one
/// of the same second that ends later.
#[test]
fn the_newest_binding_holds_with_the_back_signature_of_another() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let t = made(&alice);
    let key = SignedPublicKey::from(alice.clone());
    let sub = &key.public_subkeys[0];
    let binding = |at: u32, sign: bool, expiry: Option<ExpirationDuration>, back: bool| {
        let mut flags = pgp::packet::KeyFlags::default();
        flags.set_sign(sign);
        let mut extra = vec![SubpacketData::KeyFlags(flags)];
        extra.extend(expiry.map(SubpacketData::KeyExpirationTime));
        extra.extend(back.then(|| SubpacketData::EmbeddedSignature(Box::new(sub.signatures[0].embedded_signature().unwrap().clone()))));
        config(&alice.primary_key, SignatureType::SubkeyBinding, at, extra)
            .sign_subkey_binding(&alice.primary_key, &key.primary_key, &Password::empty(), &sub.key)
            .unwrap()
    };
    let ring = |sigs: Vec<pgp::packet::Signature>| {
        ring_of(&SignedPublicKey { public_subkeys: vec![SignedPublicSubKey::new(sub.key.clone(), sigs)], ..key.clone() })
    };
    let at = |after: u32, keys: &KeyRing| outcome(&signed_at(&alice, t + after), ALICE, keys);
    let expired = |outcome: Outcome| matches!(outcome, Outcome::CantCheck { why: CantCheck::KeyExpired, .. });
    let no_match = |outcome: Outcome| matches!(outcome, Outcome::CantCheck { why: CantCheck::NoMatchingKey, .. });
    let backed = binding(t, true, None, true);
    // Each way round: both in one key, then one after the other in the ring, then what is kept
    // read back and offered both again.
    let both_ways = |newer: pgp::packet::Signature, holds: &dyn Fn(&KeyRing) -> bool| {
        for [first, second] in [[&backed, &newer], [&newer, &backed]] {
            assert!(holds(&ring(vec![first.clone(), second.clone()])), "one key");
            let mut keys = ring(vec![first.clone()]);
            offer(&mut keys, &ring(vec![second.clone()]).keys()[0].to_bytes());
            assert!(holds(&keys), "in the ring");
            let mut kept: KeyRing = PublicKey::parse(&keys.keys()[0].to_bytes()).unwrap().into_iter().collect();
            assert!(holds(&kept), "read back");
            for sig in [first, second] {
                assert!(!kept.insert(ring(vec![sig.clone()]).keys()[0].clone()), "nothing new in the copy");
            }
        }
    };
    // A newer one without the signature back, which alone doesn't let the subkey sign.
    let bare = binding(t + 5, true, None, false);
    assert!(not_signing(&at(10, &ring(vec![bare.clone()]))));
    both_ways(bare, &|keys| matches!(at(10, keys), Outcome::Verified(_)));
    // One that ends sooner, newer or of the same second: its end counts.
    for made_at in [t + 5, t] {
        let short = binding(made_at, true, Some(seconds(50)), false);
        both_ways(short, &|keys| matches!(at(10, keys), Outcome::Verified(_)) && expired(at(100, keys)));
    }
    // One that no longer lets the subkey sign: an older one or one of the same second doesn't bring
    // that back, and the subkey isn't among the keys a signature is checked with.
    let no_longer = binding(t + 5, false, None, false);
    let same_second = binding(t, false, None, false);
    for newer in [&no_longer, &same_second] {
        both_ways(newer.clone(), &|keys| no_match(at(10, keys)));
    }
    // Nor does one of the same second that ends sooner.
    let short = binding(t, true, Some(seconds(50)), true);
    for [first, second] in [[&short, &same_second], [&same_second, &short]] {
        assert!(no_match(at(10, &ring(vec![first.clone(), second.clone()]))), "the one that doesn't sign");
    }
    // One after it that lets the subkey sign again still finds the signature back in the ring.
    let mut keys = ring(vec![backed.clone(), no_longer]);
    offer(&mut keys, &ring(vec![binding(t + 8, true, None, false)]).keys()[0].to_bytes());
    assert!(matches!(at(10, &keys), Outcome::Verified(_)), "signs again");
}

/// Of two signatures of the same second that bind a subkey, the one that ends first holds,
/// whatever order they come in: in one copy of the subkey, in two, and one after the other in the
/// ring.
#[test]
fn of_two_bindings_of_a_second_the_one_that_ends_first_holds() {
    let alice = secret(ALICE, Make { subkey: true, ..Make::default() });
    let message = signed_at(&alice, made(&alice) + 100);
    let key = SignedPublicKey::from(alice.clone());
    let sub = &key.public_subkeys[0];
    let binding = |expiry: Option<ExpirationDuration>| {
        let mut flags = pgp::packet::KeyFlags::default();
        flags.set_sign(true);
        let back = sub.signatures[0].embedded_signature().unwrap().clone();
        let mut extra = vec![SubpacketData::KeyFlags(flags), SubpacketData::EmbeddedSignature(Box::new(back))];
        extra.extend(expiry.map(SubpacketData::KeyExpirationTime));
        config(&alice.primary_key, SignatureType::SubkeyBinding, made(&alice) + 10, extra)
            .sign_subkey_binding(&alice.primary_key, &key.primary_key, &Password::empty(), &sub.key)
            .unwrap()
    };
    let (short, long) = (binding(Some(seconds(50))), binding(None));
    let copy = |sigs: &[&pgp::packet::Signature]| SignedPublicSubKey::new(sub.key.clone(), sigs.iter().map(|&s| s.clone()).collect());
    let ring = |copies: Vec<SignedPublicSubKey>| ring_of(&SignedPublicKey { public_subkeys: copies, ..key.clone() });
    let expired = |keys: &KeyRing| matches!(outcome(&message, ALICE, keys), Outcome::CantCheck { why: CantCheck::KeyExpired, .. });
    assert!(matches!(outcome(&message, ALICE, &ring(vec![copy(&[&long])])), Outcome::Verified(_)));
    for [first, second] in [[&long, &short], [&short, &long]] {
        assert!(expired(&ring(vec![copy(&[first, second])])), "one copy");
        assert!(expired(&ring(vec![copy(&[first]), copy(&[second])])), "two copies");
        let mut keys = ring(vec![copy(&[first])]);
        for sig in [second, first, second] {
            keys.insert(ring(vec![copy(&[sig])]).keys()[0].clone());
        }
        assert!(expired(&keys), "in the ring");
    }
    // The same signature with something more where anybody can add it pushes nothing out.
    let mut more = short.clone();
    more.unhashed_subpacket_push(pgp::packet::Subpacket::regular(SubpacketData::IssuerKeyId(pgp::types::KeyId::from([7; 8]))).unwrap()).unwrap();
    let mut keys = ring(vec![copy(&[&short])]);
    assert!(!keys.insert(ring(vec![copy(&[&more])]).keys()[0].clone()), "nothing new in the copy");
}

/// A subkey's signature back to the primary key counts only with a hash that any other of a key's
/// signatures may have.
#[test]
fn a_subkey_signed_back_with_md5_is_not_the_keys() {
    use pgp::crypto::hash::HashAlgorithm;
    let alice = secret(ALICE, Make { subkey: true, rsa: Some(2048), ..Make::default() });
    let message = signed_at(&alice, made(&alice) + 10);
    let key = SignedPublicKey::from(alice.clone());
    let sub = &key.public_subkeys[0];
    let with = |hash: HashAlgorithm| {
        let mut back = config(&alice.secret_subkeys[0].key, SignatureType::KeyBinding, made(&alice), vec![]);
        back.hash_alg = hash;
        let back = back.sign_primary_key_binding(&alice.secret_subkeys[0].key, &sub.key, &Password::empty(), &key.primary_key).unwrap();
        let mut flags = pgp::packet::KeyFlags::default();
        flags.set_sign(true);
        let extra = vec![SubpacketData::KeyFlags(flags), SubpacketData::EmbeddedSignature(Box::new(back))];
        let binding = config(&alice.primary_key, SignatureType::SubkeyBinding, made(&alice), extra)
            .sign_subkey_binding(&alice.primary_key, &key.primary_key, &Password::empty(), &sub.key)
            .unwrap();
        ring_of(&SignedPublicKey { public_subkeys: vec![SignedPublicSubKey::new(sub.key.clone(), vec![binding])], ..key.clone() })
    };
    assert!(matches!(outcome(&message, ALICE, &with(HashAlgorithm::Sha256)), Outcome::Verified(_)));
    assert!(not_signing(&outcome(&message, ALICE, &with(HashAlgorithm::Md5))));
}

/// Copies of a User ID or a subkey take no room in the ring from the parts a later copy of the key
/// brings.
#[test]
fn repeated_parts_leave_room_for_new_ones() {
    let alice = secret(ALICE, Make { subkey: true, alias: true, ..Make::default() });
    let mut whole = SignedPublicKey::from(alice.clone());
    // A second subkey, which doesn't sign.
    let bob = secret("Bob <bob@example.org>", Make { seed: 2, subkey: true, ..Make::default() });
    let other = SignedPublicKey::from(bob).public_subkeys.remove(0).key;
    let binding = config(&alice.primary_key, SignatureType::SubkeyBinding, made(&alice), vec![])
        .sign_subkey_binding(&alice.primary_key, &whole.primary_key, &Password::empty(), &other)
        .unwrap();
    whole.public_subkeys.push(SignedPublicSubKey::new(other, vec![binding]));
    let mut full = whole.clone();
    full.details.users.retain(|u| !u.id.id().starts_with(b"Alias"));
    full.details.users = vec![full.details.users[0].clone(); 64];
    full.public_subkeys = vec![full.public_subkeys[0].clone(); 32];
    let mut keys = ring_of(&full);
    assert_eq!(keys.keys()[0].addresses(), ["alice@example.org".to_string()]);
    assert_eq!(keys.keys()[0].inner().details.users.len(), 1);
    assert_eq!(keys.keys()[0].inner().public_subkeys.len(), 1);
    assert!(keys.insert(PublicKey::parse(&whole.to_bytes().unwrap()).unwrap().remove(0)));
    let key = &keys.keys()[0];
    assert!(key.has_address("alias@example.org"), "the new User ID");
    assert_eq!(key.inner().public_subkeys.len(), 2, "the new subkey");
    assert!(matches!(outcome(&signed_at(&alice, made(&alice) + 10), ALICE, &keys), Outcome::Verified(_)));
}

#[test]
fn a_user_id_longer_than_any_real_one_is_left_out_unhashed() {
    let alice = secret(ALICE, Make::default());
    let mut key = SignedPublicKey::from(alice.clone());
    let long = format!("{} <long@example.org>", "x".repeat(5_000));
    let id = pgp::packet::UserId::from_str(Default::default(), &long).unwrap();
    let cert = config(&alice.primary_key, SignatureType::CertPositive, made(&alice), vec![])
        .sign_certification(&alice.primary_key, &key.primary_key, &Password::empty(), Tag::UserId, &id)
        .unwrap();
    key.details.users.push(pgp::types::SignedUser::new(id, vec![cert]));
    let keys = ring_of(&key);
    assert_eq!(keys.keys()[0].addresses(), ["alice@example.org".to_string()]);
}
