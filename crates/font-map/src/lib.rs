//! A font file's bytes for the length of one call ([`with_mapped`]): the file mapped into memory where the system can,
//! so a font of hundreds of megabytes is read only where the call looks, and read into memory where it can't. A file
//! that changes during the call is refused.
//!
//! This is one of the crates that may allow `unsafe`, in the one function that maps a file; the design-lint rule
//! `contract/unsafe-allow` names it.

use std::fs::{File, Metadata};
use std::io::{self, Read as _};
use std::path::Path;
use std::time::SystemTime;

use memmap2::Mmap;

/// A file's size and modification time: a file saved again changes at least one.
type Stamp = (u64, Option<SystemTime>);

fn stamp(meta: &Metadata) -> Stamp {
    (meta.len(), meta.modified().ok())
}

fn changed() -> io::Error {
    io::Error::other("the font file changed while it was read")
}

/// Calls `read` with the bytes of the plain file at `path` and returns what it returns. The bytes are the file mapped
/// into memory, or read into memory where it can't be mapped, and live only for the call.
///
/// # Errors
///
/// When `path` is not a plain file, is larger than `max` bytes, or can't be opened or read; and when the file's size
/// or modification time after `read` returns differ from those before its bytes were taken. `read`'s result is then
/// dropped: it may come from a mix of the old and the new file.
pub fn with_mapped<T>(path: &Path, max: u64, read: impl FnOnce(&[u8]) -> T) -> io::Result<T> {
    // A FIFO or a device isn't a font, and opening a FIFO waits for a writer.
    if !std::fs::metadata(path)?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a plain file"));
    }
    let file = File::open(path)?;
    let before = stamp(&file.metadata()?);
    if before.0 > max {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, format!("{} bytes, more than {max}", before.0)));
    }
    let out = match map(&file) {
        Ok(mapped) if mapped.len() as u64 == before.0 => read(&mapped),
        _ => {
            let mut bytes = Vec::with_capacity(usize::try_from(before.0).unwrap_or_default());
            (&file).take(max.saturating_add(1)).read_to_end(&mut bytes)?;
            if bytes.len() as u64 != before.0 {
                return Err(changed());
            }
            read(&bytes)
        }
    };
    if stamp(&file.metadata()?) != before {
        return Err(changed());
    }
    Ok(out)
}

/// `file` mapped into memory, read only.
#[allow(unsafe_code)]
fn map(file: &File) -> io::Result<Mmap> {
    // SAFETY: a mapping is sound only while no one changes the file, and another process may write or truncate it
    // while it is mapped: the bytes may then change under the slice `with_mapped` lends, and a read past a truncated
    // end faults. The mapping lives only for the call that lends it. Font files are replaced rather than written in
    // place in normal use, and a replaced file keeps the mapped bytes. The file's size and modification time are
    // compared before it is mapped and after the call, and the call's result is dropped if they changed.
    unsafe { Mmap::map(file) }
}
