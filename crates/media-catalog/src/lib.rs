#![doc = include_str!("../README.md")]
#![cfg(any(unix, windows))]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod files;
mod scan;
mod writer;
pub use writer::{ManagedWave, PendingWave, PublishedWave};

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};

pub use craft_audio::BwfUmid;
pub use scan::{ScanMode, ScanReport};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    MxfFilePackage([u8; 32]),
    BroadcastWave(BwfUmid),
}

impl Identity {
    // Distinct lengths keep the two wire formats in separate lookup namespaces.
    fn key(self) -> Vec<u8> {
        match self {
            Self::MxfFilePackage(uid) => uid.to_vec(),
            Self::BroadcastWave(uid) => [uid.identifier, uid.source_pack].concat(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum MediaKind {
    Audio,
    Picture,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct MediaInfo {
    pub kind: MediaKind,
    pub codec: String,
    pub mxf_track_id: Option<u32>,
    pub material_package_umid: Option<[u8; 32]>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("catalog database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("{path}: {source}")]
    File { path: PathBuf, source: io::Error },
    #[error("invalid catalog data: {0}")]
    Data(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
    #[error("catalog scan cancelled")]
    Cancelled,
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, PartialEq, Eq)]
pub enum Availability {
    /// The current file matched the full indexed digest.
    Verified,
    /// The designated folder is currently absent. Evidence is from its last scan.
    Offline,
    /// The path disappeared or its bytes changed. Refresh before using it.
    Stale,
    /// Verification failed, for example because the file is unreadable.
    Unavailable(String),
}

#[derive(Debug)]
pub struct Candidate {
    pub root: PathBuf,
    pub path: PathBuf,
    pub media: MediaInfo,
    pub blake3: [u8; 32],
    pub availability: Availability,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    Missing,
    Offline,
    /// One available copy has been verified.
    Unique,
    /// Two or more available copies have the same full-file digest.
    IdenticalCopies,
    /// Inventory contains different contents under this identity.
    Conflict,
    /// One or more observations need a refresh or another verification attempt.
    Unverified,
}

#[derive(Debug)]
pub struct Lookup {
    pub outcome: Match,
    pub candidates: Vec<Candidate>,
}

pub struct Catalog {
    db: Connection,
    path: PathBuf,
}

impl Catalog {
    /// Open or create a local index. Reject unrelated databases and unknown schemas.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let db = Connection::open(path)?;
        Self::initialize(db, at(path, fs::canonicalize(path))?)
    }

    /// Temporary index for hosts that do not use a machine profile.
    pub fn in_memory() -> Result<Self> {
        Self::initialize(Connection::open_in_memory()?, PathBuf::new())
    }

    fn initialize(mut db: Connection, path: PathBuf) -> Result<Self> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id: u32 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        let version: u32 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match (id, version) {
            (0, 0) if !tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| r.get::<_, bool>(0))? => {
                tx.execute_batch(include_str!("schema.sql"))?;
            }
            (0x43524d43, 1) => {}
            _ => return Err(Error::Invalid("unrecognized media catalog schema".into())),
        }
        tx.commit()?;
        Ok(Self { db, path })
    }

    /// Read one file's embedded identifier and media metadata without scanning its directory.
    pub fn identify(path: &Path) -> Result<Option<(Identity, MediaInfo)>> {
        if !at(path, fs::symlink_metadata(path))?.is_file() {
            return Err(Error::Invalid("expected a regular file".into()));
        }
        let file = at(path, files::open_media(path))?;
        match at(path, files::probe(&file))? {
            files::Probe::Media(id, info) => Ok(Some((id, info))),
            files::Probe::Ignored => Ok(None),
            files::Probe::Invalid(reason) => Err(Error::Invalid(reason)),
        }
    }

    /// Last scanned identities and metadata for a catalog browser. Verify a selected identity with lookup.
    pub fn inventory(&self) -> Result<Vec<(Identity, PathBuf, MediaInfo)>> {
        let mut stmt = self.db.prepare("SELECT identity, root, path, media FROM files WHERE identity IS NOT NULL ORDER BY root,path")?;
        let mut rows = stmt.query([])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let key: Vec<u8> = row.get(0)?;
            let bad = || Error::Invalid("invalid catalog identity".into());
            let id = match key.len() {
                32 => Identity::MxfFilePackage(key.as_slice().try_into().map_err(|_| bad())?),
                64 => Identity::BroadcastWave(BwfUmid {
                    identifier: key[..32].try_into().map_err(|_| bad())?,
                    source_pack: key[32..].try_into().map_err(|_| bad())?,
                }),
                _ => return Err(bad()),
            };
            let root = files::decode_path(row.get(1)?)?;
            let path = files::decode_path(row.get(2)?)?;
            if !root.is_absolute() || !files::safe_relative(&path) {
                return Err(Error::Invalid("invalid catalog location".into()));
            }
            result.push((id, root.join(path), serde_json::from_str(&row.get::<_, String>(3)?)?));
        }
        Ok(result)
    }

    /// Verify the current contents of each indexed path before returning a usable copy.
    /// An absent root retains its last-known evidence. The host chooses among identical copies.
    pub fn lookup(&self, identity: Identity) -> Result<Lookup> {
        // Include both raw encodings even on an exact hit. Different recordings
        // under the same legacy identity must reach the normal conflict checks.
        let alternate = match identity {
            Identity::MxfFilePackage(uid) => craft_media::mxf::Umid(uid).legacy_alternate().map(|id| id.0),
            Identity::BroadcastWave(_) => None,
        };
        // Release the database read lock before hashing media on a potentially slow drive.
        let entries = self
            .db
            .prepare_cached(
                "SELECT root, path, media, digest, mount FROM files LEFT JOIN mounts USING(root) WHERE identity IN (?1, ?2) ORDER BY root, path",
            )?
            .query_map((identity.key(), alternate), |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, [u8; 32]>(3)?,
                    r.get::<_, Option<Vec<u8>>>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut candidates = Vec::with_capacity(entries.len());
        for (root, relative, media, digest, mount) in entries {
            let root = files::decode_path(root)?;
            let relative = files::decode_path(relative)?;
            if !root.is_absolute() || !files::safe_relative(&relative) {
                return Err(Error::Invalid("invalid catalog location".into()));
            }
            let path = root.join(&relative);
            let mount = mount.map(files::decode_path).transpose()?;
            let availability = verify(&root, &relative, &digest, mount.as_deref());
            candidates.push(Candidate { root, path, media: serde_json::from_str(&media)?, blake3: digest, availability });
        }
        Ok(Lookup { outcome: classify(&candidates), candidates })
    }
}

fn classify(candidates: &[Candidate]) -> Match {
    let Some(first) = candidates.first() else { return Match::Missing };
    if candidates.iter().any(|c| c.blake3 != first.blake3) {
        return Match::Conflict;
    }
    if candidates.iter().any(|c| matches!(c.availability, Availability::Stale | Availability::Unavailable(_))) {
        return Match::Unverified;
    }
    match candidates.iter().filter(|c| c.availability == Availability::Verified).count() {
        0 => Match::Offline,
        1 => Match::Unique,
        _ => Match::IdenticalCopies,
    }
}

fn verify(root: &Path, relative: &Path, expected: &[u8; 32], mount: Option<&Path>) -> Availability {
    match verify_file(root, relative, expected, mount) {
        Ok(status) => status,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Availability::Stale,
        Err(e) => Availability::Unavailable(e.to_string()),
    }
}

fn verify_file(root: &Path, relative: &Path, expected: &[u8; 32], mount: Option<&Path>) -> io::Result<Availability> {
    if let Some(mount) = mount
        && !files::mount_present(mount)?
    {
        return Ok(Availability::Offline);
    }
    let mut path = root.to_owned();
    match fs::symlink_metadata(root) {
        Err(e) if files::absent_root(&e) => return Ok(Availability::Offline),
        Ok(m) if !m.is_dir() => return Ok(Availability::Stale),
        Err(e) => return Err(e),
        _ => {}
    }
    for component in relative {
        path.push(component);
        if fs::symlink_metadata(&path)?.is_symlink() {
            return Ok(Availability::Stale);
        }
    }
    if !fs::symlink_metadata(&path)?.is_file() {
        return Ok(Availability::Stale);
    }
    let mut file = files::open_media(&path)?;
    let before = files::stamp(&file.metadata()?)?;
    let digest = files::digest(&mut file, || false)?;
    let same = &digest == expected && before == files::stamp(&fs::symlink_metadata(&path)?)?;
    Ok(if same { Availability::Verified } else { Availability::Stale })
}

fn at<T>(path: &Path, result: io::Result<T>) -> Result<T> {
    result.map_err(|source| Error::File { path: path.to_owned(), source })
}
