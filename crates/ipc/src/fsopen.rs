//! Read-only opens that no file type at the path can stall.
//!
//! `File::open` on a FIFO with no writer blocks until a writer appears. A path that was checked
//! and then replaced gives the same wait, so a type check before the open does not help. These
//! opens ask the kernel not to wait, and the type is checked on the open handle.

use std::fs::File;
use std::io::{Error, ErrorKind, Read};
use std::path::Path;

/// Open `path` for reading without waiting on a FIFO. On Unix `follow` false also refuses a
/// symlink in the last component (the error is not specific, so a caller that must tell a symlink
/// apart looks at `symlink_metadata` after a failed open). On Windows `follow` false opens the
/// link itself. Other platforms open as `File::open`.
pub(crate) fn open_read(path: &Path, follow: bool) -> std::io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = if follow { libc::O_NONBLOCK } else { libc::O_NONBLOCK | libc::O_NOFOLLOW };
        std::fs::OpenOptions::new().read(true).custom_flags(flags).open(path)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let flags = if follow { 0 } else { FILE_FLAG_OPEN_REPARSE_POINT };
        std::fs::OpenOptions::new().read(true).custom_flags(flags).open(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = follow;
        File::open(path)
    }
}

/// Read the whole file at `path`, or the file a symlink there leads to, without waiting on a FIFO.
/// The type is checked on the open handle: anything but a file is [`ErrorKind::InvalidInput`]. A
/// file of more than `max` bytes is [`ErrorKind::FileTooLarge`], and no more than one byte past
/// `max` is read of it.
pub(crate) fn read_regular(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    open_and_read_regular(path, max).map(|(_, bytes)| bytes)
}

/// [`read_regular`], with the open file that the bytes came from.
pub(crate) fn open_and_read_regular(path: &Path, max: u64) -> std::io::Result<(File, Vec<u8>)> {
    let file = open_read(path, true)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, format!("{} is not a regular file", path.display())));
    }
    let too_large = || Error::new(ErrorKind::FileTooLarge, format!("{} is larger than {max} bytes", path.display()));
    if meta.len() > max {
        return Err(too_large());
    }
    // The file can grow after the check, so the read has the limit too.
    let mut bytes = Vec::new();
    (&file).take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max { Err(too_large()) } else { Ok((file, bytes)) }
}

/// Make a named pipe at `path` and run `read` while another thread offers `bytes` through it.
///
/// A `read` that opens the pipe with a plain open meets the writer, gets `bytes` and then the end
/// of the input, so it returns and the caller sees what it did with them. Nothing here depends on
/// time: a second name keeps the pipe in reach when `read` removes `path`, and a reader opened
/// there afterwards lets a writer that met nobody finish.
// Two attributes, since clippy's `allow-unwrap-in-tests` does not see `test` inside `all(…)`.
#[cfg(test)]
#[cfg(unix)]
pub(crate) fn with_offered_pipe<T>(path: &Path, bytes: &[u8], read: impl FnOnce() -> T) -> T {
    use std::io::Write;
    // Forking `mkfifo` while another test holds a discovery lock would hand the child a copy of the lock fd.
    let _spawning = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    let second = path.with_extension("pipe");
    let made = std::process::Command::new("mkfifo").arg(&second).status().is_ok_and(|s| s.success());
    assert!(made, "mkfifo failed");
    std::fs::hard_link(&second, path).unwrap();
    let (name, bytes) = (second.clone(), bytes.to_vec());
    let writer = std::thread::spawn(move || {
        let mut pipe = std::fs::OpenOptions::new().write(true).open(name).unwrap();
        // Fails when the reader has closed the pipe without reading.
        let _ = pipe.write_all(&bytes);
    });
    let got = read();
    let last_reader = open_read(&second, false).unwrap();
    writer.join().unwrap();
    drop(last_reader);
    std::fs::remove_file(&second).unwrap();
    got
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> std::path::PathBuf {
        let mut bytes = [0u8; 4];
        getrandom::getrandom(&mut bytes).unwrap();
        let dir = std::env::temp_dir().join(format!("cl-open-{label}-{}", crate::auth::encode_hex(&bytes)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_file_is_read_up_to_the_limit() {
        let dir = scratch("limit");
        let path = dir.join("a.json");
        std::fs::write(&path, b"12345678").unwrap();
        assert_eq!(read_regular(&path, 8).unwrap(), b"12345678");
        assert_eq!(read_regular(&path, 7).unwrap_err().kind(), ErrorKind::FileTooLarge);
        assert_eq!(read_regular(&dir.join("absent.json"), 8).unwrap_err().kind(), ErrorKind::NotFound);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_named_pipe_or_a_directory_is_not_read() {
        let dir = scratch("pipe");
        let path = dir.join("a.json");
        let got = with_offered_pipe(&path, b"offered", || read_regular(&path, 64));
        assert_eq!(got.unwrap_err().kind(), ErrorKind::InvalidInput);
        assert_eq!(read_regular(&dir, 64).unwrap_err().kind(), ErrorKind::InvalidInput);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
