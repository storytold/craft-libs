//! Chain building: which certificates may vouch for which (RFC 5280 §6.1, the parts that matter
//! for trust). Certificates are issued in-process with chosen extensions, so every refusal is
//! tested on its own.

use craft_pkcs7::PrivateKey;
use craft_pkcs7::cms::{self, EssCertId, SignedData};
use craft_pkcs7::der::{self, Time, tag};
use craft_pkcs7::keys::DigestAlg;
use craft_pkcs7::x509::{Certificate, Name, RefusedWhy, SigningProblem, build_chain, build_chain_noted};

fn time(year: u32) -> Time {
    Time { year, month: 6, day: 1, hour: 12, minute: 0, second: 0 }
}

fn ext(oid: &str, value: &[u8]) -> Vec<u8> {
    der::seq(&[&der::oid(oid), &der::boolean(true), &der::octets(value)])
}

/// basicConstraints: `cA` (omitted when false, as DER does) and an optional `pathLenConstraint`.
fn basic_constraints(ca: bool, path_len: Option<u64>) -> Vec<u8> {
    let mut parts: Vec<Vec<u8>> = Vec::new();
    if ca {
        parts.push(der::boolean(true));
    }
    if let Some(n) = path_len {
        parts.push(der::int(n));
    }
    let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    ext("2.5.29.19", &der::seq(&refs))
}

const DIGITAL_SIGNATURE: u8 = 0x80;
const KEY_CERT_SIGN: u8 = 0x04;

fn key_usage(bits: u8) -> Vec<u8> {
    ext("2.5.29.15", &der::tlv(tag::BIT_STRING, &[1, bits]))
}

struct Party {
    name: Name,
    key: PrivateKey,
    cert: Certificate,
}

/// A certificate for a fresh key, signed by `issuer` (or by itself).
fn issue(cn: &str, issuer: Option<&Party>, valid: (u32, u32), extensions: &[Vec<u8>]) -> Party {
    issue_for(PrivateKey::generate_p256().unwrap(), cn, issuer, valid, extensions)
}

/// A certificate for `key`, signed by `issuer` (or by itself).
fn issue_for(key: PrivateKey, cn: &str, issuer: Option<&Party>, valid: (u32, u32), extensions: &[Vec<u8>]) -> Party {
    let name = Name::build(cn, "", "Chain Tests", "", "US");
    let signer = issuer.map_or(&key, |i| &i.key);
    let issuer_name = issuer.map_or(&name, |i| &i.name);
    let alg = signer.preferred_digest();
    let sig_alg = signer.signature_algorithm(alg);
    let exts: Vec<&[u8]> = extensions.iter().map(Vec::as_slice).collect();
    let mut fields: Vec<Vec<u8>> = Vec::new();
    // v3 when there are extensions; with none, a v1 certificate (no version field), as old roots.
    if !exts.is_empty() {
        fields.push(der::explicit(0, &der::int(2)));
    }
    fields.extend([
        der::uint(&[1 + cn.len() as u8]),
        sig_alg.clone(),
        issuer_name.raw.clone(),
        der::seq(&[&time(valid.0).encode(), &time(valid.1).encode()]),
        name.raw.clone(),
        key.public_key().spki(),
    ]);
    if !exts.is_empty() {
        fields.push(der::explicit(3, &der::seq(&exts)));
    }
    let refs: Vec<&[u8]> = fields.iter().map(Vec::as_slice).collect();
    let tbs = der::seq(&refs);
    let signature = signer.sign(alg, &tbs).unwrap();
    let cert = Certificate::parse(&der::seq(&[&tbs, &sig_alg, &der::bit_string(&signature)])).unwrap();
    Party { name, key, cert }
}

const FOREVER: (u32, u32) = (2020, 2040);

fn root() -> Party {
    issue("Test Root", None, FOREVER, &[basic_constraints(true, None), key_usage(KEY_CERT_SIGN)])
}

fn ca(cn: &str, under: &Party, path_len: Option<u64>) -> Party {
    issue(cn, Some(under), FOREVER, &[basic_constraints(true, path_len), key_usage(KEY_CERT_SIGN)])
}

fn end_entity(cn: &str, under: &Party) -> Party {
    issue(cn, Some(under), FOREVER, &[basic_constraints(false, None), key_usage(DIGITAL_SIGNATURE)])
}

fn names(chain: &[&Certificate]) -> Vec<String> {
    chain.iter().map(|c| c.subject.common_name().unwrap_or_default().to_string()).collect()
}

#[test]
fn a_proper_chain_is_built() {
    let r = root();
    let i = ca("Intermediate", &r, None);
    let l = end_entity("Leaf", &i);
    let pool = [i.cert.clone(), r.cert.clone()];
    assert_eq!(names(&build_chain(&l.cert, &pool, None)), ["Leaf", "Intermediate", "Test Root"]);
    assert_eq!(names(&build_chain(&l.cert, &pool, Some(time(2026)))), ["Leaf", "Intermediate", "Test Root"]);
}

#[test]
fn an_end_entity_certificate_cannot_issue() {
    let r = root();
    let e = end_entity("Ordinary Subscriber", &r);
    // A certificate its holder made with the end-entity key.
    let forged = end_entity("Bank AG", &e);
    let pool = [e.cert.clone(), r.cert.clone()];
    let (chain, why) = build_chain_noted(&forged.cert, &pool, None);
    assert_eq!(names(&chain), ["Bank AG"], "the subscriber certificate does not vouch for what it signed");
    let why = why.unwrap();
    assert_eq!(why.why, RefusedWhy::NotCa, "the reason is reported");
    assert_eq!((why.issuer, why.subject), (&e.cert, &forged.cert), "with the two certificates it is about");
    // Neither does one without basicConstraints (not a v1 root: it has an issuer).
    let plain = issue("No Constraints", Some(&r), FOREVER, &[]);
    let under_plain = end_entity("Under Plain", &plain);
    let pool = [plain.cert.clone(), r.cert.clone()];
    assert_eq!(names(&build_chain(&under_plain.cert, &pool, None)), ["Under Plain"]);
    // CA:TRUE does not help when keyUsage leaves out keyCertSign…
    let signing_only = issue("Signing Only CA", Some(&r), FOREVER, &[basic_constraints(true, None), key_usage(DIGITAL_SIGNATURE)]);
    let below = end_entity("Below Signing Only", &signing_only);
    let pool = [signing_only.cert.clone(), r.cert.clone()];
    assert_eq!(names(&build_chain(&below.cert, &pool, None)), ["Below Signing Only"]);
    // …and a CA with no keyUsage at all is fine.
    let any_usage = issue("Any Usage CA", Some(&r), FOREVER, &[basic_constraints(true, None)]);
    let below = end_entity("Below Any Usage", &any_usage);
    let pool = [any_usage.cert.clone(), r.cert.clone()];
    assert_eq!(names(&build_chain(&below.cert, &pool, None)), ["Below Any Usage", "Any Usage CA", "Test Root"]);
}

#[test]
fn a_path_length_constraint_limits_the_cas_below() {
    let r = root();
    let i1 = ca("Constrained", &r, Some(0));
    let i2 = ca("Sub CA", &i1, None);
    let l = end_entity("Leaf", &i2);
    let pool = [i1.cert.clone(), i2.cert.clone(), r.cert.clone()];
    // pathLen 0: no CA may follow it, so Sub CA's issuer is refused and the chain stops there.
    assert_eq!(names(&build_chain(&l.cert, &pool, None)), ["Leaf", "Sub CA"]);
    assert_eq!(build_chain_noted(&l.cert, &pool, None).1.map(|w| w.why), Some(RefusedWhy::PathLength));
    // pathLen 0 directly above the leaf is fine, and pathLen 1 allows one CA below.
    let direct = end_entity("Direct Leaf", &i1);
    assert_eq!(names(&build_chain(&direct.cert, &pool, None)), ["Direct Leaf", "Constrained", "Test Root"]);
    let i1 = ca("Constrained 1", &r, Some(1));
    let i2 = ca("Sub CA 1", &i1, None);
    let l = end_entity("Leaf 1", &i2);
    let pool = [i1.cert.clone(), i2.cert.clone(), r.cert.clone()];
    assert_eq!(names(&build_chain(&l.cert, &pool, None)), ["Leaf 1", "Sub CA 1", "Constrained 1", "Test Root"]);
}

#[test]
fn issuers_must_have_been_valid_when_it_matters() {
    let r = root();
    let old = issue("Short Lived CA", Some(&r), (2020, 2022), &[basic_constraints(true, None), key_usage(KEY_CERT_SIGN)]);
    let l = end_entity("Leaf", &old);
    let pool = [old.cert.clone(), r.cert.clone()];
    assert_eq!(names(&build_chain(&l.cert, &pool, Some(time(2021)))), ["Leaf", "Short Lived CA", "Test Root"]);
    let (chain, why) = build_chain_noted(&l.cert, &pool, Some(time(2023)));
    assert_eq!(names(&chain), ["Leaf"], "expired by then");
    assert_eq!(why.map(|w| w.why), Some(RefusedWhy::NotValid));
    assert_eq!(names(&build_chain(&l.cert, &pool, Some(time(2019)))), ["Leaf"], "not yet valid");
    // With no time to judge by, nothing is refused on validity.
    assert_eq!(names(&build_chain(&l.cert, &pool, None)).len(), 3);
}

#[test]
fn an_old_v1_self_signed_root_without_constraints_still_anchors() {
    // No extensions at all: basicConstraints absent, as in v1 roots.
    let r = issue("Old V1 Root", None, FOREVER, &[]);
    assert!(r.cert.is_self_signed() && !r.cert.has_basic_constraints && r.cert.may_issue());
    let i = ca("Under V1", &r, None);
    let l = end_entity("Leaf", &i);
    let pool = [i.cert.clone(), r.cert.clone()];
    assert_eq!(names(&build_chain(&l.cert, &pool, None)), ["Leaf", "Under V1", "Old V1 Root"]);
    // A self-signed certificate that says CA:FALSE is not a root that can issue.
    let not_a_ca = issue("Self Signed Leaf", None, FOREVER, &[basic_constraints(false, None)]);
    assert!(!not_a_ca.cert.may_issue());
}

#[test]
fn a_v3_self_signed_certificate_without_constraints_is_not_a_root_that_issues() {
    // A self-signed v3 ID with no basicConstraints and no key usage (only a key identifier): it
    // may sign documents, but it may not vouch for anyone else.
    let id = issue("Self Signed V3 ID", None, FOREVER, &[ext("2.5.29.14", &der::octets(&[1, 2, 3, 4]))]);
    assert!(id.cert.is_self_signed() && !id.cert.has_basic_constraints && id.cert.version == 2);
    assert!(!id.cert.may_issue());
    let l = end_entity("Leaf", &id);
    assert_eq!(names(&build_chain(&l.cert, std::slice::from_ref(&id.cert), None)), ["Leaf"]);
}

const KEY_ENCIPHERMENT: u8 = 0x20;
const SERVER_AUTH: &str = "1.3.6.1.5.5.7.3.1";

fn extended_key_usage(oids: &[&str]) -> Vec<u8> {
    let encoded: Vec<Vec<u8>> = oids.iter().map(|o| der::oid(o)).collect();
    let refs: Vec<&[u8]> = encoded.iter().map(Vec::as_slice).collect();
    der::seq(&[&der::oid("2.5.29.37"), &der::octets(&der::seq(&refs))])
}

fn signer_with(cn: &str, under: &Party, extensions: &[Vec<u8>]) -> Party {
    let mut all = vec![basic_constraints(false, None)];
    all.extend_from_slice(extensions);
    issue(cn, Some(under), FOREVER, &all)
}

#[test]
fn the_signer_certificate_must_allow_document_signing() {
    let r = root();
    let problem = |exts: &[Vec<u8>]| signer_with("Signer", &r, exts).cert.signing_problem();
    // Key usage without digitalSignature or nonRepudiation.
    assert_eq!(problem(&[key_usage(KEY_CERT_SIGN)]), Some(SigningProblem::KeyUsage));
    assert!(problem(&[key_usage(KEY_ENCIPHERMENT)]).is_some());
    assert!(problem(&[key_usage(DIGITAL_SIGNATURE)]).is_none());
    // nonRepudiation alone is enough.
    assert!(problem(&[key_usage(0x40)]).is_none());
    // Extended key usage without a document-signing purpose.
    assert_eq!(problem(&[extended_key_usage(&[SERVER_AUTH])]), Some(SigningProblem::ExtendedKeyUsage));
    for ok in ["2.5.29.37.0", "1.3.6.1.5.5.7.3.4", "1.3.6.1.5.5.7.3.36", "1.2.840.113583.1.1.5", "1.3.6.1.4.1.311.10.3.12"] {
        assert!(problem(&[extended_key_usage(&[SERVER_AUTH, ok])]).is_none(), "{ok}");
    }
    // An unknown critical extension refuses; the same extension non-critical does not.
    let unknown = "1.2.3.4.5.6";
    assert_eq!(problem(&[ext(unknown, &der::octets(&[0]))]), Some(SigningProblem::UnknownCritical(vec![unknown.to_string()])));
    assert!(problem(&[der::seq(&[&der::oid(unknown), &der::octets(&der::octets(&[0]))])]).is_none());
    // Critical extensions this crate knows, or may accept as they are, don't refuse.
    assert!(problem(&[ext("2.5.29.32", &der::seq(&[]))]).is_none());
    // No extensions at all, and the self-signed certificates this crate makes, may sign.
    assert!(issue("Plain", Some(&r), FOREVER, &[]).cert.signing_problem().is_none());
    let key = PrivateKey::generate_p256().unwrap();
    let name = Name::build("Own ID", "", "", "", "US");
    assert!(Certificate::self_signed(&name, &key, time(2026), 5, &[1]).unwrap().signing_problem().is_none());
}

#[test]
fn a_smart_cards_certificates_that_may_not_sign_say_why() {
    // A DoD CAC's four certificates, all under the same name; only the signing one may sign.
    let r = root();
    let problem = |exts: &[Vec<u8>]| signer_with("DOE.JANE.1234567890", &r, exts).cert.signing_problem();
    let encryption = problem(&[key_usage(KEY_ENCIPHERMENT), extended_key_usage(&["1.3.6.1.5.5.7.3.4"])]);
    assert_eq!(encryption, Some(SigningProblem::KeyUsage));
    let logon = problem(&[key_usage(DIGITAL_SIGNATURE), extended_key_usage(&["1.3.6.1.4.1.311.20.2.2", "1.3.6.1.5.5.7.3.2"])]);
    assert_eq!(logon, Some(SigningProblem::ExtendedKeyUsage));
    let card_auth = problem(&[key_usage(DIGITAL_SIGNATURE), extended_key_usage(&["2.16.840.1.101.3.6.8"])]);
    assert_eq!(card_auth, logon);
    let signing = problem(&[key_usage(DIGITAL_SIGNATURE | 0x40), extended_key_usage(&["1.3.6.1.5.5.7.3.4", "1.3.6.1.4.1.311.10.3.12"])]);
    assert_eq!(signing, None);
}

#[test]
fn unreadable_constraint_extensions_fail_closed() {
    // keyUsage present but not a BIT STRING: no usage at all, so no keyCertSign.
    let bad_usage = ext("2.5.29.15", &[0xff, 0x00]);
    let c = issue("Bad Usage CA", Some(&root()), FOREVER, &[basic_constraints(true, None), bad_usage]);
    assert_eq!(c.cert.key_usage, Some(0));
    assert!(!c.cert.may_issue());
    // pathLenConstraint present but negative: no CA may follow, not any number.
    let negative = ext("2.5.29.19", &der::seq(&[&der::boolean(true), &der::tlv(tag::INTEGER, &[0xff])]));
    let c = issue("Negative PathLen CA", Some(&root()), FOREVER, &[negative]);
    assert!(c.cert.is_ca);
    assert_eq!(c.cert.path_len, Some(0));
    // basicConstraints present but unparsable: present, not a CA, so not an "old v1 root".
    let garbage = ext("2.5.29.19", &[0x30, 0x05, 0x01]);
    let c = issue("Garbled Constraints", None, FOREVER, &[garbage]);
    assert!(c.cert.has_basic_constraints && !c.cert.is_ca && !c.cert.may_issue());
}

#[test]
fn an_unreadable_extended_key_usage_allows_no_purpose() {
    // An extendedKeyUsage that is present restricts the key even when it doesn't parse:
    // truncated, critical or not; a SET instead of a SEQUENCE; or a member that isn't an OID.
    // Each would otherwise read as "no restriction", or as only its readable members.
    let r = root();
    let any = der::oid("2.5.29.37.0");
    let truncated = [0x30, 0x05, 0x06];
    let malformed = [
        ext("2.5.29.37", &truncated),
        der::seq(&[&der::oid("2.5.29.37"), &der::octets(&truncated)]),
        ext("2.5.29.37", &der::tlv(tag::SET, &any)),
        ext("2.5.29.37", &der::seq(&[&der::int(1), &any])),
    ];
    for (i, eku) in malformed.into_iter().enumerate() {
        let signer = signer_with("Malformed EKU", &r, &[key_usage(DIGITAL_SIGNATURE), eku]);
        assert_eq!(signer.cert.extended_key_usage.as_deref(), Some(&[][..]), "case {i}");
        assert_eq!(signer.cert.signing_problem(), Some(SigningProblem::ExtendedKeyUsage), "case {i}");
    }
    // The same document-signing purpose, well formed, may sign.
    let good = signer_with("Good EKU", &r, &[key_usage(DIGITAL_SIGNATURE), extended_key_usage(&["2.5.29.37.0"])]);
    assert_eq!(good.cert.signing_problem(), None);
}

/// A CA certificate with a critical extension this crate does not enforce (here name constraints)
/// vouches for nothing: what that extension limits would go unchecked. A self-signed root's
/// extensions are the trust store's business, so such a root still anchors.
#[test]
fn an_issuer_with_an_unprocessed_critical_extension_does_not_vouch() {
    let name_constraints = ext("2.5.29.30", &der::seq(&[]));
    let r = root();
    let constrained =
        issue("Name Constrained CA", Some(&r), FOREVER, &[basic_constraints(true, None), key_usage(KEY_CERT_SIGN), name_constraints.clone()]);
    let l = end_entity("Outside Its Names", &constrained);
    let pool = [constrained.cert.clone(), r.cert.clone()];
    let (chain, why) = build_chain_noted(&l.cert, &pool, None);
    assert_eq!(names(&chain), ["Outside Its Names"]);
    assert_eq!(why.map(|w| w.why), Some(RefusedWhy::UnknownCritical), "the reason is reported");
    let constrained_root =
        issue("Name Constrained Root", None, FOREVER, &[basic_constraints(true, None), key_usage(KEY_CERT_SIGN), name_constraints]);
    let i = ca("Under Constrained Root", &constrained_root, None);
    let l = end_entity("Leaf", &i);
    let pool = [i.cert.clone(), constrained_root.cert.clone()];
    assert_eq!(names(&build_chain(&l.cert, &pool, None)), ["Leaf", "Under Constrained Root", "Name Constrained Root"]);
}

/// Standards-shaped evidence signed by a directly issued responder, not merely a parse fixture.
#[test]
fn delegated_ocsp_requires_the_issuer_signature_eku_and_response_signature() {
    use craft_pkcs7::keys::DigestAlg;
    use craft_pkcs7::revocation::{OcspResponse, RevocationStatus};

    let issuer = root();
    let leaf = end_entity("OCSP Leaf", &issuer);
    let responder = signer_with("OCSP Responder", &issuer, &[extended_key_usage(&["1.3.6.1.5.5.7.3.9"])]);
    let missing_eku = signer_with("No OCSP EKU", &issuer, &[]);
    let wrong_eku = signer_with("Wrong OCSP EKU", &issuer, &[extended_key_usage(&[SERVER_AUTH])]);
    // Same issuer name, different key: name equality alone must not authorize delegation.
    let other_issuer = root();
    let wrong_issuer = signer_with("Wrong Issuer", &other_issuer, &[extended_key_usage(&["1.3.6.1.5.5.7.3.9"])]);
    let at = time(2026);
    let hash = DigestAlg::Sha256;
    let id = der::seq(&[
        &hash.algorithm(),
        &der::octets(&hash.digest(&[&leaf.cert.issuer.raw])),
        &der::octets(&hash.digest(&[&issuer.key.public_key().key_bits()])),
        &der::uint(&leaf.cert.serial),
    ]);
    let single = der::seq(&[&id, &der::tlv(tag::ctx_prim(0), &[]), &at.encode(), &der::explicit(0, &time(2027).encode())]);
    let evidence = |responder: &Party, key: &PrivateKey, certs: &[u8], by_key: bool| {
        let identity = if by_key {
            der::explicit(2, &der::octets(&DigestAlg::Sha1.digest(&[&responder.key.public_key().key_bits()])))
        } else {
            der::explicit(1, &responder.name.raw)
        };
        let tbs = der::seq(&[&identity, &at.encode(), &der::seq(&[&single])]);
        let signature = key.sign(hash, &tbs).unwrap();
        let basic = der::seq(&[&tbs, &key.signature_algorithm(hash), &der::bit_string(&signature), certs]);
        der::seq(&[&der::tlv(tag::ENUMERATED, &[0]), &der::explicit(0, &der::seq(&[&der::oid("1.3.6.1.5.5.7.48.1.1"), &der::octets(&basic)]))])
    };
    for by_key in [false, true] {
        for (party, signing_key, expected) in [
            (&responder, &responder.key, RevocationStatus::Good),
            (&responder, &other_issuer.key, RevocationStatus::Unknown),
            (&missing_eku, &missing_eku.key, RevocationStatus::Unknown),
            (&wrong_eku, &wrong_eku.key, RevocationStatus::Unknown),
            (&wrong_issuer, &wrong_issuer.key, RevocationStatus::Unknown),
        ] {
            let certs = der::explicit(0, &der::seq(&[&party.cert.raw]));
            let response = OcspResponse::parse(&evidence(party, signing_key, &certs, by_key)).unwrap();
            assert_eq!(response.check(&leaf.cert, &issuer.cert, at), expected);
            // Even each rejected case must reach policy with a parsed responder certificate.
            assert_eq!(response.into_parts().responder_cert.as_ref(), Some(&party.cert));
        }
        // Extra wrapper nesting is not recursively searched for a usable certificate.
        let nested = der::explicit(0, &der::seq(&[&der::seq(&[&responder.cert.raw])]));
        let response = OcspResponse::parse(&evidence(&responder, &responder.key, &nested, by_key)).unwrap();
        assert_eq!(response.check(&leaf.cert, &issuer.cert, at), RevocationStatus::Unknown);
        assert!(response.into_parts().responder_cert.is_none());
        // A truncated DER child inside [0] is malformed, not missing evidence to trust.
        let malformed = der::explicit(0, &[tag::SEQUENCE, 0x82, 0x01]);
        assert!(OcspResponse::parse(&evidence(&responder, &responder.key, &malformed, by_key)).is_err());
    }
}

/// `cms` (a ContentInfo) rewritten, without any private key, so its SID names `cert` and it
/// carries `carried`, in that order; the signed attributes and the signature value stay as they
/// were.
fn name_another_signer(cms: &[u8], cert: &Certificate, carried: &[&Certificate]) -> Vec<u8> {
    let (ci, _) = der::Tlv::parse(cms).unwrap();
    let ci = ci.children().unwrap();
    let sd = ci[1].inner().unwrap().children().unwrap();
    let [version, digests, encap, _certs, signers] = sd.as_slice() else { panic!("SignedData with certificates") };
    let signer = signers.children().unwrap()[0].children().unwrap();
    let sid = der::seq(&[&cert.issuer.raw, &der::uint(&cert.serial)]);
    let mut fields: Vec<&[u8]> = signer.iter().map(|t| t.raw).collect();
    fields[1] = &sid;
    let signer = der::seq(&fields);
    let carried: Vec<u8> = carried.iter().flat_map(|c| c.raw.iter().copied()).collect();
    let sd = der::seq(&[version.raw, digests.raw, encap.raw, &der::tlv(tag::ctx(0), &carried), &der::set_of(&[&signer])]);
    der::seq(&[ci[0].raw, &der::explicit(0, &sd)])
}

/// Two certificates the same CA issued for the same key under different names. The signed
/// attributes name the one the signer chose; the other, put in its place in the unsigned part of
/// the CMS, verifies the signature but is not the one named.
#[test]
fn another_certificate_for_the_same_key_is_not_the_one_the_signature_names() {
    let r = root();
    let exts = [basic_constraints(false, None), key_usage(DIGITAL_SIGNATURE)];
    let Party { key, cert: chosen, .. } = issue_for(PrivateKey::generate_p256().unwrap(), "Alice Personal", Some(&r), FOREVER, &exts);
    let Party { key, cert: other, .. } = issue_for(key, "Alice Director of Finance", Some(&r), FOREVER, &exts);
    // The same issuer and serial as the chosen one (the test CA numbers by name length), so the
    // SID matches both.
    let Party { key, cert: twin, .. } = issue_for(key, "Alice Director", Some(&r), FOREVER, &exts);
    assert_eq!(chosen.public_key, other.public_key);
    assert_eq!((&chosen.issuer, &chosen.serial), (&twin.issuer, &twin.serial));

    let digest = DigestAlg::Sha256.digest(&[b"document".as_slice()]);
    let signed = cms::sign_detached(&key, &chosen, &[], DigestAlg::Sha256, &digest).unwrap();
    let sd = SignedData::parse(&signed).unwrap();
    assert_eq!(sd.signer_certificate(), Some(&chosen));
    assert!(sd.signed_attrs_name(&chosen), "the signer's own certificate is named");

    let swapped = SignedData::parse(&name_another_signer(&signed, &other, &[&other])).unwrap();
    let cert = swapped.signer_certificate().unwrap();
    assert_eq!(cert, &other);
    assert!(swapped.verify_signature(cert, &digest).unwrap(), "the key is the same");
    assert!(!swapped.signed_attrs_name(cert), "a certificate for the same key under another name is not named");

    // Two carried certificates the SID matches: the one the signed attributes name is the
    // signer's, wherever it is in the list.
    let both = SignedData::parse(&name_another_signer(&signed, &chosen, &[&twin, &chosen])).unwrap();
    assert!(!both.signed_attrs_name(&twin));
    assert_eq!(both.signer_certificate(), Some(&chosen));
}

/// The issuer a signing-certificate attribute gives is compared as a name (RFC 5280 §7.1), not as
/// bytes: written in the other string type or case it is still the certificate's issuer; with its
/// RDNs in another order it is another name.
#[test]
fn the_signing_certificate_attribute_gives_the_issuer_as_a_name() {
    let r = root();
    let cert = end_entity("Leaf", &r).cert;
    let named_by = |rdns: &[&[u8]]| EssCertId {
        digest: DigestAlg::Sha256,
        hash: DigestAlg::Sha256.digest(&[cert.raw.as_slice()]),
        issuer: Some(der::seq(rdns).into()),
        serial: Some(cert.serial.clone()),
    };
    let rdn = |oid: &str, value: Vec<u8>| der::set_of(&[&der::seq(&[&der::oid(oid), &value])]);
    // The issuer has C as a PrintableString and O and CN as UTF8Strings.
    let c = rdn("2.5.4.6", der::utf8("us"));
    let o = rdn("2.5.4.10", der::printable("CHAIN  TESTS"));
    let cn = rdn("2.5.4.3", der::printable("test root"));
    assert_ne!(der::seq(&[&c, &o, &cn]), cert.issuer.raw);
    assert!(named_by(&[&c, &o, &cn]).names(&cert), "the same name in other string types and case");
    assert!(!named_by(&[&cn, &o, &c]).names(&cert), "the same RDNs in reverse order");
}

/// A domainComponent matches without regard to ASCII case (RFC 5280 §7.3); other IA5String values
/// still compare by their bytes. Text folds a word-final capital sigma to sigma, as RFC 3454 B.2
/// does, so the name matches however its sigma is written.
#[test]
fn a_domain_component_matches_in_any_case_and_a_final_sigma_is_a_sigma() {
    const DC: &str = "0.9.2342.19200300.100.1.25";
    const EMAIL: &str = "1.2.840.113549.1.9.1";
    const CN: &str = "2.5.4.3";
    let rdn = |oid: &str, value: Vec<u8>| der::set_of(&[&der::seq(&[&der::oid(oid), &value])]);
    let same = |a: &[&[u8]], b: &[&[u8]]| Name { attrs: Vec::new(), raw: der::seq(a) }.same_as(&der::seq(b).into());
    let dc = |v: &str| rdn(DC, der::ia5(v));
    let cn = |v: &str| rdn(CN, der::utf8(v));

    assert!(same(&[&dc("EXAMPLE"), &dc("COM")], &[&dc("example"), &dc("com")]), "domain components in another case");
    assert!(!same(&[&dc("example")], &[&dc("example.org")]), "another domain component");
    let email = |v: &str| rdn(EMAIL, der::ia5(v));
    assert!(!same(&[&email("A@EXAMPLE.COM")], &[&email("a@example.com")]), "another IA5String value in another case");
    assert!(same(&[&cn("ΟΣ")], &[&cn("οσ")]), "a word-final capital sigma");
    assert!(same(&[&cn("ος")], &[&cn("οσ")]), "a final sigma");
    assert!(!same(&[&cn("ος")], &[&cn("οτ")]), "another letter");
}

/// Text compares after case folding, not lowercasing: "ß" is "ss" and "ſ" is "s". The dotless
/// "ı" is not "i", which folding keeps apart.
#[test]
fn names_compare_after_case_folding() {
    let name = |cn: &str| der::seq(&[&der::set_of(&[&der::seq(&[&der::oid("2.5.4.3"), &der::utf8(cn)])])]);
    let same = |a: &str, b: &str| Name { attrs: Vec::new(), raw: name(a) }.same_as(&name(b).into());
    assert!(same("Straße Root", "STRASSE ROOT"), "ß folds to ss");
    assert!(same("ſign", "SIGN"), "a long s folds to s");
    assert!(same("ﬁnance", "FINANCE"), "a ligature folds to its letters");
    assert!(!same("Kırıkkale", "KIRIKKALE") && !same("Kırıkkale", "Kirikkale"), "the dotless ı is not i");
}
