//! Password-protected ODT (ODF 1.3 Part 2 §3.4): saved encrypted as LibreOffice encrypts
//! (AES-256-CBC, SHA-256 start key, PBKDF2), opened with the right password, refused with a
//! wrong one, and hostile encryption data never panics or hangs.

use crate::text::tests::{NS_T, package, zip_of};
use crate::text::{CryptError, decrypt, encrypt, export, import, is_encrypted};
use craft_wordmodel::Document;

fn secret_doc() -> Vec<u8> {
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>Top secret words.</text:p></office:text></office:body></office:document-content>"#
    );
    export(&import(&package(&content, None)).unwrap()).unwrap()
}

fn text(d: &Document) -> String {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect::<Vec<_>>().join("\n")
}

#[test]
fn an_encrypted_package_opens_with_its_password_only() {
    let plain = secret_doc();
    assert!(!is_encrypted(&plain));
    let enc = encrypt(&plain, "pässword").unwrap();
    assert!(is_encrypted(&enc));
    // Nothing readable is left: the content is encrypted, the manifest says how.
    let z = crate::Package::open(&enc, &crate::Limits::DEFAULT).unwrap();
    assert_eq!(z.names().next(), Some("mimetype"));
    assert!(!enc.windows(10).any(|w| w == b"Top secret"));
    let manifest = crate::text::tests::entry(&enc, "META-INF/manifest.xml");
    for want in [
        r#"<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml" manifest:size=""#,
        "http://www.w3.org/2001/04/xmlenc#aes256-cbc",
        r#"manifest:start-key-generation-name="http://www.w3.org/2000/09/xmldsig#sha256" manifest:key-size="32""#,
        r#"manifest:key-derivation-name="PBKDF2" manifest:iteration-count="100000""#,
        "#sha256-1k",
    ] {
        assert!(manifest.contains(want), "{want} in {manifest}");
    }
    // Without the password it is refused, not opened as an empty document.
    let refused = import(&enc).unwrap_err();
    assert!(refused.contains("password"), "{refused}");
    assert_eq!(decrypt(&enc, "wrong"), Err(CryptError::WrongPassword));
    let opened = import(&decrypt(&enc, "pässword").unwrap()).unwrap();
    assert_eq!(text(&opened), "Top secret words.");
}

#[test]
fn a_decrypted_package_opens_whatever_prefix_its_manifest_uses() {
    let enc = encrypt(&secret_doc(), "x").unwrap();
    let manifest = crate::text::tests::entry(&enc, "META-INF/manifest.xml")
        .replace("xmlns:manifest=", "xmlns:m=")
        .replace("<manifest:", "<m:")
        .replace("</manifest:", "</m:")
        .replace(" manifest:", " m:");
    let mut z = crate::Package::open(&enc, &crate::Limits::DEFAULT).unwrap();
    let names: Vec<String> = z.names().map(str::to_string).collect();
    let files: Vec<(String, Vec<u8>)> = names
        .into_iter()
        .map(|n| {
            let data = if n == "META-INF/manifest.xml" { manifest.clone().into_bytes() } else { z.read(&n).unwrap().unwrap() };
            (n, data)
        })
        .collect();
    let enc = zip_of(&files.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect::<Vec<_>>());
    assert!(import(&enc).is_err());
    assert_eq!(text(&import(&decrypt(&enc, "x").unwrap()).unwrap()), "Top secret words.");
}

#[test]
fn unsupported_and_hostile_encryption_is_refused() {
    let manifest = |alg: &str, extra: &str| {
        format!(
            r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml" manifest:size="99999999999"><manifest:encryption-data manifest:checksum-type="SHA1/1K" manifest:checksum="AAAA"><manifest:algorithm manifest:algorithm-name="{alg}" manifest:initialisation-vector="AAAAAAAAAAA="/><manifest:key-derivation manifest:key-derivation-name="PBKDF2" {extra} manifest:salt="AAAA"/></manifest:encryption-data></manifest:file-entry></manifest:manifest>"#
        )
    };
    let pkg = |m: String, content: &[u8]| {
        zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.text"), ("META-INF/manifest.xml", m.as_bytes()), ("content.xml", content)])
    };
    // Blowfish: said, not guessed at.
    let blowfish = pkg(manifest("Blowfish CFB", r#"manifest:iteration-count="1024""#), &[0u8; 64]);
    assert!(is_encrypted(&blowfish));
    assert!(matches!(decrypt(&blowfish, "x"), Err(CryptError::Unsupported(w)) if w.contains("Blowfish")));
    // An iteration count that would hang, a vector of the wrong size, ragged data: refused.
    for (extra, data) in [
        (r#"manifest:iteration-count="4000000000""#, vec![0u8; 32]),
        (r#"manifest:iteration-count="1""#, vec![0u8; 33]),
        (r#"manifest:iteration-count="1""#, vec![]),
    ] {
        assert!(decrypt(&pkg(manifest("http://www.w3.org/2001/04/xmlenc#aes256-cbc", extra), &data), "x").is_err(), "{extra}");
    }
    // Junk that isn't a package.
    assert!(!is_encrypted(b"not a zip"));
    assert!(decrypt(b"not a zip", "x").is_err());
}

#[test]
fn a_package_declaring_too_many_entries_is_refused_before_it_is_decrypted() {
    // #3660: refused before `zip` reserves and parses them, on the password path too.
    let bomb = crate::zip_guard::zip64_entry_count_sample(crate::Limits::DEFAULT.max_entries + 1);
    assert!(!is_encrypted(&bomb));
    assert!(matches!(decrypt(&bomb, "x"), Err(CryptError::Unsupported(e)) if e.contains("declares")));
}
