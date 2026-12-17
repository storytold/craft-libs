//! Files unpacked from an archive an index names (format 1.3): a release's zip.

use std::collections::HashMap;

use craft_zip::{Archive, Limits};

use super::{Error, FontStore};
use crate::http::Cancel;
use crate::index::{ArchiveMember, MAX_ARCHIVE_BYTES};
use crate::verify::{VerifyError, sha256_hex};

/// The most entries an archive may declare.
const MAX_ENTRIES: u64 = 100_000;

/// The archives one install has asked for, by sha256: each is downloaded once, and one that failed
/// is not asked for again.
pub(crate) type Archives = HashMap<String, Result<Vec<u8>, String>>;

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
    /// URL and checked against its size and sha256 first.
    pub(super) fn unpack(&self, a: &ArchiveMember, max: u64, cancel: &Cancel, archives: &mut Archives) -> Result<Vec<u8>, Error> {
        let name = a.url.rsplit('/').next().unwrap_or(&a.url).to_string();
        if !archives.contains_key(&a.sha256) {
            let check = |bytes: &[u8]| match a.size {
                Some(expected) if expected != bytes.len() as u64 => Err(VerifyError::Size { expected, actual: bytes.len() as u64 }),
                _ if sha256_hex(bytes) != a.sha256 => Err(VerifyError::Sha256),
                _ => Ok(()),
            };
            let got = self.fetch(std::slice::from_ref(&a.url), 0, a.size.unwrap_or(MAX_ARCHIVE_BYTES), &name, cancel, &mut |_| {}, &check);
            if matches!(got, Err(Error::Cancelled)) {
                return Err(Error::Cancelled);
            }
            archives.insert(a.sha256.clone(), got.map_err(|e| e.to_string()));
        }
        let reason = match archives.get(&a.sha256) {
            Some(Ok(bytes)) => match unpack_member(bytes, &a.member, max) {
                Ok(member) => return Ok(member),
                Err(e) => format!("{name}: {e}"),
            },
            Some(Err(e)) => e.clone(),
            None => format!("{name} was not downloaded"),
        };
        Err(Error::Download { what: a.member.clone(), reasons: vec![reason] })
    }

    /// [`FontStore::fetch`], then, for a file in an archive, the archive. `check` holds for either.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fetch_or_unpack(
        &self,
        urls: &[String],
        mirrors: usize,
        max: u64,
        what: &str,
        archive: Option<&ArchiveMember>,
        archives: &mut Archives,
        cancel: &Cancel,
        on_bytes: &mut dyn FnMut(u64),
        check: &dyn Fn(&[u8]) -> Result<(), VerifyError>,
    ) -> Result<Vec<u8>, Error> {
        let direct = if urls.is_empty() {
            Err(Error::Download { what: what.to_string(), reasons: Vec::new() })
        } else {
            self.fetch(urls, mirrors, max, what, cancel, on_bytes, check)
        };
        let Some(a) = archive else { return direct };
        let first = match direct {
            Ok(bytes) => return Ok(bytes),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => e,
        };
        match self.unpack(a, max, cancel, archives) {
            Ok(bytes) => check(&bytes).map(|()| bytes).map_err(|error| Error::Verify { file: what.to_string(), error }),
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
