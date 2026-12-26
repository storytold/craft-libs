//! What a CMS's signed attributes may hold. RFC 5652 allows one content-type and one
//! message-digest attribute, each with one value, and the content type must be the type of the
//! encapsulated content. Both content types are object identifiers. An ESS signing-certificate
//! attribute names one certificate, and one that can't be read is refused.
//!
//! These go through `SignedData::parse`, the way a PDF's signature reaches it. Each CMS is built
//! here as the signer builds it, so a case differs from a valid one only where it says.

use craft_pkcs7::cms::SignedData;
use craft_pkcs7::der::{self, tag};
use craft_pkcs7::keys::DigestAlg;
use craft_pkcs7::{Error, pkcs12};

const SIGNED_DATA: &str = "1.2.840.113549.1.7.2";
const DATA: &str = "1.2.840.113549.1.7.1";
const TST_INFO: &str = "1.2.840.113549.1.9.16.1.4";
const CONTENT_TYPE: &str = "1.2.840.113549.1.9.3";
const MESSAGE_DIGEST: &str = "1.2.840.113549.1.9.4";
const SIGNING_CERT: &str = "1.2.840.113549.1.9.16.2.12";
const SIGNING_CERT_V2: &str = "1.2.840.113549.1.9.16.2.47";

fn identity() -> pkcs12::DigitalId {
    let p12 = std::fs::read(format!("{}/tests/data/rsa-aes.p12", env!("CARGO_MANIFEST_DIR"))).unwrap();
    pkcs12::open(&p12, "test").unwrap()
}

/// A signed attribute: its type and the SET of its values.
fn attribute(oid: &str, values: &[&[u8]]) -> Vec<u8> {
    der::seq(&[&der::oid(oid), &der::set_of(values)])
}

/// A SignedData whose encapsulated content has the type `encap_type` and whose one signer
/// signed the attributes `attrs`.
fn signed_data(id: &pkcs12::DigitalId, encap_type: &str, attrs: &[Vec<u8>]) -> Vec<u8> {
    signed_data_with_encap(id, &der::seq(&[&der::oid(encap_type)]), attrs)
}

/// A SignedData with the encapContentInfo `encap`, as it stands, and whose one signer signed the
/// attributes `attrs`.
fn signed_data_with_encap(id: &pkcs12::DigitalId, encap: &[u8], attrs: &[Vec<u8>]) -> Vec<u8> {
    let alg = DigestAlg::Sha256;
    let refs: Vec<&[u8]> = attrs.iter().map(Vec::as_slice).collect();
    let set = der::set_of(&refs);
    let signature = id.key.sign(alg, &set).unwrap();
    let mut signed_attrs = set;
    signed_attrs[0] = tag::ctx(0);
    let cert = &id.certificate;
    let sid = der::seq(&[&cert.issuer.raw, &der::uint(&cert.serial)]);
    let signer = der::seq(&[&der::int(1), &sid, &alg.algorithm(), &signed_attrs, &id.key.signature_algorithm(alg), &der::octets(&signature)]);
    let signed_data =
        der::seq(&[&der::int(1), &der::set_of(&[&alg.algorithm()]), encap, &der::tlv(tag::ctx(0), &cert.raw), &der::set_of(&[&signer])]);
    der::seq(&[&der::oid(SIGNED_DATA), &der::explicit(0, &signed_data)])
}

/// Why `SignedData::parse` refuses `cms`.
fn refused(cms: &[u8]) -> String {
    match SignedData::parse(cms) {
        Err(Error::Malformed(why)) => why,
        other => panic!("expected the CMS to be refused, got {other:?}"),
    }
}

#[test]
fn signed_attributes_hold_one_content_type_and_one_message_digest() {
    let id = identity();
    let digest = DigestAlg::Sha256.digest(&[b"document"]);
    let (data, tst, md, other_md) = (der::oid(DATA), der::oid(TST_INFO), der::octets(&digest), der::octets(&[0; 32]));
    let content_type = attribute(CONTENT_TYPE, &[&data]);
    let message_digest = attribute(MESSAGE_DIGEST, &[&md]);

    // As a signer writes them: read, and the signature over them verifies.
    let sd = SignedData::parse(&signed_data(&id, DATA, &[content_type.clone(), message_digest.clone()])).unwrap();
    assert_eq!(sd.signer.content_type.as_deref(), Some(DATA));
    assert_eq!(sd.signer.message_digest.as_deref(), Some(digest.as_slice()));
    assert!(sd.verify_signature(&id.certificate, &digest).unwrap());

    // A second attribute of either kind, with the same value or another one, and an attribute
    // with two values or none.
    for (attrs, what) in [
        (vec![content_type.clone(), content_type.clone(), message_digest.clone()], "content type"),
        (vec![content_type.clone(), attribute(CONTENT_TYPE, &[&tst]), message_digest.clone()], "content type"),
        (vec![attribute(CONTENT_TYPE, &[&data, &tst]), message_digest.clone()], "content type"),
        (vec![attribute(CONTENT_TYPE, &[]), message_digest.clone()], "content type"),
        (vec![content_type.clone(), message_digest.clone(), message_digest.clone()], "message digest"),
        (vec![content_type.clone(), message_digest.clone(), attribute(MESSAGE_DIGEST, &[&other_md])], "message digest"),
        (vec![content_type.clone(), attribute(MESSAGE_DIGEST, &[&md, &other_md])], "message digest"),
        (vec![content_type.clone(), attribute(MESSAGE_DIGEST, &[])], "message digest"),
    ] {
        let why = refused(&signed_data(&id, DATA, &attrs));
        assert!(why.contains(&format!("one {what} with one value")), "{why}");
    }
}

#[test]
fn the_signed_content_type_is_the_type_of_the_encapsulated_content() {
    let id = identity();
    let digest = DigestAlg::Sha256.digest(&[b"document"]);
    let message_digest = attribute(MESSAGE_DIGEST, &[&der::octets(&digest)]);
    let signed_as = |oid: &str| attribute(CONTENT_TYPE, &[&der::oid(oid)]);

    // A PDF signature names data in both places, and an RFC 3161 token names TSTInfo in both.
    SignedData::parse(&signed_data(&id, DATA, &[signed_as(DATA), message_digest.clone()])).unwrap();
    SignedData::parse(&signed_data(&id, TST_INFO, &[signed_as(TST_INFO), message_digest.clone()])).unwrap();

    // The signature does not cover eContentType: here it was changed from data to signedData
    // (the last byte of the OID), and the signed attributes still say data.
    let why = refused(&signed_data(&id, SIGNED_DATA, &[signed_as(DATA), message_digest.clone()]));
    assert!(why.contains("not the encapsulated content type"), "{why}");

    // Without a content-type attribute there is nothing to compare here. The type is kept, and a
    // PDF signature's validation refuses one that is not data.
    let sd = SignedData::parse(&signed_data(&id, SIGNED_DATA, std::slice::from_ref(&message_digest))).unwrap();
    assert_eq!(sd.econtent_type, SIGNED_DATA);
}

#[test]
fn content_types_are_object_identifiers() {
    let id = identity();
    let digest = DigestAlg::Sha256.digest(&[b"document"]);
    let message_digest = attribute(MESSAGE_DIGEST, &[&der::octets(&digest)]);
    let content_type = attribute(CONTENT_TYPE, &[&der::oid(DATA)]);
    let not_an_oid = der::octets(DATA.as_bytes());

    // A content-type value that is not an OID would leave nothing to compare.
    let why = refused(&signed_data(&id, DATA, &[attribute(CONTENT_TYPE, &[&not_an_oid]), message_digest.clone()]));
    assert!(why.contains("expected an OID"), "{why}");

    // eContentType is required (RFC 5652 §5.2) and is an OID.
    let why = refused(&signed_data_with_encap(&id, &der::seq(&[&not_an_oid]), &[content_type.clone(), message_digest.clone()]));
    assert!(why.contains("expected an OID"), "{why}");
    let why = refused(&signed_data_with_encap(&id, &der::seq(&[]), &[content_type, message_digest]));
    assert!(why.contains("eContentType"), "{why}");
}

/// A SigningCertificate(V2) value holding one ESSCertID(v2) with `fields`.
fn ess(fields: &[&[u8]]) -> Vec<u8> {
    der::seq(&[&der::seq(&[&der::seq(fields)])])
}

/// An `issuerSerial` naming the issuer `issuer` (a DER Name) and the serial number `serial`.
fn issuer_serial(issuer: &[u8], serial: &[u8]) -> Vec<u8> {
    der::seq(&[&der::seq(&[&der::explicit(4, issuer)]), &der::tlv(tag::INTEGER, serial)])
}

/// `id`'s CMS, its signed attributes holding content type, message digest and `ess_attr`.
fn signed_with(id: &pkcs12::DigitalId, ess_attr: Vec<u8>) -> SignedData {
    let digest = DigestAlg::Sha256.digest(&[b"document"]);
    let attrs = [attribute(CONTENT_TYPE, &[&der::oid(DATA)]), attribute(MESSAGE_DIGEST, &[&der::octets(&digest)]), ess_attr];
    SignedData::parse(&signed_data(id, DATA, &attrs)).unwrap()
}

/// ESSCertID (RFC 2634) hashes with SHA-1; ESSCertIDv2 (RFC 5035) with the hash it names, SHA-256
/// when it names none. A hash made with another algorithm than the one that applies doesn't name
/// the certificate.
#[test]
fn a_signing_certificate_attribute_names_the_certificate_by_its_hash() {
    let id = identity();
    let cert = &id.certificate;
    let hash = |alg: DigestAlg| der::octets(&alg.digest(&[cert.raw.as_slice()]));
    let (sha1, sha256, sha384) = (hash(DigestAlg::Sha1), hash(DigestAlg::Sha256), hash(DigestAlg::Sha384));
    let named = |attr: Vec<u8>| signed_with(&id, attr).signed_attrs_name(cert);

    assert!(named(attribute(SIGNING_CERT, &[&ess(&[&sha1])])), "v1, SHA-1");
    assert!(!named(attribute(SIGNING_CERT, &[&ess(&[&sha256])])), "v1 with a SHA-256 hash");
    assert!(named(attribute(SIGNING_CERT_V2, &[&ess(&[&sha256])])), "v2, SHA-256 by default");
    assert!(!named(attribute(SIGNING_CERT_V2, &[&ess(&[&sha384])])), "v2 by default with a SHA-384 hash");
    let sha384_alg = DigestAlg::Sha384.algorithm();
    assert!(named(attribute(SIGNING_CERT_V2, &[&ess(&[&sha384_alg, &sha384])])), "v2 naming SHA-384");
    assert!(!named(attribute(SIGNING_CERT_V2, &[&ess(&[&sha384_alg, &sha256])])), "v2 naming SHA-384 with a SHA-256 hash");

    // Another certificate's hash names that one, not this.
    let other = std::fs::read_to_string(format!("{}/tests/data/ca.crt.pem", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let other = &craft_pkcs7::x509::load_certificates(other.as_bytes()).unwrap()[0];
    let sd = signed_with(&id, attribute(SIGNING_CERT_V2, &[&ess(&[&der::octets(&DigestAlg::Sha256.digest(&[other.raw.as_slice()]))])]));
    assert!(sd.signed_attrs_name(other) && !sd.signed_attrs_name(cert));
    // Without the attribute, nothing is named and any certificate passes.
    let digest = DigestAlg::Sha256.digest(&[b"document"]);
    let bare = [attribute(CONTENT_TYPE, &[&der::oid(DATA)]), attribute(MESSAGE_DIGEST, &[&der::octets(&digest)])];
    let sd = SignedData::parse(&signed_data(&id, DATA, &bare)).unwrap();
    assert!(sd.signer.signing_certificate_ids.is_empty() && sd.signed_attrs_name(other));
}

/// With an `issuerSerial`, the serial number and the issuer must be the certificate's too. A
/// serial written with a leading zero byte is the same number.
#[test]
fn the_issuer_and_serial_of_a_signing_certificate_attribute_must_match() {
    let id = identity();
    let cert = &id.certificate;
    let sha256 = der::octets(&DigestAlg::Sha256.digest(&[cert.raw.as_slice()]));
    let named = |issuer: &[u8], serial: &[u8]| {
        signed_with(&id, attribute(SIGNING_CERT_V2, &[&ess(&[&sha256, &issuer_serial(issuer, serial)])])).signed_attrs_name(cert)
    };
    let mut other_serial = cert.serial.clone();
    if let Some(last) = other_serial.last_mut() {
        *last ^= 1;
    }
    let padded: Vec<u8> = [&[0][..], &cert.serial].concat();
    let other_issuer = craft_pkcs7::Name::build("Someone Else", "", "", "", "US").raw;

    assert!(named(&cert.issuer.raw, &cert.serial), "the certificate's own issuer and serial");
    assert!(named(&cert.issuer.raw, &padded), "the serial with a leading zero byte");
    assert!(!named(&cert.issuer.raw, &other_serial), "another serial");
    assert!(!named(&other_issuer, &cert.serial), "another issuer");
}

/// A signing-certificate attribute that can't be read can't name the signer's certificate, so the
/// CMS is refused rather than read as naming none. A hash algorithm this crate doesn't know is
/// unsupported, not malformed.
#[test]
fn an_unreadable_signing_certificate_attribute_is_refused() {
    let id = identity();
    let cert = &id.certificate;
    let digest = DigestAlg::Sha256.digest(&[b"document"]);
    let sha256 = der::octets(&DigestAlg::Sha256.digest(&[cert.raw.as_slice()]));
    let serial = der::tlv(tag::INTEGER, &cert.serial);
    let names = der::seq(&[&der::explicit(4, &cert.issuer.raw)]);
    let base = [attribute(CONTENT_TYPE, &[&der::oid(DATA)]), attribute(MESSAGE_DIGEST, &[&der::octets(&digest)])];
    let with = |attr: Vec<u8>| {
        let mut attrs = base.to_vec();
        attrs.push(attr);
        signed_data(&id, DATA, &attrs)
    };
    for (oid, value) in [
        // No value, or a value that is not a SigningCertificate.
        (SIGNING_CERT_V2, None),
        (SIGNING_CERT_V2, Some(der::octets(&[1]))),
        (SIGNING_CERT, Some(der::seq(&[]))),
        (SIGNING_CERT_V2, Some(der::seq(&[&der::octets(&[1])]))),
        // No ESSCertID, or an empty one.
        (SIGNING_CERT_V2, Some(der::seq(&[&der::seq(&[])]))),
        (SIGNING_CERT, Some(ess(&[]))),
        // certHash not an OCTET STRING; a hash algorithm with no OID, or with no hash after it.
        (SIGNING_CERT_V2, Some(ess(&[&der::int(1)]))),
        (SIGNING_CERT_V2, Some(ess(&[&der::seq(&[])]))),
        (SIGNING_CERT_V2, Some(ess(&[&DigestAlg::Sha256.algorithm()]))),
        // In v1 there is no hash algorithm.
        (SIGNING_CERT, Some(ess(&[&DigestAlg::Sha1.algorithm(), &sha256]))),
        // issuerSerial: not a SEQUENCE, a part missing, a serial that is not an INTEGER or empty,
        // GeneralNames that are not a SEQUENCE, or a directoryName with nothing in it or with no
        // Name in it.
        (SIGNING_CERT_V2, Some(ess(&[&sha256, &der::octets(&[1])]))),
        (SIGNING_CERT_V2, Some(ess(&[&sha256, &der::seq(&[&names])]))),
        (SIGNING_CERT_V2, Some(ess(&[&sha256, &der::seq(&[&names, &der::octets(&cert.serial)])]))),
        (SIGNING_CERT_V2, Some(ess(&[&sha256, &der::seq(&[&names, &der::tlv(tag::INTEGER, &[])])]))),
        (SIGNING_CERT_V2, Some(ess(&[&sha256, &der::seq(&[&der::octets(&[1]), &serial])]))),
        (SIGNING_CERT_V2, Some(ess(&[&sha256, &der::seq(&[&der::seq(&[&der::tlv(tag::ctx(4), &[])]), &serial])]))),
        (SIGNING_CERT_V2, Some(ess(&[&sha256, &der::seq(&[&der::seq(&[&der::explicit(4, &der::octets(&[1]))]), &serial])]))),
    ] {
        let attr = match &value {
            Some(v) => attribute(oid, &[v]),
            None => attribute(oid, &[]),
        };
        refused(&with(attr));
    }
    let unknown = der::seq(&[&der::oid("1.2.3.4")]);
    let cms = with(attribute(SIGNING_CERT_V2, &[&ess(&[&unknown, &sha256])]));
    assert!(matches!(SignedData::parse(&cms), Err(Error::Unsupported(_))));
}

/// The signed attributes hold at most one signing-certificate and one signing-certificate-v2
/// attribute, each with one value (RFC 2634 §5.4, RFC 5035 §3). Each costs a hash of every
/// certificate it is checked against, so repeats would let a file ask for any amount of hashing.
#[test]
fn a_repeated_signing_certificate_attribute_is_refused() {
    let id = identity();
    let digest = DigestAlg::Sha256.digest(&[b"document"]);
    let hash = |alg: DigestAlg| der::octets(&alg.digest(&[id.certificate.raw.as_slice()]));
    let (v1, v2) = (ess(&[&hash(DigestAlg::Sha1)]), ess(&[&hash(DigestAlg::Sha256)]));
    let with = |extra: &[Vec<u8>]| {
        let mut attrs = vec![attribute(CONTENT_TYPE, &[&der::oid(DATA)]), attribute(MESSAGE_DIGEST, &[&der::octets(&digest)])];
        attrs.extend_from_slice(extra);
        signed_data(&id, DATA, &attrs)
    };
    let one_of_each = SignedData::parse(&with(&[attribute(SIGNING_CERT, &[&v1]), attribute(SIGNING_CERT_V2, &[&v2])])).unwrap();
    assert!(one_of_each.signed_attrs_name(&id.certificate), "one of each kind is read");
    for (oid, value) in [(SIGNING_CERT, &v1), (SIGNING_CERT_V2, &v2)] {
        let why = refused(&with(&[attribute(oid, &[value]), attribute(oid, &[value])]));
        assert!(why.contains("one value"), "a second attribute: {why}");
        let why = refused(&with(&[attribute(oid, &[value, value])]));
        assert!(why.contains("one value"), "a second value: {why}");
    }
}

/// A certificate can carry an issuer that is no Name (here its RDN is a SEQUENCE, not a SET) and
/// still be read. Signing with it leaves `issuerSerial` out, so what is written can be read back;
/// the hash still names the certificate.
#[test]
fn a_signature_by_a_certificate_whose_issuer_is_no_name_can_be_read_back() {
    use craft_pkcs7::x509::{Certificate, Name};
    let raw = der::seq(&[&der::seq(&[&der::seq(&[&der::oid("2.5.4.3"), &der::utf8("Legacy")])])]);
    let key = craft_pkcs7::PrivateKey::generate_p256().unwrap();
    let from = der::Time { year: 2026, month: 1, day: 1, hour: 0, minute: 0, second: 0 };
    let cert = Certificate::self_signed(&Name { attrs: Vec::new(), raw }, &key, from, 1, &[1]).unwrap();
    let digest = DigestAlg::Sha256.digest(&[b"document"]);

    let sd = SignedData::parse(&craft_pkcs7::cms::sign_detached(&key, &cert, &[], DigestAlg::Sha256, &digest).unwrap()).unwrap();
    assert_eq!(sd.signer_certificate(), Some(&cert));
    assert!(sd.verify_signature(&cert, &digest).unwrap());
    assert!(!sd.signer.signing_certificate_ids.is_empty() && sd.signed_attrs_name(&cert), "named by its hash");
}
