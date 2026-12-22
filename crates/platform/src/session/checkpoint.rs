//! A standalone editing-session checkpoint. The app owns both payload formats, including
//! the document state, history order, cursor and migrations. Reading never changes the file.

use std::io::{self, Read};
#[cfg(not(target_arch = "wasm32"))]
use std::{io::Write, path::Path};

const MAGIC: &[u8; 7] = b"CRFTSSN";
const VERSION: u8 = 1;
const SNAPSHOT: &[u8] = b"craft-session-snapshot-v1";
const HISTORY: &[u8] = b"craft-session-history-v1";

/// Opaque bytes and the app's version for those bytes.
#[derive(PartialEq, Eq)]
pub struct Payload {
    /// Version of the application payload format.
    pub version: u32,
    /// Encoded application data.
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Payload {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Payload").field("version", &self.version).field("len", &self.bytes.len()).finish()
    }
}

/// Separate size limits for the app's snapshot and history.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Maximum number of bytes allowed in the current snapshot.
    pub snapshot_bytes: usize,
    /// Maximum number of bytes allowed in the history payload.
    pub history_bytes: usize,
}

/// A verified current snapshot and independently checked history.
///
/// A history error leaves the snapshot available for an explicit snapshot-only restore.
/// Successful integrity checks still leave app schema validation and migration to the caller.
#[derive(Debug)]
pub struct Checkpoint {
    /// Current snapshot, with the container integrity check complete.
    pub snapshot: Payload,
    /// History bytes, absence of a history payload, or the reason it could not be read.
    pub history: io::Result<Option<Payload>>,
}

/// Publish a complete checkpoint under a fresh name. Keep the original when saving a migrated
/// session by choosing a new destination. Hashes detect corruption and bind history to the
/// snapshot and app identifier. The app still validates all decoded state before applying it.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_new(path: &Path, app: &str, snapshot: &Payload, history: Option<&Payload>) -> io::Result<()> {
    use craft_atomic::{NewFilePermissions, WriteOptions};

    let app_len = app_length(app)?;
    WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private).write_new_with(path, |output| {
        output.write_all(MAGIC)?;
        output.write_all(&[VERSION, app_len])?;
        output.write_all(app.as_bytes())?;
        let snapshot_digest = write_part(output, snapshot, SNAPSHOT, app.as_bytes())?;
        output.write_all(&[u8::from(history.is_some())])?;
        if let Some(history) = history {
            write_part(output, history, HISTORY, &snapshot_digest)?;
        }
        Ok(())
    })
}

/// Read one complete checkpoint with allocation bounds. An unreadable snapshot, different app
/// identifier, or unsupported container version prevents restore.
///
/// # Example
///
/// The outer error prevents recovery. A history error still leaves a verified
/// snapshot. Ask the user before opening it as a separate recovery copy.
///
/// ```
/// use craft_platform::session::checkpoint::{Limits, read};
///
/// # fn prepare(input: &[u8]) -> std::io::Result<()> {
/// let saved = read(input, "my-editor", Limits { snapshot_bytes: 8_000_000, history_bytes: 32_000_000 })?;
/// match saved.history {
///     Ok(Some(history)) => {
///         // The app can validate the schemas and prepare a full restore.
///         let (snapshot, history) = (saved.snapshot, history);
///         # let _ = (snapshot, history);
///     }
///     Ok(None) => {
///         // Offer the snapshot as a recovery copy without history.
///         # let _ = saved.snapshot;
///     }
///     Err(reason) => {
///         // Explain the history error and offer the verified snapshot copy.
///         # let _ = (saved.snapshot, reason);
///     }
/// }
/// # Ok(())
/// # }
/// ```
pub fn read(mut input: impl Read, app: &str, limits: Limits) -> io::Result<Checkpoint> {
    let mut magic = [0; MAGIC.len()];
    input.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(invalid("not a Craft editing-session checkpoint"));
    }
    let [version, app_len] = read_array(&mut input)?;
    if version != VERSION {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "unsupported editing-session checkpoint version"));
    }
    if app_len != app_length(app)? {
        return Err(invalid("this editing-session checkpoint belongs to a different application"));
    }
    let mut stored_app = [0; u8::MAX as usize];
    let stored_app = &mut stored_app[..usize::from(app_len)];
    input.read_exact(stored_app)?;
    if &*stored_app != app.as_bytes() {
        return Err(invalid("this editing-session checkpoint belongs to a different application"));
    }
    let (snapshot, snapshot_digest) = read_part(&mut input, limits.snapshot_bytes, SNAPSHOT, app.as_bytes())?;
    let history = read_history(&mut input, limits.history_bytes, &snapshot_digest);
    Ok(Checkpoint { snapshot, history })
}

fn app_length(app: &str) -> io::Result<u8> {
    u8::try_from(app.len())
        .ok()
        .filter(|length| *length != 0)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the checkpoint application identifier must be 1 to 255 bytes"))
}

fn read_history(input: &mut impl Read, max_bytes: usize, snapshot_digest: &[u8; 32]) -> io::Result<Option<Payload>> {
    let history = match read_array(input)? {
        [0] => None,
        [1] => Some(read_part(input, max_bytes, HISTORY, snapshot_digest)?.0),
        _ => return Err(invalid("unrecognized editing-session history section")),
    };
    if input.read(&mut [0])? != 0 {
        return Err(invalid("unexpected data after the editing-session history section"));
    }
    Ok(history)
}

#[cfg(not(target_arch = "wasm32"))]
fn write_part(output: &mut impl Write, payload: &Payload, domain: &[u8], binding: &[u8]) -> io::Result<[u8; 32]> {
    let version = payload.version.to_le_bytes();
    let length = (payload.bytes.len() as u64).to_le_bytes();
    let digest = digest(domain, binding, &version, &length, &payload.bytes);
    output.write_all(&version)?;
    output.write_all(&length)?;
    output.write_all(&digest)?;
    output.write_all(&payload.bytes)?;
    Ok(digest)
}

fn read_part(input: &mut impl Read, max_bytes: usize, domain: &[u8], binding: &[u8]) -> io::Result<(Payload, [u8; 32])> {
    let version = read_array(input)?;
    let length = read_array(input)?;
    let len = usize::try_from(u64::from_le_bytes(length))
        .ok()
        .filter(|len| *len <= max_bytes)
        .ok_or_else(|| invalid("editing-session payload exceeds its size limit"))?;
    let expected = read_array(input)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(io::Error::other)?;
    bytes.resize(len, 0);
    input.read_exact(&mut bytes)?;
    if digest(domain, binding, &version, &length, &bytes) != expected {
        return Err(invalid("editing-session payload failed its integrity check"));
    }
    Ok((Payload { version: u32::from_le_bytes(version), bytes }, expected))
}

fn read_array<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn digest(domain: &[u8], binding: &[u8], version: &[u8; 4], length: &[u8; 8], bytes: &[u8]) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(domain);
    hash.update(&(binding.len() as u64).to_le_bytes());
    hash.update(binding);
    hash.update(version);
    hash.update(length);
    hash.update(bytes);
    *hash.finalize().as_bytes()
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits { snapshot_bytes: 64, history_bytes: 64 };

    #[test]
    fn saving_a_new_checkpoint_preserves_its_versioned_payloads_and_existing_file() {
        let dir = craft_testkit::TempDir::new("session-checkpoint").unwrap();
        let path = dir.path().join("session");
        let snapshot = Payload { version: 2, bytes: b"current document".to_vec() };
        let history = Payload { version: 7, bytes: b"editor-owned history".to_vec() };
        save_new(&path, "photocraft", &snapshot, Some(&history)).unwrap();
        assert_eq!(save_new(&path, "photocraft", &snapshot, None).unwrap_err().kind(), io::ErrorKind::AlreadyExists);

        let bytes = std::fs::read(path).unwrap();
        let saved = read(bytes.as_slice(), "photocraft", LIMITS).unwrap();
        assert_eq!(saved.snapshot, snapshot);
        assert_eq!(saved.history.unwrap(), Some(history));
        assert!(read(bytes.as_slice(), "soundcraft", LIMITS).is_err());
    }

    #[test]
    fn broken_or_oversized_history_keeps_the_verified_snapshot() {
        let dir = craft_testkit::TempDir::new("session-checkpoint-history").unwrap();
        let path = dir.path().join("session");
        let snapshot = Payload { version: 2, bytes: b"unsaved edits".to_vec() };
        let history = Payload { version: 1, bytes: b"earlier and later".to_vec() };
        save_new(&path, "photocraft", &snapshot, Some(&history)).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        let smaller = Limits { history_bytes: history.bytes.len() - 1, ..LIMITS };
        let saved = read(bytes.as_slice(), "photocraft", smaller).unwrap();
        assert_eq!(saved.snapshot, snapshot);
        assert!(saved.history.is_err());

        *bytes.last_mut().unwrap() ^= 1;
        let saved = read(bytes.as_slice(), "photocraft", LIMITS).unwrap();
        assert_eq!(saved.snapshot, snapshot);
        assert!(saved.history.is_err());

        let history_len = 1 + 4 + 8 + 32 + history.bytes.len();
        let snapshot_end = bytes.len() - history_len;
        bytes[snapshot_end - 1] ^= 1;
        assert!(read(bytes.as_slice(), "photocraft", LIMITS).is_err());
    }

    #[test]
    fn history_from_a_different_snapshot_cannot_be_restored() {
        let dir = craft_testkit::TempDir::new("session-checkpoint-binding").unwrap();
        let path = dir.path().join("original");
        let other_path = dir.path().join("other");
        let snapshot = Payload { version: 1, bytes: b"document A".to_vec() };
        let other = Payload { version: 1, bytes: b"document B".to_vec() };
        let history = Payload { version: 2, bytes: b"earlier and later".to_vec() };
        save_new(&path, "photocraft", &snapshot, Some(&history)).unwrap();
        save_new(&other_path, "photocraft", &other, Some(&history)).unwrap();

        let other_bytes = std::fs::read(other_path).unwrap();
        let mut bytes = std::fs::read(path).unwrap();
        let history_start = bytes.len() - (1 + 4 + 8 + 32 + history.bytes.len());
        bytes[history_start..].copy_from_slice(&other_bytes[history_start..]);
        let saved = read(bytes.as_slice(), "photocraft", LIMITS).unwrap();
        assert_eq!(saved.snapshot, snapshot);
        assert!(saved.history.is_err());
    }
}
