//! The keys under `testdata/seal-keys/` are public halves made by GnuPG 2.4.7 for these tests, each with the fault its name says; their
//! secret halves were deleted. Keys that open what was sealed are made here with rPGP.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pgp::composed::{EncryptionCaps, KeyType, Message, SecretKeyParamsBuilder, SignedSecretKey, SubkeyParamsBuilder};
use pgp::types::{KeyVersion, Password, StringToKey};
use rand::SeedableRng;
use rand::rngs::StdRng;

use super::*;

/// 2026-12-11 12:00 UTC.
const NOW: i64 = 1_796_990_400;
const DAY: i64 = 86_400;

macro_rules! key {
    ($name:literal) => {
        include_bytes!(concat!("../testdata/seal-keys/", $name, ".asc"))
    };
}

fn secret(seed: u64, version: KeyVersion) -> SignedSecretKey {
    let (sign, encrypt) = if version == KeyVersion::V6 {
        (KeyType::Ed25519, KeyType::X25519)
    } else {
        (KeyType::Ed25519Legacy, KeyType::ECDH(pgp::crypto::ecc_curve::ECCCurve::Curve25519Legacy))
    };
    let mut sub = SubkeyParamsBuilder::default();
    sub.version(version).key_type(encrypt).can_sign(false).can_encrypt(EncryptionCaps::All);
    let mut params = SecretKeyParamsBuilder::default();
    params.version(version).key_type(sign).can_certify(true).can_sign(true).primary_user_id(format!("K{seed} <k{seed}@test.invalid>"));
    params.subkeys(vec![sub.build().unwrap()]);
    params.build().unwrap().generate(StdRng::seed_from_u64(seed)).unwrap()
}

fn public(key: &SignedSecretKey) -> String {
    SignedPublicKey::from(key.clone()).to_armored_string(ArmorOptions::default()).unwrap()
}

/// Opens a message with `key`, if it can.
fn open(key: &SignedSecretKey, sealed: &str) -> Option<String> {
    let (message, _) = Message::from_armor(sealed.as_bytes()).ok()?;
    let mut open = message.decrypt(&Password::empty(), key).ok()?;
    open.as_data_string().ok()
}

fn standing(bytes: &[u8], now: i64) -> Result<Option<i64>, Unusable> {
    let keys = Recipients::parse(bytes).expect("reads");
    assert_eq!(keys.keys().len(), 1);
    keys.keys()[0].standing(now)
}

#[test]
fn any_one_of_the_keys_opens_what_was_sealed_and_no_other_does() {
    let keys = [secret(1, KeyVersion::V4), secret(2, KeyVersion::V4), secret(3, KeyVersion::V6)];
    let file: String = keys.iter().map(public).collect();
    let now = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))) + 60;
    let text = layout([("message", Some("Über den Bericht.\nSeite 2"))]).unwrap();
    let sealed = Recipients::parse(file.as_bytes()).unwrap().seal(&text, now).unwrap();
    assert!(sealed.starts_with("-----BEGIN PGP MESSAGE-----\n") && !sealed.contains("Bericht"));
    for key in &keys {
        assert_eq!(open(key, &sealed).as_deref(), Some(text.as_str()));
    }
    assert_eq!(open(&secret(4, KeyVersion::V4), &sealed), None);
    // Two seals of one text share nothing that shows it.
    let again = Recipients::parse(file.as_bytes()).unwrap().seal(&text, now).unwrap();
    assert_ne!(sealed, again);
}

#[test]
fn a_changed_message_doesnt_open() {
    let key = secret(1, KeyVersion::V4);
    let now = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))) + 60;
    let sealed = Recipients::parse(public(&key).as_bytes()).unwrap().seal(&layout([("m", Some("text"))]).unwrap(), now).unwrap();
    let lines: Vec<&str> = sealed.lines().collect();
    for at in [lines.len() / 2, lines.len() - 4] {
        let mut changed: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
        let first = if changed[at].starts_with('A') { "B" } else { "A" };
        changed[at].replace_range(0..1, first);
        assert_eq!(open(&key, &changed.join("\n")), None, "line {at}");
    }
}

#[test]
fn each_key_stands_as_it_should() {
    for good in [&key!("good")[..], key!("rsa"), key!("renewedsub")] {
        assert_eq!(standing(good, NOW), Ok(None));
    }
    assert_eq!(standing(key!("signonly"), NOW), Err(Unusable::NoEncryptionKey));
    assert_eq!(standing(key!("expiredsub"), NOW), Err(Unusable::NoEncryptionKey));
    assert_eq!(standing(key!("revokedsub"), NOW), Err(Unusable::NoEncryptionKey));
    // Its part for encrypting is RSA 1024, which is never used: the key is one to mend, and the file is refused.
    assert_eq!(Recipients::parse(key!("weaksub")).map(|_| ()), Err(KeysFault::Unreadable));
    // A primary key that is gone takes the subkey with it, though the subkey's own signatures say nothing is wrong.
    assert_eq!(standing(key!("expiredprimary"), NOW), Err(Unusable::Expired));
    assert_eq!(standing(key!("revokedprimary"), NOW), Err(Unusable::Revoked));
    // 1798761600 is when GnuPG says this subkey ends (2027-01-01).
    assert_eq!(standing(key!("ending"), NOW), Ok(Some(1_798_761_600)));
    assert_eq!(standing(key!("ending"), 1_798_761_599), Ok(Some(1_798_761_600)));
    assert_eq!(standing(key!("ending"), 1_798_761_600), Err(Unusable::NoEncryptionKey));
    // Before it ended it was good, and before it was made it wasn't.
    assert!(standing(key!("expiredsub"), 1_735_689_600 + DAY).is_ok());
    assert_eq!(standing(key!("good"), 1_735_689_600 - DAY), Err(Unusable::NotYet));
}

#[test]
fn a_key_that_cant_be_used_is_left_out_and_with_none_left_nothing_is_made() {
    let both = [&key!("expiredsub")[..], key!("good")].concat();
    let keys = Recipients::parse(&both).unwrap();
    let recipients = |sealed: &str| {
        let (message, _) = Message::from_armor(sealed.as_bytes()).unwrap();
        match message {
            Message::Encrypted { esk, .. } => esk.len(),
            _ => 0,
        }
    };
    assert_eq!(recipients(&keys.seal("x", NOW).unwrap()), 1);
    for gone in [&key!("expiredsub")[..], key!("revokedsub"), key!("revokedprimary"), key!("expiredprimary"), key!("signonly")] {
        assert_eq!(Recipients::parse(gone).unwrap().seal("x", NOW), Err(SealFault::NoUsableKey));
    }
}

#[test]
fn a_subkey_another_key_signed_for_is_never_used() {
    // Somebody's encryption subkey, with its binding, put into a key that signs only: what an attacker who can write the file might try.
    let mut victim = SignedPublicKey::from_armor_single(&key!("signonly")[..]).unwrap().0;
    let attacker = SignedPublicKey::from_armor_single(&key!("good")[..]).unwrap().0;
    victim.public_subkeys = attacker.public_subkeys;
    let file = victim.to_armored_string(ArmorOptions::default()).unwrap();
    assert_eq!(Recipients::parse(file.as_bytes()).map(|_| ()), Err(KeysFault::Unreadable));
}

#[test]
fn a_file_that_isnt_one_to_eight_whole_public_keys_is_refused() {
    let parse = |bytes: &[u8]| Recipients::parse(bytes).map(|_| ()).unwrap_err();
    let good = std::str::from_utf8(key!("good")).unwrap();
    let key = secret(1, KeyVersion::V4);
    let private = key.to_armored_string(ArmorOptions::default()).unwrap();
    assert_eq!(parse(private.as_bytes()), KeysFault::Secret);
    assert_eq!(parse(format!("{good}\n{private}").as_bytes()), KeysFault::Secret, "beside a public one");
    assert_eq!(parse(private.replace("PRIVATE", "PUBLIC").as_bytes()), KeysFault::Secret, "under a public key's heading");
    assert_eq!(parse(&key.to_bytes().unwrap()), KeysFault::Secret, "without armour");
    assert_eq!(parse(b""), KeysFault::NoKeys);
    assert_eq!(parse(b"hello"), KeysFault::NoKeys);
    assert_eq!(parse(&[0xff, 0xfe, 0]), KeysFault::NoKeys);
    assert_eq!(parse(PUBLIC_BLOCK.as_bytes()), KeysFault::Unreadable);
    // One good key and one that was cut short: the good one alone is not what the operator put there.
    let half = &key!("rsa")[..900];
    assert_eq!(parse(&[good.as_bytes(), half].concat()), KeysFault::Unreadable);
    assert_eq!(parse(&[half, good.as_bytes()].concat()), KeysFault::Unreadable);
    assert_eq!(parse(format!("{good}{good}").as_bytes()), KeysFault::Twice);
    let many: String = (0..9).map(|i| public(&secret(i, KeyVersion::V4))).collect();
    assert_eq!(parse(many.as_bytes()), KeysFault::TooMany);
    for fault in [KeysFault::Secret, KeysFault::Unreadable] {
        assert!(!fault.to_string().contains("test.invalid"));
    }
}

#[test]
fn a_key_names_nobody_when_it_is_shown() {
    let keys = Recipients::parse(key!("good")).unwrap();
    let shown = format!("{keys:?}");
    assert!(shown.contains(keys.keys()[0].fingerprint()) && !shown.contains("test.invalid"), "{shown}");
}

#[test]
fn a_value_cant_pass_for_another_field_or_hide_what_is_shown() {
    let hostile = "hi\ncontact:\n    me\r\nb\rcontact:\u{2028}contact:\u{85}contact:\u{c}contact:\u{b}contact:\x1b[2J\x1b]0;x\x07\0\tend";
    let text = layout([("message", Some(hostile)), ("contact", None), ("empty", Some(""))]).unwrap();
    let names: Vec<&str> = text.lines().filter(|l| !l.starts_with(' ') && !l.is_empty()).collect();
    assert_eq!(names, ["message:", "contact:", "empty:"], "{text:?}");
    assert!(text.chars().all(|c| !c.is_control() || matches!(c, '\n' | '\t')), "{text:?}");
    assert!(!text.contains(['\u{2028}', '\u{2029}']));
    assert!(text.starts_with("message:\n    hi\n    contact:\n        me\n    b\n    contact:\n"), "{text:?}");
}

#[test]
fn the_length_says_only_which_step_a_text_is_in() {
    let key = secret(1, KeyVersion::V4);
    let keys = Recipients::parse(public(&key).as_bytes()).unwrap();
    let now = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))) + 60;
    let sealed = |n: usize, contact: Option<&str>| {
        let text = layout([("message", Some("x".repeat(n).as_str())), ("contact", contact)]).unwrap();
        assert!(STEPS.contains(&text.len()), "{}", text.len());
        keys.seal(&text, now).unwrap().len()
    };
    assert!([sealed(1, None), sealed(300, Some("me")), sealed(900, None)].iter().all(|l| *l == sealed(0, None)));
    assert!(sealed(1100, None) > sealed(900, None));
    // The most that fits is exactly the last step, and one more character is refused.
    let fits = |n: usize| layout([("m", Some("x".repeat(n).as_str()))]);
    let (mut most, mut over) = (50_000, STEPS[6]);
    while over - most > 1 {
        let middle = (most + over) / 2;
        if fits(middle).is_some() { most = middle } else { over = middle }
    }
    assert_eq!(fits(most).unwrap().len(), STEPS[6]);
    assert_eq!(fits(most + 1), None);
    assert_eq!(layout([("m", Some("\n".repeat(20_000).as_str()))]), None, "the indents count");
}

#[test]
fn a_key_or_a_part_of_one_that_cant_be_read_is_never_left_out_without_a_word() {
    let parse = |bytes: &[u8]| Recipients::parse(bytes).map(|_| ()).unwrap_err();
    // What `gpg --armor --export A B` writes: one block, with a key rPGP knows and an Ed448 one it doesn't. (Found in the review of #126.)
    assert_eq!(parse(key!("pair-one-unread")), KeysFault::Unreadable);
    assert_eq!(parse(key!("ed448")), KeysFault::Unreadable);
    // A key whose newer encryption subkey can't be read would be sealed to the old one, with nothing said.
    assert_eq!(parse(key!("newersub")), KeysFault::Unreadable);
    // Known, and of a kind that can't be encrypted to, which only doing it says (found in the second look at #126, where one would have been
    // chosen months on).
    // A part meant for encrypting that can't be used makes the key one to mend: it would be passed over, for an older one or for none, and
    // GnuPG would use it. (Found in the third look at #126, with the Brainpool subkey the newer.)
    for key in [&key!("brainpool")[..], key!("brainpool-then-ending"), key!("cv-then-brainpool")] {
        assert_eq!(parse(key), KeysFault::Unreadable);
    }
}

#[test]
fn nothing_but_whole_blocks_of_public_keys_is_in_the_file() {
    let parse = |text: &str| Recipients::parse(text.as_bytes()).map(|k| k.keys().len());
    let good = std::str::from_utf8(key!("good")).unwrap();
    let spare = std::str::from_utf8(key!("rsa")).unwrap();
    assert_eq!(parse(&format!("\n{good}\r\n \n{spare}\n\n")), Ok(2), "blank lines are fine");
    assert_eq!(parse(&good.replace('\n', "\r\n")), Ok(1), "and so are another system's line ends");
    // A spare whose heading was damaged on the way.
    for broken in [
        spare.replacen("-----BEGIN", "----BEGIN", 1),
        spare.replacen("-----BEGIN", "\u{2014}--BEGIN", 1),
        spare.replace("BEGIN PGP", "Begin PGP"),
        spare.replace("PUBLIC KEY BLOCK", "MESSAGE"),
        spare.replace("-----END PGP PUBLIC KEY BLOCK-----", ""),
        "my spare key is in the safe\n".to_owned(),
        "\u{feff}".to_owned(),
    ] {
        assert!(matches!(parse(&format!("{good}\n{broken}")), Err(KeysFault::Unreadable)), "{:?}", broken.chars().take(28).collect::<String>());
    }
    // Two blocks run together, the lines between them lost: rPGP stops at the first one's end and says nothing of the second.
    let first = good.trim_end().strip_suffix(PUBLIC_END).unwrap();
    let second = spare.strip_prefix(PUBLIC_BLOCK).unwrap();
    let checksum = first.trim_end().rsplit('\n').next().unwrap();
    for between in ["", "\nVersion: GnuPG v2", "\nComment: spare\n"] {
        for first in [first.to_owned(), first.replace(checksum, "")] {
            let merged = format!("{}{between}{second}", first.trim_end());
            assert!(matches!(parse(&merged), Err(KeysFault::Unreadable)), "{between:?}");
        }
    }
    // Headers, which some programs write, are fine.
    assert_eq!(parse(&good.replacen('\n', "\nVersion: GnuPG v2\nComment: mine: the first\n", 1)), Ok(1));
    // A secret key, whatever the heading says it is.
    let private = secret(1, KeyVersion::V4).to_armored_string(ArmorOptions::default()).unwrap();
    for label in ["PUBLIC KEY BLOCK", "SECRET KEY BLOCK", "MESSAGE", "SIGNATURE"] {
        let file = format!("{good}\n{}", private.replace("PRIVATE KEY BLOCK", label));
        assert!(parse(&file).is_err(), "{label}");
    }
}

#[test]
fn a_long_line_is_wrapped_so_the_screen_cant_show_a_forged_field() {
    // Spaces enough that `contact:` would begin a line of an 80-column terminal, and then of its own again.
    let forged = format!("hi{}contact:{}    wren@evil.test", " ".repeat(74), " ".repeat(72));
    let text = layout([("message", Some(forged.as_str())), ("contact", Some("me"))]).unwrap();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        assert!(line.chars().count() <= 80, "{line:?}");
        assert!(line.starts_with("    ") || line.starts_with("  \\ ") || line == "message:" || line == "contact:", "{line:?}");
    }
    // What was sent comes back by joining the wrapped lines.
    let long = "word ".repeat(60) + &"x".repeat(300) + " \u{6f22}\u{5b57}".repeat(50).as_str();
    let text = layout([("m", Some(long.as_str()))]).unwrap();
    let body = text.strip_prefix("m:\n    ").unwrap().trim_end_matches([' ', '\n']);
    assert_eq!(body.replace("\n  \\ ", ""), long);
    // Characters that reorder or hide what is shown are replaced; those that writing needs are kept.
    let text = layout([("m", Some("a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{e0041}f \u{200d}\u{200c}\u{200f}"))]).unwrap();
    for hidden in ['\u{ad}', '\u{34f}', '\u{115f}', '\u{3164}', '\u{ffa0}', '\u{180e}', '\u{2800}', '\u{fe00}', '\u{e0100}', '\u{e01ef}'] {
        assert!(!layout([("m", Some(format!("a{hidden}b").as_str()))]).unwrap().contains(hidden), "{hidden:?}");
    }
    assert!(text.contains("a\u{fffd}b\u{fffd}c\u{fffd}d\u{fffd}e\u{fffd}f \u{200d}\u{200c}\u{200f}"), "{text:?}");
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(128))]

    #[test]
    fn no_bytes_make_it_panic(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..600), at in 0usize..600, good in proptest::bool::ANY) {
        let _ = Recipients::parse(&bytes);
        // A real key with some of it overwritten.
        let mut key = if good { key!("good").to_vec() } else { key!("renewedsub").to_vec() };
        for (i, b) in bytes.iter().take(12).enumerate() {
            if let Some(slot) = key.get_mut(at + i) { *slot = *b; }
        }
        if let Ok(keys) = Recipients::parse(&key) {
            let _ = keys.seal("x", NOW);
        }
    }

    #[test]
    fn every_value_stays_in_its_field(a in ".{0,200}", b in "(?s).{0,200}") {
        let text = layout([("one", Some(a.as_str())), ("two", Some(b.as_str()))]).expect("fits");
        let names: Vec<&str> = text.split('\n').filter(|l| !l.starts_with(' ') && !l.is_empty()).collect();
        proptest::prop_assert_eq!(names, ["one:", "two:"]);
    }
}

#[test]
fn a_key_written_as_bytes_reads_back_as_the_same_key_and_a_secret_one_is_refused() {
    let key = secret(31, KeyVersion::V4);
    let armoured = public(&key);
    let parsed = Recipients::parse(armoured.as_bytes()).unwrap();
    let bytes = parsed.keys()[0].to_bytes().unwrap();
    let again = Recipients::parse_binary(&bytes).unwrap();
    assert_eq!(again.keys().len(), 1);
    assert_eq!(again.keys()[0].fingerprint(), parsed.keys()[0].fingerprint());
    assert_eq!(again.keys()[0].to_bytes().unwrap(), bytes);
    // Two keys, one after the other, are two keys.
    let other = Recipients::parse(public(&secret(32, KeyVersion::V4)).as_bytes()).unwrap().keys()[0].to_bytes().unwrap();
    let both = Recipients::parse_binary(&[bytes.clone(), other].concat()).unwrap();
    assert_eq!(both.keys().len(), 2);
    // What is sealed to a key read back opens with the secret key.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let sealed = again.seal("hello", now).unwrap();
    assert_eq!(open(&key, &sealed).as_deref(), Some("hello"));
    // Nothing that isn't whole keys, and no secret key.
    assert!(Recipients::parse_binary(&bytes[..bytes.len() - 3]).is_err());
    assert!(Recipients::parse_binary(b"").is_err());
    assert!(Recipients::parse_binary(&[bytes, vec![0]].concat()).is_err());
    let secret_bytes = pgp::ser::Serialize::to_bytes(&key).unwrap();
    assert_eq!(Recipients::parse_binary(&secret_bytes).unwrap_err(), KeysFault::Secret);
}

#[test]
fn a_sealed_message_is_known_by_its_packets_and_its_keys_by_their_ids() {
    let keys = [secret(11, KeyVersion::V4), secret(12, KeyVersion::V6)];
    let ours = Recipients::parse(public(&keys[0]).as_bytes()).unwrap();
    let theirs = Recipients::parse(public(&keys[1]).as_bytes()).unwrap();
    let now = real_now();
    let text = layout([("message", Some("hello"))]).unwrap();
    let to_ours = ours.seal(&text, now).unwrap();
    let to_theirs = theirs.seal(&text, now).unwrap();
    assert!(is_sealed_message(&to_ours) && is_sealed_message(&to_theirs));
    assert!(ours.sealed_to_these(&to_ours) && !ours.sealed_to_these(&to_theirs));
    assert!(theirs.sealed_to_these(&to_theirs) && !theirs.sealed_to_these(&to_ours));
    // Words in the clear under a message's armour are not a sealed message, and neither is a key.
    let clear =
        MessageBuilder::from_bytes("", text.clone().into_bytes()).to_armored_string(StdRng::seed_from_u64(1), ArmorOptions::default()).unwrap();
    assert!(clear.starts_with("-----BEGIN PGP MESSAGE-----") && !is_sealed_message(&clear) && !ours.sealed_to_these(&clear));
    assert!(!is_sealed_message(&public(&keys[0])) && !is_sealed_message("") && !is_sealed_message(&to_ours[..to_ours.len() / 2]));
    // Words around the block, a second block, or an armour header that carries words: none is a sealed message.
    let with_header = to_ours.replacen("-----\n", "-----\nComment: the words in the clear\n", 1);
    for forged in
        [format!("the words in the clear\n{to_ours}"), format!("{to_ours}the words in the clear\n"), format!("{to_ours}{to_theirs}"), with_header]
    {
        assert!(!is_sealed_message(&forged) && !ours.sealed_to_these(&forged), "{forged}");
    }
    // A message sealed only to a passphrase, and one whose keys are hidden (the wildcard key ID), name no key here.
    let mut to_passphrase =
        MessageBuilder::from_bytes("", text.clone().into_bytes()).seipd_v1(StdRng::seed_from_u64(2), SymmetricKeyAlgorithm::AES256);
    to_passphrase.encrypt_with_password(StringToKey::new_default(StdRng::seed_from_u64(3)), &Password::from("pass")).unwrap();
    let to_passphrase = to_passphrase.to_armored_string(StdRng::seed_from_u64(4), ArmorOptions::default()).unwrap();
    assert!(to_passphrase.starts_with("-----BEGIN PGP MESSAGE-----") && !is_sealed_message(&to_passphrase));
    let mut hidden = MessageBuilder::from_bytes("", text.into_bytes()).seipd_v1(StdRng::seed_from_u64(5), SymmetricKeyAlgorithm::AES256);
    hidden.encrypt_to_key_anonymous(StdRng::seed_from_u64(6), &SignedPublicKey::from(keys[0].clone()).public_subkeys[0]).unwrap();
    let hidden = hidden.to_armored_string(StdRng::seed_from_u64(7), ArmorOptions::default()).unwrap();
    assert!(!is_sealed_message(&hidden) && !ours.sealed_to_these(&hidden));
}

/// A minute from now: keys made in a test are made now, and a key can't seal before it was made.
fn real_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX)) + 60
}
