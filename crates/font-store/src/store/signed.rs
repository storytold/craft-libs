//! The signed key list and record saved in `indexes/`. The store folder is shared, so one app's
//! update serves every app: a saved file is only ever replaced by a newer one, under the store
//! lock, and verified again on every read.

use super::{Error, FontStore, INDEX_CACHE, io, read_limited};
use crate::signed::{
    Accepted, KEY_LIST, MAX_ENVELOPE_BYTES, MAX_KEY_LIST_BYTES, MAX_RECORD_BYTES, PIN_RECORD, SIGNATURE_SUFFIX, SignedError, SignedIndex, Trust,
};

impl FontStore {
    /// The key list and record saved in `indexes/`, verified again with `trust`, with the
    /// reason for each saved file that was dropped. Nothing is written.
    pub fn signed_index(&self, trust: &Trust) -> (SignedIndex, Vec<SignedError>) {
        let keys = self.read_signed(KEY_LIST, MAX_KEY_LIST_BYTES);
        let record = self.read_signed(PIN_RECORD, MAX_RECORD_BYTES);
        SignedIndex::load(trust, keys, record)
    }

    /// Saves `bytes` and its signature envelope `signature` as the key list when the root signed
    /// it and it is newer than the saved one (see [`SignedIndex::accept_key_list`]). A saved
    /// record the list no longer trusts is removed.
    pub fn save_key_list(&self, trust: &Trust, bytes: &[u8], signature: &[u8]) -> Result<Accepted, Error> {
        let _lock = self.lock()?;
        let (mut index, _) = self.signed_index(trust);
        let had_record = index.record().is_some();
        let (accepted, _) = index.accept_key_list(trust, bytes, signature)?;
        if accepted == Accepted::Newer {
            self.write_signed(KEY_LIST, bytes, signature)?;
            if had_record && index.record().is_none() {
                self.remove_signed(PIN_RECORD)?;
            }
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

    fn read_signed(&self, name: &str, max: usize) -> Option<(Vec<u8>, Vec<u8>)> {
        let cache = self.dir.join(INDEX_CACHE);
        let bytes = read_limited(&cache.join(name), max as u64)?;
        let signature = read_limited(&cache.join(format!("{name}{SIGNATURE_SUFFIX}")), MAX_ENVELOPE_BYTES as u64)?;
        Some((bytes, signature))
    }

    /// A crash between the two writes leaves a pair that fails its check, which the next read
    /// drops.
    fn write_signed(&self, name: &str, bytes: &[u8], signature: &[u8]) -> Result<(), Error> {
        std::fs::create_dir_all(self.dir.join(INDEX_CACHE)).map_err(io("creating the index folder"))?;
        self.write_file(&format!("{INDEX_CACHE}/{name}{SIGNATURE_SUFFIX}"), signature)?;
        self.write_file(&format!("{INDEX_CACHE}/{name}"), bytes)
    }

    fn remove_signed(&self, name: &str) -> Result<(), Error> {
        let cache = self.dir.join(INDEX_CACHE);
        for path in [cache.join(name), cache.join(format!("{name}{SIGNATURE_SUFFIX}"))] {
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(io(format!("removing {}", path.display()))(e));
            }
        }
        Ok(())
    }
}
