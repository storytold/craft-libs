//! Signed index records, verified against fixtures OpenSSL made (`signed/make-fixtures.sh`) and
//! the cross-verification vector of storytold/craft-font-index (`vectors/`).

use craft_font_store::{Accepted, Caller, Error, FontStore, PublicKey, SignedError, SignedIndex, Signer, Trust};

const REPO: &str = "storytold/craft-font-index";
const BASE: u64 = 1_766_150_000;
const NOW: u64 = BASE + 10_000;

struct File {
    bytes: &'static [u8],
    sig: &'static [u8],
}

macro_rules! fixture {
    ($name:literal) => {
        File { bytes: include_bytes!(concat!("signed/", $name)), sig: include_bytes!(concat!("signed/", $name, ".sig")) }
    };
}

const RECORD_100: File = fixture!("record-100.json"); // ci-a
const RECORD_200: File = fixture!("record-200.json"); // ci-a and ci-b
const RECORD_300: File = fixture!("record-300.json"); // ci-b
const RECORD_ROOT: File = fixture!("record-root.json"); // root, issued 400
const RECORD_READER: File = fixture!("record-reader.json"); // ci-a, reader 1.4
const KEY_LIST: File = fixture!("index-keys.json"); // root: ci signers [[ci-b]], pin_floor 150

fn key(name: &str) -> PublicKey {
    let pem = match name {
        "ci-a" => include_str!("signed/ci-a.pub.pem"),
        "ci-b" => include_str!("signed/ci-b.pub.pem"),
        "root" => include_str!("signed/root.pub.pem"),
        _ => include_str!("vectors/slh-dsa-sha2-128s/test-key.pub.pem"),
    };
    PublicKey::from_pem(pem).expect("a fixture key")
}

fn signer(names: &[&str]) -> Signer {
    Signer::new(names.iter().map(|n| key(n)).collect())
}

/// CI key ci-a, root key root.
fn trust() -> Trust {
    Trust::new(REPO, vec![signer(&["ci-a"])], vec![signer(&["root"])])
}

/// `envelope` with its signatures by `keep` only, plus `extra` entries.
fn envelope_with(envelope: &[u8], keep: &[&PublicKey], extra: &str) -> Vec<u8> {
    let mut value: serde_json::Value = serde_json::from_slice(envelope).expect("an envelope");
    let signatures = value["signatures"].as_array_mut().expect("signatures");
    signatures.retain(|s| keep.iter().any(|k| s["key"] == k.id()));
    if !extra.is_empty() {
        signatures.push(serde_json::from_str(extra).expect("an entry"));
    }
    serde_json::to_vec(&value).expect("JSON")
}

#[test]
fn openssl_vector_verifies_and_one_changed_byte_is_refused() {
    let record = include_bytes!("vectors/slh-dsa-sha2-128s/index-pin.json");
    let sig = include_bytes!("vectors/slh-dsa-sha2-128s/index-pin.json.sig");
    let test_key = key("test");
    assert_eq!(test_key.id(), "adb7c4831aa91abdf5653657c430334c04e3757575103627b884c3c7f9d75766", "the id the vector's README gives");
    let trust = Trust::new(REPO, vec![Signer::new(vec![test_key])], vec![]);

    let verified = trust.verify_record(record, sig, None, NOW).expect("OpenSSL's signature verifies");
    assert_eq!(verified.commit, "96acbe21fe22804645b33ffeeb7e86f97a2d905a");

    let mut changed = record.to_vec();
    changed[100] ^= 1;
    assert_eq!(trust.verify_record(&changed, sig, None, NOW), Err(SignedError::NotSigned));
    let mut changed_sig = sig.to_vec();
    let at = changed_sig.len() / 2;
    changed_sig[at] = if changed_sig[at] == b'A' { b'B' } else { b'A' };
    assert_eq!(trust.verify_record(record, &changed_sig, None, NOW), Err(SignedError::NotSigned));
}

#[test]
fn compiled_keys_load() {
    let trust = Trust::compiled();
    assert_eq!((trust.ci_signers().len(), trust.root_signers().len()), (1, 1), "a key that doesn't parse would leave its role empty");
    assert_eq!(trust.repo(), REPO);
    assert_eq!(trust.verify_record(RECORD_100.bytes, RECORD_100.sig, None, NOW), Err(SignedError::NotSigned), "test keys aren't trusted");
}

#[test]
fn a_record_signed_by_another_key_or_tampered_is_refused() {
    assert!(trust().verify_record(RECORD_100.bytes, RECORD_100.sig, None, NOW).is_ok());
    let only_b = Trust::new(REPO, vec![signer(&["ci-b"])], vec![]);
    assert_eq!(only_b.verify_record(RECORD_100.bytes, RECORD_100.sig, None, NOW), Err(SignedError::NotSigned));
    let tampered = String::from_utf8_lossy(RECORD_100.bytes).replace("1766150100", "1766159999");
    assert_eq!(trust().verify_record(tampered.as_bytes(), RECORD_100.sig, None, NOW), Err(SignedError::NotSigned));
    // The root key signs records too.
    assert!(trust().verify_record(RECORD_ROOT.bytes, RECORD_ROOT.sig, None, NOW).is_ok());
}

#[test]
fn every_key_of_a_signer_must_sign_and_unknown_signatures_are_ignored() {
    let (a, b) = (key("ci-a"), key("ci-b"));
    let both = Trust::new(REPO, vec![signer(&["ci-a", "ci-b"])], vec![]);
    assert!(both.verify_record(RECORD_200.bytes, RECORD_200.sig, None, NOW).is_ok());
    assert_eq!(both.verify_record(RECORD_100.bytes, RECORD_100.sig, None, NOW), Err(SignedError::NotSigned), "only ci-a signed it");
    let stripped = envelope_with(RECORD_200.sig, &[&a], "");
    assert_eq!(both.verify_record(RECORD_200.bytes, &stripped, None, NOW), Err(SignedError::NotSigned), "a signature taken out");

    let unknown = r#"{"alg":"ml-dsa-65","key":"00","sig":"AAAA"}"#;
    let with_unknown = envelope_with(RECORD_200.sig, &[&a, &b], unknown);
    assert!(both.verify_record(RECORD_200.bytes, &with_unknown, None, NOW).is_ok());
    let only_unknown = envelope_with(RECORD_200.sig, &[], unknown);
    assert_eq!(both.verify_record(RECORD_200.bytes, &only_unknown, None, NOW), Err(SignedError::NotSigned));
    assert_eq!(
        Trust::new(REPO, vec![Signer::new(vec![])], vec![]).verify_record(RECORD_100.bytes, RECORD_100.sig, None, NOW),
        Err(SignedError::NotSigned)
    );
}

#[test]
fn repo_format_and_clock_rules() {
    let other = Trust::new("someone/else", vec![signer(&["ci-a"])], vec![]);
    assert!(matches!(other.verify_record(RECORD_100.bytes, RECORD_100.sig, None, NOW), Err(SignedError::Repo(_))));
    assert_eq!(trust().verify_record(RECORD_READER.bytes, RECORD_READER.sig, None, NOW), Err(SignedError::NewerReader("1.4".into())));
    let early = BASE + 100 - craft_font_store::MAX_AHEAD - 1;
    assert_eq!(trust().verify_record(RECORD_100.bytes, RECORD_100.sig, None, early), Err(SignedError::Future { issued: BASE + 100 }));
    assert!(trust().verify_record(RECORD_100.bytes, RECORD_100.sig, None, early + 1).is_ok());
}

#[test]
fn a_record_must_be_newer_than_the_floor() {
    let trust = trust();
    let mut index = SignedIndex::default();
    assert_eq!(index.accept_record(&trust, RECORD_200.bytes, RECORD_200.sig, NOW), Ok(Accepted::Newer));
    assert_eq!(index.accept_record(&trust, RECORD_200.bytes, RECORD_200.sig, NOW), Ok(Accepted::Unchanged));
    assert_eq!(
        index.accept_record(&trust, RECORD_100.bytes, RECORD_100.sig, NOW),
        Err(SignedError::Rollback { issued: BASE + 100, floor: BASE + 200 })
    );
    assert_eq!(index.accept_record(&trust, RECORD_ROOT.bytes, RECORD_ROOT.sig, NOW), Ok(Accepted::Newer));
    assert_eq!(index.floor(&trust), BASE + 400);

    // The bundled record's issued is the lowest floor.
    let bundled = self::trust().with_floor(BASE + 200);
    let mut fresh = SignedIndex::default();
    assert!(matches!(fresh.accept_record(&bundled, RECORD_100.bytes, RECORD_100.sig, NOW), Err(SignedError::Rollback { .. })));
    assert_eq!(fresh.accept_record(&bundled, RECORD_200.bytes, RECORD_200.sig, NOW), Ok(Accepted::Unchanged), "the bundled record again");
    assert!(fresh.record().is_none());

    // The accepted record again, after the floor rose past it.
    let mut index = SignedIndex::default();
    index.accept_record(&trust, RECORD_100.bytes, RECORD_100.sig, NOW).expect("above floor 0");
    assert!(matches!(index.accept_record(&bundled, RECORD_100.bytes, RECORD_100.sig, NOW), Err(SignedError::Rollback { .. })));
}

#[test]
fn a_root_signed_key_list_retires_a_ci_key() {
    let trust = trust();
    let mut index = SignedIndex::default();
    index.accept_record(&trust, RECORD_100.bytes, RECORD_100.sig, NOW).expect("ci-a is trusted");

    let not_root = Trust::new(REPO, vec![], vec![signer(&["ci-a"])]);
    assert_eq!(index.clone().accept_key_list(&not_root, KEY_LIST.bytes, KEY_LIST.sig), Err(SignedError::NotSigned));

    let (accepted, dropped) = index.accept_key_list(&trust, KEY_LIST.bytes, KEY_LIST.sig).expect("the root signed it");
    assert_eq!(accepted, Accepted::Newer);
    assert_eq!(dropped, Some(SignedError::NotSigned), "the record ci-a signed is dropped");
    assert!(index.record().is_none());
    assert_eq!(index.floor(&trust), BASE + 150, "the list's pin_floor");
    assert_eq!(index.accept_key_list(&trust, KEY_LIST.bytes, KEY_LIST.sig), Ok((Accepted::Unchanged, None)));

    assert_eq!(index.accept_record(&trust, RECORD_100.bytes, RECORD_100.sig, NOW), Err(SignedError::NotSigned), "ci-a is retired");
    assert_eq!(index.accept_record(&trust, RECORD_300.bytes, RECORD_300.sig, NOW), Ok(Accepted::Newer), "ci-b is listed");
}

fn temp_store(name: &str) -> (std::path::PathBuf, FontStore) {
    let dir = std::env::temp_dir().join(format!("craft-font-store-signed-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    (dir.clone(), FontStore::new(dir, Caller::User))
}

#[test]
fn the_store_saves_the_newest_and_checks_it_again_on_every_read() {
    let (dir, store) = temp_store("read");
    let trust = trust();

    assert_eq!(store.save_record(&trust, RECORD_200.bytes, RECORD_200.sig, NOW).expect("saved"), Accepted::Newer);
    // Another app on the same store folder, with an older record.
    let other = FontStore::new(dir.clone(), Caller::Agent);
    assert!(matches!(other.save_record(&trust, RECORD_100.bytes, RECORD_100.sig, NOW), Err(Error::Signed(SignedError::Rollback { .. }))));
    let (index, problems) = store.signed_index(&trust);
    assert_eq!(index.record().map(|r| r.value.issued), Some(BASE + 200));
    assert!(problems.is_empty());

    // A saved file changed on disk, or one that can't be read, is dropped with its reason.
    let saved = dir.join("indexes").join("index-pin.json.saved");
    let original = std::fs::read_to_string(&saved).expect("the saved record");
    std::fs::write(&saved, original.replacen("1766150200", "1766190000", 1)).expect("written");
    let (index, problems) = store.signed_index(&trust);
    assert!(index.record().is_none());
    assert_eq!(problems, [SignedError::NotSigned]);
    std::fs::write(&saved, "{").expect("written");
    let (index, problems) = store.signed_index(&trust);
    assert!(index.record().is_none());
    assert!(matches!(problems[..], [SignedError::Unreadable(_)]), "{problems:?}");
    std::fs::write(&saved, &original).expect("written");

    // A key list that still trusts the saved record (ci-b signed it as well) keeps it.
    store.save_key_list(&trust, KEY_LIST.bytes, KEY_LIST.sig).expect("saved");
    assert_eq!(store.signed_index(&trust).0.record().map(|r| r.value.issued), Some(BASE + 200));
    assert_eq!(store.save_record(&trust, RECORD_300.bytes, RECORD_300.sig, NOW).expect("saved"), Accepted::Newer);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_key_list_removes_the_record_it_retires_on_disk_also_on_a_retry() {
    let (dir, store) = temp_store("retire");
    let trust = trust();
    store.save_record(&trust, RECORD_100.bytes, RECORD_100.sig, NOW).expect("ci-a is trusted");
    let saved = dir.join("indexes").join("index-pin.json.saved");
    let retired = std::fs::read(&saved).expect("the saved record");

    assert_eq!(store.save_key_list(&trust, KEY_LIST.bytes, KEY_LIST.sig).expect("saved"), Accepted::Newer);
    assert!(!saved.exists());
    // As if the removal had failed: the list is saved, the retired record still there.
    std::fs::write(&saved, &retired).expect("written");
    assert_eq!(store.save_key_list(&trust, KEY_LIST.bytes, KEY_LIST.sig).expect("saved"), Accepted::Unchanged);
    assert!(!saved.exists(), "the retry removes it");
    let (index, problems) = store.signed_index(&trust);
    assert_eq!((index.key_list().map(|k| k.value.serial), index.floor(&trust)), (Some(2), BASE + 150));
    assert!(problems.is_empty());

    let _ = std::fs::remove_dir_all(dir);
}

// Invariant: a damaged or hostile signature envelope makes verification answer, never panic:
// every prefix of the envelope's JSON around the signature, and each of those bytes set to 0x00,
// 0xFF and '"' (breaks if: the envelope's structure or a field is trusted before it is checked).
// The middle of the base64 is left out: each change there costs a full verification.
#[test]
fn hostile_envelope_bytes_never_panic() {
    let trust = trust();
    let sig = RECORD_100.sig;
    let edges: Vec<usize> = (0..160).chain(sig.len() - 40..sig.len()).collect();
    for &end in &edges {
        let cut = trust.verify_record(RECORD_100.bytes, &sig[..end], None, NOW);
        assert!(cut.is_err() || end == sig.len() - 1, "only the trailing newline can go");
    }
    for &at in &edges {
        for byte in [0x00, 0xFF, b'"'] {
            let mut bytes = sig.to_vec();
            bytes[at] = byte;
            let _ = trust.verify_record(RECORD_100.bytes, &bytes, None, NOW);
            let _ = trust.verify_key_list(KEY_LIST.bytes, &bytes);
        }
    }
}
