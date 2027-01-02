//! Signed index records: the pin record (`index-pin.json`) the index repository publishes for each
//! change, the root-signed key list (`index-keys.json`) that replaces its CI signers, the detached
//! signature envelope of both, and the rules that decide which record is current.
//!
//! A record is an [`IndexPin`](crate::IndexPin) with a serial (`issued`, Unix seconds at signing)
//! and the index format a reader needs. Its signature envelope (`<file>.sig`) is JSON:
//!
//! ```json
//! { "format": 1, "signatures": [ { "alg": "slh-dsa-sha2-128s", "key": "<key id>", "sig": "<base64>" } ] }
//! ```
//!
//! Each `sig` is a raw FIPS 205 signature (pure mode, empty context) over the exact bytes of the
//! signed file; `key` is the hex sha256 of the public key's DER SubjectPublicKeyInfo. A [`Signer`]
//! is a set of keys, and a file is signed by it when every one of its keys has a valid signature.
//! Which keys a signer needs comes from the [`Trust`] (compiled in) or the accepted [`KeyList`],
//! never from the envelope: a signature taken out of an envelope can't lower what is required,
//! and a signature by an algorithm or key this build doesn't know is ignored.
//!
//! Rollback: a new record must have a higher `issued` than the floor ([`SignedIndex::floor`]):
//! the bundled record's, the key list's `pin_floor` and the accepted record's. It may be at most
//! [`MAX_AHEAD`] ahead of the clock.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use pkcs8::{DecodePublicKey, EncodePublicKey};
use serde::Deserialize;
use slh_dsa::{Sha2_128s, Signature, VerifyingKey, signature::Verifier as _};

use crate::verify::sha256_hex;

/// The signed record's file name; its signature envelope adds [`SIGNATURE_SUFFIX`].
pub const PIN_RECORD: &str = "index-pin.json";
/// The root-signed key list's file name; its signature envelope adds [`SIGNATURE_SUFFIX`].
pub const KEY_LIST: &str = "index-keys.json";
/// What a signed file's name gets for its signature envelope.
pub const SIGNATURE_SUFFIX: &str = ".sig";
/// The largest record read.
pub const MAX_RECORD_BYTES: usize = 4 << 10;
/// The largest key list read.
pub const MAX_KEY_LIST_BYTES: usize = 64 << 10;
/// The largest signature envelope read.
pub const MAX_ENVELOPE_BYTES: usize = 64 << 10;
/// The newest index format minor version this build reads, with [`MAJOR_VERSION`](crate::MAJOR_VERSION).
pub const READER_MINOR: u32 = 3;
/// How far a record's `issued` may be ahead of the local clock, in seconds (1 day).
pub const MAX_AHEAD: u64 = 24 * 3600;

/// The compiled-in CI key: it signs the routine records.
const CI_KEY_PEM: &str = include_str!("../assets/font-index-ci-slh-dsa-sha2-128s.pub.pem");
/// The compiled-in root key, held offline by the maintainers: it signs key lists, and records in
/// an emergency.
const ROOT_KEY_PEM: &str = include_str!("../assets/font-index-root-slh-dsa-sha2-128s.pub.pem");

/// Why a signed file was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SignedError {
    /// The file or its signature is larger than its limit.
    #[error("the {what} is larger than {max} bytes")]
    TooLarge {
        /// Which file.
        what: &'static str,
        /// The limit.
        max: usize,
    },
    /// The signature envelope can't be read.
    #[error("the signature can't be read: {0}")]
    Envelope(String),
    /// No trusted signer has a valid signature over the file.
    #[error("the signature check failed: no trusted key signed it")]
    NotSigned,
    /// Signed, but not a record or key list this build reads.
    #[error("the signed file can't be read: {0}")]
    Unreadable(String),
    /// A public key can't be used.
    #[error("the public key can't be used: {0}")]
    Key(String),
    /// The record is for another repository.
    #[error("the record is for {0}, not the font index this build follows")]
    Repo(String),
    /// The record needs a newer reader of the index format.
    #[error("a newer font list needs an app update (it needs format {0})")]
    NewerReader(String),
    /// The record is from further ahead than the clock allows.
    #[error("the record is dated ahead of this computer's clock ({issued})")]
    Future {
        /// Its `issued`.
        issued: u64,
    },
    /// The record is not newer than the current one.
    #[error("the record ({issued}) is older than the current one ({floor}), so it was refused as a rollback")]
    Rollback {
        /// Its `issued`.
        issued: u64,
        /// The floor it had to pass.
        floor: u64,
    },
    /// The key list is not newer than the accepted one.
    #[error("the key list ({serial}) is not newer than the current one ({saved})")]
    KeyListRollback {
        /// Its `serial`.
        serial: u64,
        /// The accepted list's `serial`.
        saved: u64,
    },
}

/// A signature algorithm this build verifies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Algorithm {
    /// SLH-DSA-SHA2-128s (FIPS 205).
    SlhDsaSha2_128s,
}

impl Algorithm {
    /// The name in envelopes and key lists.
    pub fn name(self) -> &'static str {
        match self {
            Self::SlhDsaSha2_128s => "slh-dsa-sha2-128s",
        }
    }

    /// The algorithm named `name`, when this build knows it.
    pub fn from_name(name: &str) -> Option<Self> {
        (name == "slh-dsa-sha2-128s").then_some(Self::SlhDsaSha2_128s)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyMaterial {
    SlhDsaSha2_128s(VerifyingKey<Sha2_128s>),
}

/// A public key and its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    key: KeyMaterial,
    id: String,
}

impl PublicKey {
    /// A key from its SubjectPublicKeyInfo PEM (`-----BEGIN PUBLIC KEY-----`, as `openssl pkey
    /// -pubout` writes it).
    pub fn from_pem(pem: &str) -> Result<Self, SignedError> {
        let key = VerifyingKey::<Sha2_128s>::from_public_key_pem(pem.trim()).map_err(|e| SignedError::Key(e.to_string()))?;
        Self::from_material(KeyMaterial::SlhDsaSha2_128s(key))
    }

    /// A key from its raw bytes (FIPS 205 `PK.seed || PK.root`).
    pub fn from_raw(alg: Algorithm, bytes: &[u8]) -> Result<Self, SignedError> {
        match alg {
            Algorithm::SlhDsaSha2_128s => {
                let key = VerifyingKey::<Sha2_128s>::try_from(bytes).map_err(|_| SignedError::Key(format!("not a {} key", alg.name())))?;
                Self::from_material(KeyMaterial::SlhDsaSha2_128s(key))
            }
        }
    }

    fn from_material(key: KeyMaterial) -> Result<Self, SignedError> {
        let der = match &key {
            KeyMaterial::SlhDsaSha2_128s(k) => k.to_public_key_der(),
        }
        .map_err(|e| SignedError::Key(e.to_string()))?;
        Ok(Self { id: sha256_hex(der.as_bytes()), key })
    }

    /// Its algorithm.
    pub fn algorithm(&self) -> Algorithm {
        match self.key {
            KeyMaterial::SlhDsaSha2_128s(_) => Algorithm::SlhDsaSha2_128s,
        }
    }

    /// Its id in envelopes: the hex sha256 of its DER SubjectPublicKeyInfo.
    pub fn id(&self) -> &str {
        &self.id
    }

    fn verifies(&self, message: &[u8], signature: &[u8]) -> bool {
        match &self.key {
            KeyMaterial::SlhDsaSha2_128s(key) => {
                Signature::<Sha2_128s>::try_from(signature).is_ok_and(|signature| key.verify(message, &signature).is_ok())
            }
        }
    }
}

/// A set of keys that sign together: a file is signed by the signer when every key has a valid
/// signature over it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    keys: Vec<PublicKey>,
}

impl Signer {
    /// A signer of `keys`. With no keys it signs nothing.
    pub fn new(keys: Vec<PublicKey>) -> Self {
        Self { keys }
    }

    /// Its keys.
    pub fn keys(&self) -> &[PublicKey] {
        &self.keys
    }

    fn signed(&self, message: &[u8], envelope: &Envelope) -> bool {
        !self.keys.is_empty()
            && self.keys.iter().all(|key| {
                envelope
                    .signatures
                    .iter()
                    .filter(|s| s.alg == key.algorithm().name() && s.key.eq_ignore_ascii_case(key.id()))
                    .any(|s| STANDARD.decode(s.sig.trim()).is_ok_and(|sig| key.verifies(message, &sig)))
            })
    }
}

#[derive(Deserialize)]
struct Envelope {
    format: u32,
    signatures: Vec<EnvelopeSignature>,
}

#[derive(Deserialize)]
struct EnvelopeSignature {
    alg: String,
    key: String,
    sig: String,
}

fn read_envelope(bytes: &[u8]) -> Result<Envelope, SignedError> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err(SignedError::TooLarge { what: "signature", max: MAX_ENVELOPE_BYTES });
    }
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|e| SignedError::Envelope(e.to_string()))?;
    if envelope.format != 1 {
        return Err(SignedError::Envelope(format!("format {} is not 1", envelope.format)));
    }
    Ok(envelope)
}

fn signed_by_any(signers: &[&Signer], message: &[u8], signature: &[u8]) -> Result<(), SignedError> {
    let envelope = read_envelope(signature)?;
    if signers.iter().any(|signer| signer.signed(message, &envelope)) { Ok(()) } else { Err(SignedError::NotSigned) }
}

/// A verified pin record.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SignedRecord {
    /// The index repository (`owner/name`).
    pub repo: String,
    /// The repository's commit, 40 lowercase hex digits.
    pub commit: String,
    /// The sha256 of `sources.json` at that commit, lowercase hex.
    pub sources_sha256: String,
    /// When it was signed, in Unix seconds: the record's serial.
    pub issued: u64,
    /// The index format a reader needs, `"MAJOR.MINOR"`.
    pub reader: String,
}

#[derive(Deserialize)]
struct RawRecord {
    format: u32,
    repo: String,
    commit: String,
    sources_sha256: String,
    issued: u64,
    reader: String,
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `"MAJOR.MINOR"`, decimal digits only.
fn parse_reader(reader: &str) -> Option<(u32, u32)> {
    let (major, minor) = reader.split_once('.')?;
    let number = |s: &str| if !s.is_empty() && s.len() <= 9 && s.bytes().all(|b| b.is_ascii_digit()) { s.parse().ok() } else { None };
    Some((number(major)?, number(minor)?))
}

/// A verified key list: the CI signers that replace the compiled-in ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyList {
    /// Its serial: a list replaces the accepted one only with a higher serial.
    pub serial: u64,
    /// The rollback floor it sets: a new record needs a higher `issued`.
    pub pin_floor: u64,
    ci_signers: Vec<Signer>,
}

impl KeyList {
    /// The CI signers it lists. A signer's keys by algorithms this build doesn't know are left
    /// out; a signer left with no keys is dropped.
    pub fn ci_signers(&self) -> &[Signer] {
        &self.ci_signers
    }
}

#[derive(Deserialize)]
struct RawKeyList {
    format: u32,
    serial: u64,
    pin_floor: u64,
    ci_signers: Vec<Vec<RawKey>>,
}

#[derive(Deserialize)]
struct RawKey {
    alg: String,
    key: String,
}

/// The keys this build trusts and the floor it starts from.
#[derive(Clone, Debug)]
pub struct Trust {
    repo: String,
    ci: Vec<Signer>,
    root: Vec<Signer>,
    floor: u64,
}

impl Trust {
    /// `repo`'s records, signed by one of `ci` or one of `root`; key lists signed by one of `root`.
    pub fn new(repo: impl Into<String>, ci: Vec<Signer>, root: Vec<Signer>) -> Self {
        Self { repo: repo.into(), ci, root, floor: 0 }
    }

    /// The keys compiled into this build, for storytold/craft-font-index.
    pub fn compiled() -> Self {
        let signer = |pem: &str| PublicKey::from_pem(pem).map(|key| Signer::new(vec![key])).into_iter().collect();
        Self::new(crate::PINNED_INDEX.repo, signer(CI_KEY_PEM), signer(ROOT_KEY_PEM))
    }

    /// With the bundled record's `issued` as the lowest floor.
    pub fn with_floor(mut self, issued: u64) -> Self {
        self.floor = issued;
        self
    }

    /// The repository whose records it accepts.
    pub fn repo(&self) -> &str {
        &self.repo
    }

    /// The CI signers compiled in.
    pub fn ci_signers(&self) -> &[Signer] {
        &self.ci
    }

    /// The root signers.
    pub fn root_signers(&self) -> &[Signer] {
        &self.root
    }

    /// The bundled record's `issued`.
    pub fn floor(&self) -> u64 {
        self.floor
    }

    /// Checks `bytes` against its signature envelope `signature` with the root signers, then reads
    /// it as a key list. Whether it is newer than the accepted one is [`SignedIndex`]'s to decide.
    pub fn verify_key_list(&self, bytes: &[u8], signature: &[u8]) -> Result<KeyList, SignedError> {
        if bytes.len() > MAX_KEY_LIST_BYTES {
            return Err(SignedError::TooLarge { what: "key list", max: MAX_KEY_LIST_BYTES });
        }
        signed_by_any(&self.root.iter().collect::<Vec<_>>(), bytes, signature)?;
        let raw: RawKeyList = serde_json::from_slice(bytes).map_err(|e| SignedError::Unreadable(e.to_string()))?;
        if raw.format != 1 {
            return Err(SignedError::Unreadable(format!("key list format {} is not 1", raw.format)));
        }
        let mut ci_signers = Vec::new();
        for raw_signer in raw.ci_signers {
            let mut keys = Vec::new();
            for raw_key in raw_signer {
                let Some(alg) = Algorithm::from_name(&raw_key.alg) else { continue };
                let bytes = STANDARD.decode(raw_key.key.trim()).map_err(|_| SignedError::Key("not base64".into()))?;
                keys.push(PublicKey::from_raw(alg, &bytes)?);
            }
            if !keys.is_empty() {
                ci_signers.push(Signer::new(keys));
            }
        }
        Ok(KeyList { serial: raw.serial, pin_floor: raw.pin_floor, ci_signers })
    }

    /// Checks `bytes` against its signature envelope `signature`, then reads it as a record and
    /// checks its repository, format and date against `now` (Unix seconds).
    ///
    /// The signers are the root signers and the CI signers: `keys`' when a key list was accepted,
    /// else the compiled-in ones. Whether it is newer than the current one is [`SignedIndex`]'s to
    /// decide.
    pub fn verify_record(&self, bytes: &[u8], signature: &[u8], keys: Option<&KeyList>, now: u64) -> Result<SignedRecord, SignedError> {
        let record = self.verify_record_signature(bytes, signature, keys)?;
        if record.issued > now.saturating_add(MAX_AHEAD) {
            return Err(SignedError::Future { issued: record.issued });
        }
        Ok(record)
    }

    fn verify_record_signature(&self, bytes: &[u8], signature: &[u8], keys: Option<&KeyList>) -> Result<SignedRecord, SignedError> {
        if bytes.len() > MAX_RECORD_BYTES {
            return Err(SignedError::TooLarge { what: "record", max: MAX_RECORD_BYTES });
        }
        let ci = keys.map_or(&self.ci[..], |k| &k.ci_signers[..]);
        signed_by_any(&ci.iter().chain(&self.root).collect::<Vec<_>>(), bytes, signature)?;
        let raw: RawRecord = serde_json::from_slice(bytes).map_err(|e| SignedError::Unreadable(e.to_string()))?;
        if raw.format != 1 {
            return Err(SignedError::Unreadable(format!("record format {} is not 1", raw.format)));
        }
        if raw.repo != self.repo {
            return Err(SignedError::Repo(raw.repo.chars().take(100).collect()));
        }
        if !is_lower_hex(&raw.commit, 40) || !is_lower_hex(&raw.sources_sha256, 64) {
            return Err(SignedError::Unreadable("the commit or sha256 is not lowercase hex".into()));
        }
        match parse_reader(&raw.reader) {
            Some((major, minor)) if major == crate::MAJOR_VERSION && minor <= READER_MINOR => {}
            Some(_) => return Err(SignedError::NewerReader(raw.reader.chars().take(20).collect())),
            None => return Err(SignedError::Unreadable("the reader format is not MAJOR.MINOR".into())),
        }
        Ok(SignedRecord { repo: raw.repo, commit: raw.commit, sources_sha256: raw.sources_sha256, issued: raw.issued, reader: raw.reader })
    }
}

/// A verified file with the exact bytes it was verified from, so it can be saved and checked
/// again.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Verified<T> {
    /// What was read from it.
    pub value: T,
    /// The file's bytes.
    pub bytes: Vec<u8>,
    /// Its signature envelope's bytes.
    pub signature: Vec<u8>,
}

/// Whether a signed file replaced the accepted one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Accepted {
    /// It is newer, and is the accepted one now.
    Newer,
    /// It is the accepted one already.
    Unchanged,
}

/// The accepted key list and record: what the store's `indexes/` folder holds, each verified.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignedIndex {
    keys: Option<Verified<KeyList>>,
    record: Option<Verified<SignedRecord>>,
}

impl SignedIndex {
    /// The saved key list and record (bytes and signature envelope each), verified again with
    /// `trust`, with the reason for each one dropped.
    ///
    /// The record is checked against the clock only when it is accepted, so a saved record keeps
    /// the floor when the clock is set back; a key list resets it.
    pub fn load(trust: &Trust, keys: Option<(Vec<u8>, Vec<u8>)>, record: Option<(Vec<u8>, Vec<u8>)>) -> (Self, Vec<SignedError>) {
        let mut problems = Vec::new();
        let keys = keys.and_then(|(bytes, signature)| match trust.verify_key_list(&bytes, &signature) {
            Ok(value) => Some(Verified { value, bytes, signature }),
            Err(e) => {
                problems.push(e);
                None
            }
        });
        let mut index = Self { keys, record: None };
        if let Some((bytes, signature)) = record {
            match index.recheck_record(trust, bytes, signature) {
                Ok(record) => index.record = Some(record),
                Err(e) => problems.push(e),
            }
        }
        (index, problems)
    }

    /// The accepted record, when it is newer than the bundled one.
    pub fn record(&self) -> Option<&Verified<SignedRecord>> {
        self.record.as_ref()
    }

    /// The accepted key list.
    pub fn key_list(&self) -> Option<&Verified<KeyList>> {
        self.keys.as_ref()
    }

    /// The `issued` a new record has to be above: the highest of the bundled record's, the key
    /// list's `pin_floor` and the accepted record's.
    pub fn floor(&self, trust: &Trust) -> u64 {
        self.key_floor(trust).max(self.record.as_ref().map_or(0, |r| r.value.issued))
    }

    fn key_floor(&self, trust: &Trust) -> u64 {
        trust.floor.max(self.keys.as_ref().map_or(0, |k| k.value.pin_floor))
    }

    /// A saved record: signed by a key trusted now, and not below the floor without it.
    fn recheck_record(&self, trust: &Trust, bytes: Vec<u8>, signature: Vec<u8>) -> Result<Verified<SignedRecord>, SignedError> {
        let value = trust.verify_record_signature(&bytes, &signature, self.keys.as_ref().map(|k| &k.value))?;
        let floor = self.key_floor(trust);
        if value.issued < floor {
            return Err(SignedError::Rollback { issued: value.issued, floor });
        }
        Ok(Verified { value, bytes, signature })
    }

    /// Makes `bytes` the accepted key list when the root signed it and its serial is higher than
    /// the accepted one's. The accepted record stays only if a key the list trusts signed it and
    /// it is not below the list's `pin_floor`; its reason is returned when it was dropped.
    pub fn accept_key_list(&mut self, trust: &Trust, bytes: &[u8], signature: &[u8]) -> Result<(Accepted, Option<SignedError>), SignedError> {
        let value = trust.verify_key_list(bytes, signature)?;
        if let Some(saved) = &self.keys {
            if saved.bytes == bytes {
                return Ok((Accepted::Unchanged, None));
            }
            if value.serial <= saved.value.serial {
                return Err(SignedError::KeyListRollback { serial: value.serial, saved: saved.value.serial });
            }
        }
        self.keys = Some(Verified { value, bytes: bytes.to_vec(), signature: signature.to_vec() });
        let mut dropped = None;
        if let Some(record) = self.record.take() {
            match self.recheck_record(trust, record.bytes, record.signature) {
                Ok(record) => self.record = Some(record),
                Err(e) => dropped = Some(e),
            }
        }
        Ok((Accepted::Newer, dropped))
    }

    /// Makes `bytes` the accepted record when a trusted signer signed it, it is for the trusted
    /// repository in a format this build reads, it is above [`SignedIndex::floor`] and at most
    /// [`MAX_AHEAD`] ahead of `now` (Unix seconds). A record as old as the one in use (the
    /// bundled record, fetched again) changes nothing; one exactly at a key list's `pin_floor`
    /// is accepted.
    pub fn accept_record(&mut self, trust: &Trust, bytes: &[u8], signature: &[u8], now: u64) -> Result<Accepted, SignedError> {
        let value = trust.verify_record(bytes, signature, self.keys.as_ref().map(|k| &k.value), now)?;
        // The accepted record again has an `issued` at the floor, or below a floor raised since.
        let floor = self.floor(trust);
        if value.issued < floor {
            return Err(SignedError::Rollback { issued: value.issued, floor });
        }
        // Only the accepted or the bundled record's own `issued` is the record in use: a record
        // at the key list's `pin_floor` is the lowest one the list allows, so it is adopted.
        let in_use = trust.floor.max(self.record.as_ref().map_or(0, |r| r.value.issued));
        if value.issued == in_use {
            return Ok(Accepted::Unchanged);
        }
        self.record = Some(Verified { value, bytes: bytes.to_vec(), signature: signature.to_vec() });
        Ok(Accepted::Newer)
    }
}
