//! The signed key list and record saved in `indexes/`. The store folder is shared, so one app's
//! update serves every app: a saved file is only ever replaced by a newer one, under the store
//! lock, and verified again on every read.
//!
//! Each file is saved with its signature envelope in one file (`index-pin.json.saved`,
//! `index-keys.json.saved`), written atomically, so a crash leaves the old pair or the new one:
//!
//! ```json
//! { "file": "<the signed file's exact text>", "signature": "<its envelope's exact text>" }
//! ```

use std::io::ErrorKind;

use serde::{Deserialize, Serialize};

use super::{Error, FontStore, INDEX_CACHE, io};
use crate::signed::{Accepted, KEY_LIST, MAX_ENVELOPE_BYTES, MAX_KEY_LIST_BYTES, MAX_RECORD_BYTES, PIN_RECORD, SignedError, SignedIndex, Trust};

const SAVED_SUFFIX: &str = ".saved";

#[derive(Serialize, Deserialize)]
struct SavedPair {
    file: String,
    signature: String,
}

/// The pair saved for `name`: `None` when there is none, an error when one is there but can't be
/// read.
type ReadPair = Option<Result<(Vec<u8>, Vec<u8>), SignedError>>;

impl FontStore {
    /// The key list and record saved in `indexes/`, verified again with `trust`, with the
    /// reason for each saved file that was dropped. Nothing is written.
    pub fn signed_index(&self, trust: &Trust) -> (SignedIndex, Vec<SignedError>) {
        let (index, problems, _) = self.load_signed(trust);
        (index, problems)
    }

    /// [`FontStore::signed_index`], and why the saved record in particular was dropped.
    fn load_signed(&self, trust: &Trust) -> (SignedIndex, Vec<SignedError>, Option<SignedError>) {
        let mut problems = Vec::new();
        let mut take = |pair: ReadPair| match pair? {
            Ok(pair) => Some(pair),
            Err(e) => {
                problems.push(e);
                None
            }
        };
        let keys = take(self.read_signed(KEY_LIST, MAX_KEY_LIST_BYTES));
        let record = self.read_signed(PIN_RECORD, MAX_RECORD_BYTES);
        let mut record_error = match &record {
            Some(Err(e)) => Some(e.clone()),
            _ => None,
        };
        let record = take(record);
        let had_record = record.is_some();
        let (index, dropped) = SignedIndex::load(trust, keys, record);
        // The record's reason, if it was dropped, comes after the key list's.
        if had_record && index.record().is_none() {
            record_error = dropped.last().cloned();
        }
        problems.extend(dropped);
        (index, problems, record_error)
    }

    /// Saves `bytes` and its signature envelope `signature` as the key list when the root signed
    /// it and it is newer than the saved one (see [`SignedIndex::accept_key_list`]). A saved
    /// record the key list in force no longer trusts is removed, also when this list was saved
    /// before. A record that was dropped for another reason (a newer format, an unreadable file)
    /// stays: the key list didn't retire it.
    pub fn save_key_list(&self, trust: &Trust, bytes: &[u8], signature: &[u8]) -> Result<Accepted, Error> {
        let _lock = self.lock()?;
        let (mut index, _, record_error) = self.load_signed(trust);
        let (accepted, dropped) = index.accept_key_list(trust, bytes, signature)?;
        if accepted == Accepted::Newer {
            self.write_signed(KEY_LIST, bytes, signature)?;
        }
        let retired = dropped.or(record_error).is_some_and(|e| matches!(e, SignedError::NotSigned | SignedError::Rollback { .. }));
        if retired {
            self.remove_signed(PIN_RECORD)?;
        }
        Ok(accepted)
    }

    /// Saves `bytes` and its signature envelope `signature` as the record when it passes
    /// [`SignedIndex::accept_record`] at `now` (Unix seconds).
    pub fn save_record(&self, trust: &Trust, bytes: &[u8], signature: &[u8], now: u64) -> Result<Accepted, Error> {
        let _lock = self.lock()?;
        let (mut index, _) = self.signed_index(trust);
        let accepted = index.accept_record(trust, bytes, signature, now)?;
        if accepted == Accepted::Newer {
            self.write_signed(PIN_RECORD, bytes, signature)?;
        }
        Ok(accepted)
    }

    fn saved_path(&self, name: &str) -> std::path::PathBuf {
        self.dir.join(INDEX_CACHE).join(format!("{name}{SAVED_SUFFIX}"))
    }

    fn read_signed(&self, name: &str, max: usize) -> ReadPair {
        let path = self.saved_path(name);
        // JSON escaping at most doubles the text of a verified file (`"` and `\`).
        let limit = 2 * (max + MAX_ENVELOPE_BYTES) + 1024;
        let unreadable = |e: std::io::Error| SignedError::Unreadable(format!("{}: {e}", path.display()));
        let read = || -> Result<(Vec<u8>, Vec<u8>), SignedError> {
            if std::fs::metadata(&path).map_err(unreadable)?.len() > limit as u64 {
                return Err(SignedError::TooLarge { what: "saved signed file", max: limit });
            }
            let bytes = std::fs::read(&path).map_err(unreadable)?;
            let pair: SavedPair = serde_json::from_slice(&bytes).map_err(|e| SignedError::Unreadable(format!("{}: {e}", path.display())))?;
            Ok((pair.file.into_bytes(), pair.signature.into_bytes()))
        };
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            _ => Some(read()),
        }
    }

    fn write_signed(&self, name: &str, bytes: &[u8], signature: &[u8]) -> Result<(), Error> {
        let text = |b: &[u8]| String::from_utf8(b.to_vec()).map_err(|_| SignedError::Unreadable("not UTF-8".into()));
        let pair = SavedPair { file: text(bytes)?, signature: text(signature)? };
        let json = serde_json::to_vec(&pair).map_err(|e| io(format!("saving {name}"))(std::io::Error::other(e)))?;
        std::fs::create_dir_all(self.dir.join(INDEX_CACHE)).map_err(io("creating the index folder"))?;
        self.write_file(&format!("{INDEX_CACHE}/{name}{SAVED_SUFFIX}"), &json)
    }

    fn remove_signed(&self, name: &str) -> Result<(), Error> {
        let path = self.saved_path(name);
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(io(format!("removing {}", path.display()))(e)),
            _ => Ok(()),
        }
    }
}
