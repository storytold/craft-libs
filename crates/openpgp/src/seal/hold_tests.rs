//! Holding a key: tests moved with the code, from WebCraft's `crates/offline/tests` (`import.rs`, `parcel.rs`) and Sneakernet's
//! `crates/seal/src/tests.rs`. Keys are made here with rPGP; the GnuPG round trip needs `gpg` (in CI on Linux it must be there).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pgp::composed::{EncryptionCaps, KeyType, MessageBuilder, SecretKeyParamsBuilder, SignedPublicKey, SignedSecretKey, SubkeyParamsBuilder};
use pgp::crypto::sym::SymmetricKeyAlgorithm;
use pgp::types::{KeyVersion, Password};
use rand::SeedableRng;
use rand::rngs::StdRng;

use super::*;
use crate::seal::{Recipients, layout};

const PASS: &str = "correct horse battery 9";

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A minute from now: keys made in a test are made now, and a key can't seal before it was made.
fn real_now() -> i64 {
    now() + 60
}

/// A key with no passphrase, from a seed.
fn secret(seed: u64, version: KeyVersion) -> SignedSecretKey {
    let mut sub = SubkeyParamsBuilder::default();
    sub.version(version).key_type(KeyType::ECDH(pgp::crypto::ecc_curve::ECCCurve::Curve25519Legacy)).can_sign(false).can_encrypt(EncryptionCaps::All);
    let mut params = SecretKeyParamsBuilder::default();
    params
        .version(version)
        .key_type(KeyType::Ed25519Legacy)
        .can_certify(true)
        .can_sign(true)
        .primary_user_id(format!("K{seed} <k{seed}@test.invalid>"));
    params.subkeys(vec![sub.build().unwrap()]);
    params.build().unwrap().generate(StdRng::seed_from_u64(seed)).unwrap()
}

fn public(key: &SignedSecretKey) -> String {
    SignedPublicKey::from(key.clone()).to_armored_string(ArmorOptions::default()).unwrap()
}

#[test]
fn an_exported_key_is_held_as_one_made_here_and_opens_what_is_sealed_to_it() {
    let exported = make_key("Exported", PASS).expect("a key");
    let imported = import_key(&exported.secret, PASS).expect("imported");
    assert_eq!(imported.fingerprint, exported.fingerprint);
    assert!(!imported.public.contains("PRIVATE"), "the public part holds nothing secret");
    assert!(imported.secret.contains("PRIVATE KEY"));
    // What it keeps is still protected all through, by the same passphrase.
    let secret = read_secret(&imported.secret, PASS).expect("unlocks");
    assert!(read_secret(&imported.secret, "another passphrase 7").is_err());
    let sealed = Recipients::parse(imported.public.as_bytes()).expect("serve reads it").seal("hello\n", 1_800_000_000).expect("sealed");
    assert_eq!(open(&secret, PASS, sealed.as_bytes()).expect("opens"), "hello\n");
    assert_eq!(public_of(&secret).as_deref(), Some(imported.public.as_str()));
}

#[test]
fn an_export_the_passphrase_doesnt_unlock_or_that_isnt_one_secret_key_is_refused() {
    let exported = make_key("Exported", PASS).expect("a key");
    let why = import_key(&exported.secret, "not the passphrase 1").expect_err("refused").to_string();
    assert!(why.contains("doesn't unlock"), "{why}");
    let why = import_key(&exported.public, PASS).expect_err("refused").to_string();
    assert!(why.contains("isn't one secret key"), "{why}");
    let two = format!("{}\n{}", exported.secret, make_key("Other", PASS).expect("a key").secret);
    assert!(import_key(&two, PASS).is_err(), "a file of several keys");
}

#[test]
fn a_key_is_made_only_with_a_long_passphrase_and_unlocks_only_with_it() {
    assert!(make_key("Tips", "short").expect_err("refused").to_string().contains("at least 12"));
    assert!(make_key("  ", PASS).is_err());
    let made = make_key("Tips", PASS).expect("a key");
    assert!(made.secret.contains("PRIVATE KEY BLOCK") && !made.public.contains("PRIVATE"));
    assert!(read_secret(&made.secret, "wrong passphrase!!").expect_err("refused").to_string().contains("doesn't unlock"));
    assert!(read_secret(&made.public, PASS).is_err());
    assert!(!format!("{made:?}").contains("PRIVATE"));
}

/// GnuPG opens what is sealed to keys made here, and what GnuPG seals, compressed as it does, opens here. In CI on Linux it must be there.
#[test]
fn gnupg_and_this_read_each_others_keys_and_messages() {
    use std::process::Command;
    let home = std::env::temp_dir().join(format!("craft-openpgp-hold-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("makes it");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).expect("only ours");
    }
    std::fs::write(home.join("gpg-agent.conf"), "default-cache-ttl 0\nmax-cache-ttl 0\n").expect("writes");
    let gpg = |pass: &str, args: &[&str]| {
        Command::new("gpg")
            .env("GNUPGHOME", &home)
            .args(["--batch", "--quiet", "--yes", "--pinentry-mode", "loopback", "--passphrase", pass])
            .args(args)
            .output()
    };
    match gpg("", &["--version"]) {
        Ok(out) if out.status.success() => {}
        _ if std::env::var_os("CI").is_some() && cfg!(target_os = "linux") => panic!("GnuPG has to be there in CI"),
        _ => {
            eprintln!("skipped: GnuPG isn't installed");
            return;
        }
    }
    let made = make_key("Tips 2027", PASS).expect("a key");
    std::fs::write(home.join("secret.asc"), &made.secret).expect("writes");
    assert!(gpg(PASS, &["--import", &home.join("secret.asc").display().to_string()]).expect("runs").status.success());
    let sealed = Recipients::parse(made.public.as_bytes()).expect("reads").seal("from serve\n", now()).expect("sealed");
    std::fs::write(home.join("m.asc"), sealed).expect("writes");
    let kill = || Command::new("gpgconf").env("GNUPGHOME", &home).args(["--kill", "gpg-agent"]).output();
    let _ = kill();
    let opened = gpg(PASS, &["--decrypt", &home.join("m.asc").display().to_string()]).expect("runs");
    assert_eq!(String::from_utf8_lossy(&opened.stdout), "from serve\n", "{}", String::from_utf8_lossy(&opened.stderr));
    let _ = kill();
    assert!(!gpg("not the passphrase", &["--decrypt", &home.join("m.asc").display().to_string()]).expect("runs").status.success());
    let by_gnupg = home.join("g.asc");
    let out = gpg(
        "",
        &[
            "--trust-model",
            "always",
            "-a",
            "-e",
            "-r",
            &made.fingerprint,
            "-o",
            &by_gnupg.display().to_string(),
            &home.join("secret.asc").display().to_string(),
        ],
    );
    assert!(out.expect("runs").status.success());
    let secret = read_secret(&made.secret, PASS).expect("unlocks");
    let opened = open(&secret, PASS, &std::fs::read(&by_gnupg).expect("reads")).expect("opens what GnuPG compressed");
    assert_eq!(opened, made.secret);
    let _ = Command::new("gpgconf").env("GNUPGHOME", &home).args(["--kill", "all"]).output();
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_key_is_believed_only_when_all_of_it_opens_with_the_passphrase() {
    use pgp::composed::Deserializable;
    use pgp::composed::{ArmorOptions, SignedSecretKey};
    let made = make_key("Tips", PASS).expect("a key");
    let (mut key, _) = SignedSecretKey::from_armor_single(std::io::Cursor::new(made.secret.as_bytes())).expect("reads");
    let pass = pgp::types::Password::from(PASS);
    // Its subkey under another passphrase: the primary opens, the part that decrypts doesn't. (Found in the review of #130.)
    let mut other = key.clone();
    for s in &mut other.secret_subkeys {
        s.key.remove_password(&pass).expect("removes");
        s.key.set_password(rand::rngs::OsRng, &pgp::types::Password::from("a different passphrase")).expect("sets");
    }
    let other = other.to_armored_string(ArmorOptions::default()).expect("armours");
    assert!(read_secret(&other, PASS).expect_err("refused").to_string().contains("doesn't unlock all"));
    // No passphrase at all, on any part.
    key.primary_key.remove_password(&pass).expect("removes");
    for s in &mut key.secret_subkeys {
        s.key.remove_password(&pass).expect("removes");
    }
    let bare = key.to_armored_string(ArmorOptions::default()).expect("armours");
    for pass in [PASS, "", "anything at all"] {
        assert!(read_secret(&bare, pass).expect_err("refused").to_string().contains("isn't protected"), "{pass}");
    }
    // Two keys in one file.
    let two = format!("{}\n{}", made.secret, make_key("Another", PASS).expect("a key").secret);
    assert!(read_secret(&two, PASS).expect_err("refused").to_string().contains("one secret key"));
    // What a sender is told to use, so GnuPG doesn't warn.
    let public = pgp::composed::SignedPublicKey::from_armor_single(std::io::Cursor::new(made.public.as_bytes())).expect("reads").0;
    let prefs = public.details.users[0].signatures[0].preferred_symmetric_algs();
    assert!(prefs.contains(&pgp::crypto::sym::SymmetricKeyAlgorithm::AES256), "{prefs:?}");
}

#[test]
fn a_message_that_says_too_much_is_refused_and_not_opened_in_full() {
    use pgp::composed::{ArmorOptions, MessageBuilder};
    let made = make_key("Tips", PASS).expect("a key");
    use pgp::composed::Deserializable as _;
    let public = pgp::composed::SignedPublicKey::from_armor_single(std::io::Cursor::new(made.public.as_bytes())).expect("reads").0;
    // 64 MiB of one letter, compressed to almost nothing. (The review of #130 opened 512 MiB from 700 KB.)
    let mut builder = MessageBuilder::from_bytes("", vec![b'a'; 64 * 1024 * 1024]);
    builder.compression(pgp::types::CompressionAlgorithm::ZLIB);
    let mut builder = builder.seipd_v1(rand::rngs::OsRng, pgp::crypto::sym::SymmetricKeyAlgorithm::AES256);
    builder.encrypt_to_key(rand::rngs::OsRng, &public.public_subkeys[0]).expect("seals");
    let sealed = builder.to_armored_string(rand::rngs::OsRng, ArmorOptions::default()).expect("armours");
    assert!(sealed.len() < 1024 * 1024, "{}", sealed.len());
    let secret = read_secret(&made.secret, PASS).expect("unlocks");
    assert!(open(&secret, PASS, sealed.as_bytes()).expect_err("refused").to_string().contains("says more than"));
}

#[test]
fn a_key_unlocked_once_opens_many_and_holds_to_its_bound() {
    let made = make_key("Letters 2027", "correct horse battery").unwrap();
    let held = read_secret(&made.secret, "correct horse battery").unwrap();
    assert!(held.unlock("wrong passphrase!").unwrap_err().to_string().contains("doesn't unlock"));
    let unlocked = held.unlock("correct horse battery").unwrap();
    assert_eq!(unlocked.fingerprint(), made.fingerprint);
    assert_eq!(format!("{unlocked:?}"), format!("Unlocked {{ fingerprint: {:?}, .. }}", made.fingerprint), "only its fingerprint reaches a log");
    let to = Recipients::parse(made.public.as_bytes()).unwrap();
    let text = layout([("message", Some("x".repeat(3000).as_str()))]).unwrap();
    for _ in 0..3 {
        let sealed = to.seal(&text, real_now()).unwrap();
        assert_eq!(unlocked.open(sealed.as_bytes(), 1 << 20).unwrap(), text);
        assert!(unlocked.open(sealed.as_bytes(), 1000).unwrap_err().to_string().contains("more than can be shown"));
        assert_eq!(unlocked.open(sealed.as_bytes(), u64::MAX).unwrap(), text, "the largest bound is held to the crate's own");
    }
    let other = Recipients::parse(public(&secret(13, KeyVersion::V4)).as_bytes()).unwrap().seal(&text, real_now()).unwrap();
    assert!(unlocked.open(other.as_bytes(), 1 << 20).unwrap_err().to_string().contains("sealed to other keys"));
}

#[test]
fn a_secret_key_with_an_rsa_part_is_refused_before_it_is_unlocked() {
    let mut sub = SubkeyParamsBuilder::default();
    sub.version(KeyVersion::V4).key_type(KeyType::Rsa(2048)).can_sign(false).can_encrypt(EncryptionCaps::All);
    let mut params = SecretKeyParamsBuilder::default();
    params.version(KeyVersion::V4).key_type(KeyType::Ed25519Legacy).can_certify(true).can_sign(true).primary_user_id("R <r@test.invalid>".into());
    params.subkeys(vec![sub.build().unwrap()]);
    let mut key = params.build().unwrap().generate(StdRng::seed_from_u64(70)).unwrap();
    let password = Password::from("correct horse battery");
    key.primary_key.set_password(StdRng::seed_from_u64(71), &password).unwrap();
    for s in &mut key.secret_subkeys {
        s.key.set_password(StdRng::seed_from_u64(72), &password).unwrap();
    }
    let armoured = key.to_armored_string(ArmorOptions::default()).unwrap();
    assert_eq!(read_secret(&armoured, "correct horse battery").unwrap_err(), SecretError::OtherKind);
    assert_eq!(import_key(&armoured, "correct horse battery").unwrap_err(), SecretError::OtherKind);
}

#[test]
fn a_secret_key_of_a_kind_not_listed_is_refused_before_it_is_unlocked() {
    // A DSA primary key with a Curve25519 subkey: no RSA part, but a kind not used here.
    let mut sub = SubkeyParamsBuilder::default();
    sub.version(KeyVersion::V4)
        .key_type(KeyType::ECDH(pgp::crypto::ecc_curve::ECCCurve::Curve25519Legacy))
        .can_sign(false)
        .can_encrypt(EncryptionCaps::All);
    let mut params = SecretKeyParamsBuilder::default();
    params
        .version(KeyVersion::V4)
        .key_type(KeyType::Dsa(pgp::composed::DsaKeySize::B1024))
        .can_certify(true)
        .can_sign(true)
        .primary_user_id("D <d@test.invalid>".into());
    params.subkeys(vec![sub.build().unwrap()]);
    let mut key = params.build().unwrap().generate(StdRng::seed_from_u64(73)).unwrap();
    let password = Password::from("correct horse battery");
    key.primary_key.set_password(StdRng::seed_from_u64(74), &password).unwrap();
    for s in &mut key.secret_subkeys {
        s.key.set_password(StdRng::seed_from_u64(75), &password).unwrap();
    }
    let armoured = key.to_armored_string(ArmorOptions::default()).unwrap();
    assert_eq!(read_secret(&armoured, "correct horse battery").unwrap_err(), SecretError::OtherKind);
}

/// A held key, its passphrase derived by Argon2 with `memory` (RFC 9580's exponent of KiB) and `passes`.
fn argon2_key(memory: u8, passes: u8) -> String {
    use pgp::types::{S2kParams, StringToKey};
    let mut key = secret(80, KeyVersion::V4);
    let password = Password::from("correct horse battery");
    let s2k = |seed: u64| {
        let mut nonce = vec![0u8; pgp::crypto::aead::AeadAlgorithm::Ocb.nonce_size()];
        rand::RngCore::fill_bytes(&mut StdRng::seed_from_u64(seed), &mut nonce);
        S2kParams::Aead {
            sym_alg: SymmetricKeyAlgorithm::AES256,
            aead_mode: pgp::crypto::aead::AeadAlgorithm::Ocb,
            s2k: StringToKey::Argon2 { salt: [7; 16], t: passes, p: 1, m_enc: memory },
            nonce: nonce.into(),
        }
    };
    key.primary_key.set_password_with_s2k(&password, s2k(81)).unwrap();
    for s in &mut key.secret_subkeys {
        s.key.set_password_with_s2k(&password, s2k(82)).unwrap();
    }
    key.to_armored_string(ArmorOptions::default()).unwrap()
}

#[test]
fn a_passphrase_that_costs_too_much_to_try_is_refused_before_it_is_tried() {
    // Within the bounds it is tried (a small one here, to be quick), and past either it is refused without deriving anything.
    assert!(read_secret(&argon2_key(10, 1), "correct horse battery").is_ok());
    assert_eq!(read_secret(&argon2_key(MAX_ARGON2_MEMORY + 1, 1), "correct horse battery").unwrap_err(), SecretError::CostlyPassphrase);
    assert_eq!(read_secret(&argon2_key(10, MAX_ARGON2_PASSES + 1), "correct horse battery").unwrap_err(), SecretError::CostlyPassphrase);
}

#[test]
fn a_message_with_more_session_keys_than_are_tried_is_refused_without_trying_them() {
    let made = make_key("Many", "correct horse battery").unwrap();
    let held = read_secret(&made.secret, "correct horse battery").unwrap();
    let public = SignedPublicKey::from_armor_single(std::io::Cursor::new(made.public.as_bytes())).unwrap().0;
    // Anonymous session keys fit every key, so each would cost an unlocking.
    let sealed = |n: usize| {
        let mut m = MessageBuilder::from_bytes("", b"hello".to_vec()).seipd_v1(StdRng::seed_from_u64(90), SymmetricKeyAlgorithm::AES256);
        for i in 0..n {
            m.encrypt_to_key_anonymous(StdRng::seed_from_u64(91 + i as u64), &public.public_subkeys[0]).unwrap();
        }
        m.to_armored_string(StdRng::seed_from_u64(9), ArmorOptions::default()).unwrap()
    };
    assert_eq!(open(&held, "correct horse battery", sealed(MAX_SESSION_KEYS).as_bytes()).unwrap(), "hello");
    let many = sealed(MAX_SESSION_KEYS + 1);
    assert_eq!(open(&held, "correct horse battery", many.as_bytes()).unwrap_err(), SecretError::NotForThisKey);
    let unlocked = held.unlock("correct horse battery").unwrap();
    assert_eq!(unlocked.open(many.as_bytes(), 1 << 20).unwrap_err(), SecretError::NotForThisKey);
}
