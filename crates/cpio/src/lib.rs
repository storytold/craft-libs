//! Writer for SVR4 `newc` (`070701`) cpio archives.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Produces 4-byte-aligned `newc` archives suitable for Linux initramfs concatenation and
//! standalone archives.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::fmt::Write as _;
use std::io::{self, Write};

const MAGIC: &str = "070701";
const TRAILER: &str = "TRAILER!!!";
const REGULAR_FILE_TYPE: u32 = 0o100_000;
const PERMISSION_MASK: u32 = 0o7777;

/// Metadata fields written into a `newc` cpio entry header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EntryOptions {
    /// File type and permission bits (for example `0o100644` for a regular file).
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub mtime: u32,
}

impl Default for EntryOptions {
    fn default() -> Self {
        Self::regular_file(0o644)
    }
}

impl EntryOptions {
    /// Options for a regular file (`S_IFREG`) with the given permission bits.
    pub const fn regular_file(permissions: u32) -> Self {
        Self { mode: REGULAR_FILE_TYPE | (permissions & PERMISSION_MASK), uid: 0, gid: 0, mtime: 0 }
    }
}

/// Failure while writing a `newc` cpio archive.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WriteError {
    #[error("cpio entry name must not be empty")]
    EmptyName,
    #[error("cpio entry name must not contain NUL bytes")]
    InteriorNul,
    #[error("cpio entry name cannot be the reserved trailer marker")]
    ReservedName,
    #[error("cpio entry name length ({0} bytes) exceeds 32-bit newc header limit")]
    NameTooLong(usize),
    #[error("cpio entry payload length ({0} bytes) exceeds 32-bit newc header limit")]
    DataTooLarge(usize),
    #[error("cpio archive exceeded 32-bit inode counter")]
    InodeOverflow,
    #[error("cpio writer was invalidated by an earlier write error")]
    Failed,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Streaming writer for an SVR4 `newc` (`070701`) cpio archive.
pub struct NewcWriter<W: Write> {
    out: W,
    next_inode: u32,
    failed: bool,
}

impl<W: Write> NewcWriter<W> {
    /// Construct a new `newc` writer wrapping `out`.
    pub const fn new(out: W) -> Self {
        Self { out, next_inode: 1, failed: false }
    }

    fn write_entry(&mut self, inode: u32, options: EntryOptions, name: &str, data: &[u8]) -> Result<(), WriteError> {
        let namesize_usize = name.len().checked_add(1).ok_or(WriteError::NameTooLong(name.len()))?;
        let namesize = u32::try_from(namesize_usize).map_err(|_| WriteError::NameTooLong(name.len()))?;
        let filesize = u32::try_from(data.len()).map_err(|_| WriteError::DataTooLarge(data.len()))?;

        let mut header = String::with_capacity(110);
        header.push_str(MAGIC);
        for field in [inode, options.mode, options.uid, options.gid, 1, options.mtime, filesize, 0, 0, 0, 0, namesize, 0] {
            let _ = write!(header, "{field:08X}");
        }
        self.write_entry_bytes(&header, name, namesize_usize, data).inspect_err(|_| self.failed = true)
    }

    fn write_entry_bytes(&mut self, header: &str, name: &str, namesize_usize: usize, data: &[u8]) -> Result<(), WriteError> {
        self.out.write_all(header.as_bytes())?;
        self.out.write_all(name.as_bytes())?;
        self.out.write_all(&[0])?;

        let header_and_name = header.len() + namesize_usize;
        let name_pad = (4 - (header_and_name % 4)) % 4;
        if name_pad > 0 {
            self.out.write_all(&[0u8; 3][..name_pad])?;
        }

        self.out.write_all(data)?;
        let data_pad = (4 - (data.len() % 4)) % 4;
        if data_pad > 0 {
            self.out.write_all(&[0u8; 3][..data_pad])?;
        }
        Ok(())
    }

    /// Append a regular file or custom-mode entry to the archive.
    pub fn append_entry(&mut self, name: &str, data: &[u8], options: EntryOptions) -> Result<(), WriteError> {
        if self.failed {
            return Err(WriteError::Failed);
        }
        if name.is_empty() {
            return Err(WriteError::EmptyName);
        }
        if name.as_bytes().contains(&0) {
            return Err(WriteError::InteriorNul);
        }
        if name == TRAILER {
            return Err(WriteError::ReservedName);
        }
        let inode = self.next_inode;
        self.next_inode = self.next_inode.checked_add(1).ok_or(WriteError::InodeOverflow)?;
        self.write_entry(inode, options, name, data)
    }

    /// Write the `TRAILER!!!` record, flush the underlying sink, and return it.
    pub fn finish(mut self) -> Result<W, WriteError> {
        if self.failed {
            return Err(WriteError::Failed);
        }
        self.write_entry(0, EntryOptions { mode: 0, uid: 0, gid: 0, mtime: 0 }, TRAILER, &[])?;
        self.out.flush().inspect_err(|_| self.failed = true)?;
        Ok(self.out)
    }
}

/// Write a complete `newc` cpio archive containing the given `(name, data)` regular files.
pub fn write_newc_files(out: impl Write, files: &[(&str, &[u8])], options: EntryOptions) -> Result<(), WriteError> {
    let mut writer = NewcWriter::new(out);
    for &(name, data) in files {
        writer.append_entry(name, data, options)?;
    }
    let _ = writer.finish()?;
    Ok(())
}

/// Pad `archive` to a 4-byte boundary and append a concatenated `newc` cpio archive.
///
/// The Linux kernel unpacks concatenated initramfs cpio archives in order, provided each
/// archive begins on a 4-byte boundary.
pub fn append_concatenated_newc(archive: &mut Vec<u8>, files: &[(&str, &[u8])], options: EntryOptions) -> Result<(), WriteError> {
    archive.resize(archive.len().next_multiple_of(4), 0);
    write_newc_files(archive, files, options)
}

#[cfg(test)]
mod tests {
    use super::{EntryOptions, NewcWriter, WriteError, append_concatenated_newc, write_newc_files};

    fn parse_newc(mut bytes: &[u8]) -> Result<Vec<(String, u32, Vec<u8>)>, String> {
        let mut entries = Vec::new();
        while !bytes.is_empty() {
            if bytes.len() < 110 {
                return Err("truncated header".into());
            }
            if &bytes[..6] != b"070701" {
                return Err("bad magic".into());
            }
            let field = |index: usize| -> Result<u32, String> {
                let start = 6 + index * 8;
                let text = std::str::from_utf8(&bytes[start..start + 8]).map_err(|e| e.to_string())?;
                u32::from_str_radix(text, 16).map_err(|e| e.to_string())
            };
            let mode = field(1)?;
            let filesize = field(6)? as usize;
            let namesize = field(11)? as usize;
            if namesize == 0 {
                return Err("zero namesize".into());
            }
            let name_end = 110 + namesize;
            let data_start = name_end.next_multiple_of(4);
            let data_end = data_start + filesize;
            let next = data_end.next_multiple_of(4);
            if bytes.len() < next {
                return Err("truncated body".into());
            }
            if bytes[name_end - 1] != 0 {
                return Err("missing NUL terminator".into());
            }
            let name = std::str::from_utf8(&bytes[110..name_end - 1]).map_err(|e| e.to_string())?.to_owned();
            let data = bytes[data_start..data_end].to_vec();
            bytes = &bytes[next..];
            if name == "TRAILER!!!" {
                break;
            }
            entries.push((name, mode, data));
        }
        Ok(entries)
    }

    #[test]
    fn writes_aligned_newc_entries_and_trailer() -> Result<(), Box<dyn std::error::Error>> {
        let mut out = Vec::new();
        let files: &[(&str, &[u8])] = &[("preseed.cfg", b"d-i clock-setup/utc boolean true\n"), ("a", b"12"), ("dir/ks.cfg", b"")];
        write_newc_files(&mut out, files, EntryOptions::regular_file(0o600))?;
        assert_eq!(out.len() % 4, 0);

        let parsed = parse_newc(&out)?;
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], ("preseed.cfg".to_owned(), 0o100600, b"d-i clock-setup/utc boolean true\n".to_vec()));
        assert_eq!(parsed[1], ("a".to_owned(), 0o100600, b"12".to_vec()));
        assert_eq!(parsed[2], ("dir/ks.cfg".to_owned(), 0o100600, Vec::new()));
        Ok(())
    }

    #[test]
    fn concatenates_after_unaligned_prefix() -> Result<(), Box<dyn std::error::Error>> {
        let mut initrd = vec![0x1f, 0x8b, 0x08];
        append_concatenated_newc(&mut initrd, &[("autoinstall.yaml", b"version: 1\n")], EntryOptions::regular_file(0o600))?;
        assert_eq!(&initrd[..4], &[0x1f, 0x8b, 0x08, 0]);
        let parsed = parse_newc(&initrd[4..])?;
        assert_eq!(parsed, vec![("autoinstall.yaml".to_owned(), 0o100600, b"version: 1\n".to_vec())]);
        Ok(())
    }

    #[test]
    fn rejects_invalid_entry_names() {
        let mut writer = NewcWriter::new(Vec::new());
        assert!(matches!(writer.append_entry("", b"", EntryOptions::default()), Err(WriteError::EmptyName)));
        assert!(matches!(writer.append_entry("a\0b", b"", EntryOptions::default()), Err(WriteError::InteriorNul)));
        assert!(matches!(writer.append_entry("TRAILER!!!", b"", EntryOptions::default()), Err(WriteError::ReservedName)));
    }

    #[test]
    fn rejects_further_writes_after_partial_io_failure() {
        struct FailAfter {
            remaining: usize,
        }
        impl std::io::Write for FailAfter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if self.remaining == 0 {
                    return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "boom"));
                }
                let n = buf.len().min(self.remaining);
                self.remaining -= n;
                Ok(n)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut writer = NewcWriter::new(FailAfter { remaining: 64 });
        assert!(matches!(writer.append_entry("init", b"payload", EntryOptions::default()), Err(WriteError::Io(_))));
        assert!(matches!(writer.append_entry("next", b"ok", EntryOptions::default()), Err(WriteError::Failed)));
        assert!(matches!(writer.finish(), Err(WriteError::Failed)));
    }
}
