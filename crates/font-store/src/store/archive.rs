//! Files unpacked from an archive an index names (format 1.3): a release's zip.

use std::collections::HashMap;

use craft_zip::{Archive, Limits};

use super::{Error, FontStore};
use crate::cancel::Cancel;
use crate::index::{ArchiveMember, MAX_ARCHIVE_BYTES};
use crate::verify::{VerifyError, sha256_hex};

/// The most entries an archive may declare.
const MAX_ENTRIES: u64 = 100_000;

/// The archives one install has asked for, by sha256: each is downloaded once, and one that failed
/// is not asked for again. The archives kept stay within a budget: one that would pass it drops
/// the others, which are downloaded again if a later file needs them.
pub(crate) struct Archives {
    cached: HashMap<String, Result<Vec<u8>, String>>,
    budget: u64,
}

impl Archives {
    pub(crate) fn new() -> Self {
        Self::with_budget(MAX_ARCHIVE_BYTES)
    }

    pub(crate) fn with_budget(budget: u64) -> Self {
        Self { cached: HashMap::new(), budget }
    }

    /// The bytes of the archives kept.
    pub(crate) fn retained(&self) -> u64 {
        self.cached.values().filter_map(|r| r.as_ref().ok()).map(|b| b.len() as u64).sum()
    }

    /// Drops the archives kept when they and one of `incoming` bytes would pass the budget.
    pub(crate) fn make_room(&mut self, incoming: u64) {
        if self.retained().saturating_add(incoming) > self.budget {
            self.cached.retain(|_, r| r.is_err());
        }
    }

    pub(crate) fn insert(&mut self, sha256: String, got: Result<Vec<u8>, String>) {
        self.cached.insert(sha256, got);
    }
}

/// One file to get: its URLs (the first `mirrors` from the preview service), its size limit, its
/// name for messages and, in format 1.3, the archive it is in.
pub(crate) struct Wanted<'a> {
    pub(crate) urls: Vec<String>,
    pub(crate) mirrors: usize,
    pub(crate) max: u64,
    pub(crate) what: &'a str,
    pub(crate) archive: Option<&'a ArchiveMember>,
}

/// The bytes of `member` in the zip `bytes`, at most `max`. Refused: an archive with two entries of
/// one name or with entries sharing their bytes, and a member that is missing, a folder, a link, or
/// named with a path outside the archive.
pub(crate) fn unpack_member(bytes: &[u8], member: &str, max: u64) -> Result<Vec<u8>, String> {
    let text = |e: craft_zip::Error| e.to_string();
    let mut zip = Archive::open(bytes, Limits { max_entries: MAX_ENTRIES, max_total_bytes: max }).map_err(text)?;
    if zip.has_duplicate_names() || zip.has_overlapping_files().map_err(text)? {
        return Err("the archive has two entries of one name, or entries that share their bytes".into());
    }
    for i in 0..zip.len() {
        // A name reaching outside the archive has none here.
        if zip.entry_name(i).map_err(text)?.as_deref() != Some(member) {
            continue;
        }
        if zip.entry_is_symlink(i).map_err(text)? != Some(false) || zip.entry_is_dir(i).map_err(text)? != Some(false) {
            return Err(format!("{member} in the archive is a link or a folder"));
        }
        return zip.read_index(i, max).map_err(text)?.ok_or_else(|| format!("the archive has no {member}"));
    }
    Err(format!("the archive has no {member}"))
}

impl FontStore {
    /// `member` of the archive `a`, at most `max` bytes. The archive is downloaded from its https
    /// URL and checked against its sha256 once; its declared size is checked for every member.
    pub(super) fn unpack(&self, a: &ArchiveMember, max: u64, cancel: &Cancel, archives: &mut Archives) -> Result<Vec<u8>, Error> {
        // A cached archive is unpacked without a request, so nothing else sees a cancel.
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let name = a.url.rsplit('/').next().unwrap_or(&a.url).to_string();
        if !archives.cached.contains_key(&a.sha256) {
            let limit = a.size.unwrap_or(MAX_ARCHIVE_BYTES);
            archives.make_room(limit);
            let check = |bytes: &[u8]| if sha256_hex(bytes) == a.sha256 { Ok(()) } else { Err(VerifyError::Sha256) };
            let got = self.fetch(std::slice::from_ref(&a.url), 0, limit, &name, cancel, &mut |_| {}, &check);
            if matches!(got, Err(Error::Cancelled)) {
                return Err(Error::Cancelled);
            }
            archives.insert(a.sha256.clone(), got.map_err(|e| e.to_string()));
        }
        let reason = match archives.cached.get(&a.sha256) {
            Some(Ok(bytes)) => match a.size.filter(|&n| n != bytes.len() as u64) {
                Some(n) => format!("{name}: {}", VerifyError::Size { expected: n, actual: bytes.len() as u64 }),
                None => match unpack_member(bytes, &a.member, max) {
                    Ok(member) => return Ok(member),
                    Err(e) => format!("{name}: {e}"),
                },
            },
            Some(Err(e)) => e.clone(),
            None => format!("{name} was not downloaded"),
        };
        Err(Error::Download { what: a.member.clone(), reasons: vec![reason] })
    }

    /// [`FontStore::fetch`], then, for a file in an archive, the archive. `check` holds for either;
    /// a file from the archive is reported to `on_bytes` whole once it has passed.
    pub(super) fn fetch_or_unpack(
        &self,
        want: &Wanted<'_>,
        archives: &mut Archives,
        cancel: &Cancel,
        on_bytes: &mut dyn FnMut(u64),
        check: &dyn Fn(&[u8]) -> Result<(), VerifyError>,
    ) -> Result<Vec<u8>, Error> {
        let what = want.what;
        let direct = if want.urls.is_empty() {
            Err(Error::Download { what: what.to_string(), reasons: Vec::new() })
        } else {
            self.fetch(&want.urls, want.mirrors, want.max, what, cancel, on_bytes, check)
        };
        let Some(a) = want.archive else { return direct };
        let first = match direct {
            Ok(bytes) => return Ok(bytes),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => e,
        };
        match self.unpack(a, want.max, cancel, archives) {
            Ok(bytes) => {
                check(&bytes).map_err(|error| Error::Verify { file: what.to_string(), error })?;
                on_bytes(bytes.len() as u64);
                Ok(bytes)
            }
            Err(Error::Download { reasons: archive_reasons, .. }) => match first {
                Error::Download { what, mut reasons } => {
                    reasons.extend(archive_reasons);
                    Err(Error::Download { what, reasons })
                }
                other => Err(other),
            },
            Err(e) => Err(e),
        }
    }
}
