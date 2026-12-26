//! Keychain entries that belong to one suite folder.
//!
//! An account's handle is a digest of its service and its user, so two suite folders that hold the
//! same account name the same keychain entry. A folder with an [`OwnEntries`] file puts an id of its
//! own in front of the handle, and its tokens are then apart from those of every other folder:
//!
//! ```text
//! the platform's folder   <handle>
//! a portable folder       <the folder's id>.<handle>
//! ```
//!
//! The id is in the file and not made from the folder's path. A portable folder can be moved, or come
//! up under another drive letter, and stay signed in. A copy of the folder has the same id, so on one
//! computer the copy and the original share their entries.
//!
//! A build from before this file keeps the token under `<handle>` in every folder. The file lists the
//! accounts such a build signed in, and their token is copied from there the first time it is asked
//! for. A portable folder can be used on several computers, each with its own keychain, so whether
//! the copy was made is not in the file: it was made on this computer when the folder's own entry is
//! in its keychain. An account that has no token here any more keeps an entry that says so
//! ([`cleared`]), or the next read would copy the earlier one again. A sign-out takes the account off
//! the file's list. A new sign-in does not, because another computer can still have a token to copy.
//! When the folder's own entry for an account on the list is deleted in the platform's keychain
//! window, the earlier one is copied again.

use std::collections::BTreeSet;
use std::hash::{BuildHasher, RandomState};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::accounts::{self, Accounts};
use crate::error::Error;
use crate::secret::Secret;

/// The file's name, beside the accounts file.
pub(crate) const FILE: &str = "keychain-entries.json";

/// The format this code writes. A file with another number is left alone.
const FORMAT: u32 = 1;

/// How many bytes of the digest an id holds. It is written as twice as many hexadecimal digits.
const ID_BYTES: usize = 12;

/// What an entry holds in place of a token when the account has none on this computer.
const CLEARED: &str = "craft-suite-account: signed out";

/// The content of an entry for an account that has no token on this computer.
pub(crate) fn cleared() -> Secret {
    Secret::new(CLEARED)
}

/// The file: the folder's id, and which accounts can have a token from an earlier build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OwnEntries {
    format: u32,
    id: String,
    /// The handles of the accounts an earlier build signed in.
    #[serde(default)]
    earlier: BTreeSet<String>,
    /// Whether the file is on disk.
    #[serde(skip)]
    saved: bool,
}

impl OwnEntries {
    /// A new id for the folder `dir`, not on disk yet. The accounts on `list` are from earlier builds.
    pub(crate) fn new(dir: &Path, list: &Accounts) -> OwnEntries {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let mut hash = Sha256::new();
        // The standard library seeds this from the operating system's random numbers.
        hash.update(RandomState::new().hash_one(now).to_le_bytes());
        hash.update(now.to_le_bytes());
        hash.update(std::process::id().to_le_bytes());
        hash.update(dir.as_os_str().as_encoded_bytes());
        let id = hash.finalize().iter().take(ID_BYTES).map(|b| format!("{b:02x}")).collect();
        let earlier = list.accounts.iter().map(|account| account.id.clone()).collect();
        OwnEntries { format: FORMAT, id, earlier, saved: false }
    }

    /// Reads the file in `dir`. `Ok(None)` when there is none.
    pub(crate) fn read(dir: &Path) -> Result<Option<OwnEntries>, Error> {
        let Some(bytes) = accounts::read_capped(&dir.join(FILE), "a list of keychain entries")? else { return Ok(None) };
        let own: OwnEntries = serde_json::from_slice(&bytes).map_err(|e| Error::Malformed(format!("{FILE} didn't parse ({e})")))?;
        if own.format != FORMAT {
            return Err(Error::Malformed(format!("{FILE} declares format {}. This build writes and reads only format {FORMAT}.", own.format)));
        }
        if own.id.len() != ID_BYTES * 2 || !own.id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Malformed(format!("{FILE} holds no usable id")));
        }
        Ok(Some(OwnEntries { saved: true, ..own }))
    }

    /// The keychain user of the account with this handle.
    pub(crate) fn user(&self, handle: &str) -> String {
        format!("{}.{handle}", self.id)
    }

    /// Whether an earlier build signed this account in, so that its token can still be under the
    /// handle alone.
    pub(crate) fn is_from_earlier_build(&self, handle: &str) -> bool {
        self.earlier.contains(handle)
    }

    /// Puts a new id on disk. A token is only ever stored under an id that a later start can read.
    pub(crate) fn save_new(&mut self, dir: &Path) -> Result<(), Error> {
        if self.saved { Ok(()) } else { self.save(dir) }
    }

    /// Records that the account was signed out of the folder. Its earlier token is not wanted again.
    pub(crate) fn signed_out(&mut self, dir: &Path, handle: &str) -> Result<(), Error> {
        if self.earlier.remove(handle) { self.save(dir) } else { Ok(()) }
    }

    fn save(&mut self, dir: &Path) -> Result<(), Error> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| Error::Malformed(e.to_string()))?;
        accounts::write_encoded(&dir.join(FILE), &json)?;
        self.saved = true;
        Ok(())
    }
}
