//! Passwords end to end: the owner password opens a file another program encrypted, damaged
//! encrypted files fail without a panic when opened with the owner password, and passwords
//! outside ASCII open AES-256 files.

use std::sync::Arc;

use craft_pdf::cos::{Algorithm, Auth, CosError, Document, NewEncryption, SaveOptions, write_full};
use craft_pdf::crypt::{SecurityHandler, create_legacy};

use super::testkit::Pdf;

fn plain() -> Vec<u8> {
    Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 50 50] /Contents 4 0 R >>")
        .stream("", b"0 g 0 0 10 10 re f")
        .trailer_entry("/Info 5 0 R")
        .obj("<< /Title (A title) >>")
        .build()
}

fn protect(alg: Algorithm, user: &str, owner: &str) -> Vec<u8> {
    let mut doc = Document::open(Arc::new(plain())).unwrap();
    let params = NewEncryption { algorithm: alg, user_password: user, owner_password: owner, permissions: -4, encrypt_metadata: true, seed: [3; 32] };
    match alg {
        Algorithm::Rc4_40 | Algorithm::Rc4_128 => doc.set_encryption_legacy(&params).unwrap(),
        _ => doc.set_encryption(&params).unwrap(),
    }
    write_full(&doc, &SaveOptions::default()).unwrap()
}

fn title(doc: &Document) -> Option<String> {
    let info = doc.resolve(doc.trailer().get(b"Info")?);
    info.as_dict()?.get(b"Title").and_then(|t| doc.resolve(t).as_string().map(|s| s.to_text()))
}

// A revision 2 (40-bit RC4) dictionary qpdf wrote for the user password "open pw" and the owner
// password "owner pw" (the `r2-40bit` row of `tests/crypt/qpdf_literals.rs`).
const QPDF_O: &str = "166a894580aae60ae93fa9d83fc576f26f13dbe4574ce6c57497bec3ece7f125";
const QPDF_U: &str = "69ff2fb98261fd094174f93f0388859f356080ca486a38ce2d5ac23b98f5f89c";

/// An empty document carrying qpdf's revision 2 dictionary with `o` and `u` as /O and /U.
fn qpdf_file(o: &str, u: &str) -> Arc<Vec<u8>> {
    let id = "31415926535897932384626433832795";
    Arc::new(
        Pdf::new()
            .obj("<< /Type /Catalog /Pages 2 0 R >>")
            .obj("<< /Type /Pages /Kids [] /Count 0 >>")
            .trailer_entry(&format!("/Encrypt << /Filter /Standard /V 1 /R 2 /Length 40 /P -28 /O <{o}> /U <{u}> >>"))
            .trailer_entry(&format!("/ID [<{id}> <{id}>]"))
            .build(),
    )
}

#[test]
fn the_permissions_password_opens_files_of_other_writers() {
    let bytes = qpdf_file(QPDF_O, QPDF_U);
    let owner = Document::open_with_password(bytes.clone(), Some("owner pw")).unwrap();
    assert_eq!(owner.security().unwrap().auth(), Auth::Owner);
    assert_eq!(owner.security().unwrap().recovered_user_password().as_deref().map(Vec::as_slice), Some(&b"open pw"[..]));
    let user = Document::open_with_password(bytes.clone(), Some("open pw")).unwrap();
    assert_eq!(user.security().unwrap().auth(), Auth::User);
    assert!(matches!(Document::open_with_password(bytes, Some("owner px")), Err(CosError::WrongPassword)));
}

#[test]
fn damaged_files_never_panic_when_reading_the_owner_password() {
    let bytes = protect(Algorithm::Rc4_128, "pw", "own");
    assert!(Document::open_with_password(Arc::new(bytes.clone()), Some("own")).is_ok());
    for cut in (0..bytes.len()).step_by(97) {
        let _ = Document::open_with_password(Arc::new(bytes[..cut].to_vec()), Some("own"));
        let _ = Document::open_with_password(Arc::new(bytes[cut..].to_vec()), Some("own"));
    }
    for junk in [&b""[..], b"startxref", b"startxref\n99999999999999999999", b"trailer<</Encrypt<</R 3/O()>>>>startxref 0"] {
        assert!(Document::open_with_password(Arc::new(junk.to_vec()), Some("own")).is_err());
    }
    // The reader refuses the owner password of a whole file whose /O or /U is cut short.
    for cut in (0..QPDF_O.len()).step_by(2) {
        let o = Document::open_with_password(qpdf_file(&QPDF_O[..cut], QPDF_U), Some("owner pw"));
        assert!(matches!(o, Err(CosError::WrongPassword)), "/O cut to {} bytes", cut / 2);
        let u = Document::open_with_password(qpdf_file(QPDF_O, &QPDF_U[..cut]), Some("owner pw"));
        assert!(matches!(u, Err(CosError::WrongPassword)), "/U cut to {} bytes", cut / 2);
    }
    // A dictionary whose /O or /U is cut short refuses the owner password instead of panicking.
    let id = b"0123456789abcdef";
    // Revision 2 compares all 32 bytes of /U, revision 3 only the first 16 (ISO 32000-1, Algorithm 5),
    // so a /U cut after those bytes may still open.
    for (alg, compared) in [(Algorithm::Rc4_40, 32), (Algorithm::Rc4_128, 16)] {
        let params =
            NewEncryption { algorithm: alg, user_password: "pw", owner_password: "own", permissions: -4, encrypt_metadata: true, seed: [5; 32] };
        let dict = create_legacy(&params, id).unwrap().dict().clone();
        for cut in 0..dict.o.len() {
            let mut d = dict.clone();
            d.o.truncate(cut);
            assert!(SecurityHandler::open(d, id, Some("own")).is_err(), "{alg:?}: /O cut to {cut}");
            let mut d = dict.clone();
            d.u.truncate(cut);
            let opened = SecurityHandler::open(d, id, Some("own")).map(|h| h.auth());
            if cut >= compared {
                assert_eq!(opened.ok(), Some(Auth::Owner), "{alg:?}: /U cut to {cut}");
            } else {
                assert!(opened.is_err(), "{alg:?}: /U cut to {cut}");
            }
        }
    }
}

#[test]
fn unicode_passwords_open_aes256_files() {
    let bytes = Arc::new(protect(Algorithm::Aes256, "pässwörd", "ünïcode"));
    let user = Document::open_with_password(bytes.clone(), Some("pässwörd")).unwrap();
    assert_eq!(user.security().unwrap().auth(), Auth::User);
    assert_eq!(title(&user).as_deref(), Some("A title"));
    let owner = Document::open_with_password(bytes.clone(), Some("ünïcode")).unwrap();
    assert_eq!(owner.security().unwrap().auth(), Auth::Owner);
    assert_eq!(title(&owner).as_deref(), Some("A title"));
    // Each wrong password differs from a right one in one accented letter or only in its accents.
    for wrong in ["password", "passwörd", "pässword", "unicode", "ünicode", "ünïcodé", "passwort"] {
        assert!(matches!(Document::open_with_password(bytes.clone(), Some(wrong)), Err(CosError::WrongPassword)), "{wrong}");
    }
}
