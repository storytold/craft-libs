//! Where an installer keeps its own files: downloads, records, logs.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use crate::app::App;

/// An installer's folders.
#[derive(Clone, Debug)]
pub struct Paths {
    /// Records of what was installed, and tarball installs.
    pub data: PathBuf,
    /// Saved release answers and in-progress downloads.
    pub cache: PathBuf,
}

impl Paths {
    /// Discovers paths for an app, respecting portable mode if `portable.txt` is next to current exe.
    pub fn for_app(app: &App) -> Result<Self, String> {
        if let Ok(exe) = std::env::current_exe() {
            return Self::for_exe(app, &exe);
        }
        let dir = if cfg!(any(target_os = "macos", target_os = "windows")) { app.name } else { app.id };
        Self::per_user(dir)
    }

    /// Discovers paths for an app from a specific executable path.
    pub fn for_exe(app: &App, exe: &Path) -> Result<Self, String> {
        if let Some(parent) = exe.parent()
            && parent.join("portable.txt").is_file()
        {
            let data_dir_name = format!("{}Data", app.name.replace(' ', ""));
            return Ok(Self::under(&parent.join(data_dir_name)));
        }
        let dir = if cfg!(any(target_os = "macos", target_os = "windows")) { app.name } else { app.id };
        Self::per_user(dir)
    }

    /// The per-user folders named `dir` (`ArtCraft Launcher` on macOS and Windows,
    /// `artcraft-launcher` elsewhere, by convention).
    pub fn per_user(dir: &str) -> Result<Self, String> {
        let data = crate::folders::data_local_dir().ok_or("no per-user data folder on this system")?.join(dir);
        let cache = crate::folders::cache_dir().ok_or("no per-user cache folder on this system")?.join(dir);
        Ok(Self { data, cache })
    }

    /// Everything under one folder (portable mode, tests).
    pub fn under(root: &std::path::Path) -> Self {
        Self { data: root.join("data"), cache: root.join("cache") }
    }

    /// Folder for partial and finished downloads.
    pub fn downloads(&self) -> PathBuf {
        self.cache.join("downloads")
    }

    /// Log files, and the error of a failed self-update waiting for the next start.
    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }

    /// Where tarball installs (FreeBSD, Linux without AppImage) are unpacked: `<data>/apps/<app>`.
    pub fn apps(&self) -> PathBuf {
        self.data.join("apps")
    }

    /// The folder an app unpacked in [`Self::apps`] sees as its home: `<data>/apps/<app>/home`.
    /// A Craft App keeps its settings in the XDG folders (`~/.config`, `~/.local/share`,
    /// `~/.cache`), so pointing `HOME` and those variables here keeps every app's configuration
    /// beside it, inside the folder the installer owns.
    #[cfg(target_os = "linux")]
    pub fn app_home(&self, id: &str) -> PathBuf {
        self.apps().join(id).join("home")
    }
}

/// Writes `bytes` to `path` via a temporary file and a rename, so a crash never leaves half a file.
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no parent folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("couldn't create {} ({e})", dir.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| format!("couldn't create a temporary file in {} ({e})", dir.display()))?;
    tmp.write_all(bytes).map_err(|e| format!("couldn't write {} ({e})", tmp.path().display()))?;
    tmp.as_file().sync_all().map_err(|e| format!("couldn't sync {} ({e})", tmp.path().display()))?;
    tmp.persist(path).map_err(|e| format!("couldn't replace {} ({e})", path.display()))?;
    Ok(())
}

/// Opens the regular file at `path` for reading; a link to one is followed. Anything else is an
/// error, and a named pipe is not waited for: the type is checked on the opened file.
pub(crate) fn open_regular(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed());
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    Ok(file)
}

/// The bytes of the regular file at `path` (see [`open_regular`]). A file of more than `limit`
/// bytes is an error.
pub(crate) fn read_regular(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let too_large = || Error::new(ErrorKind::FileTooLarge, format!("larger than {limit} bytes"));
    let file = open_regular(path)?;
    if file.metadata()?.len() > limit {
        return Err(too_large());
    }
    // The file can grow after its size was read.
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

/// [`write_atomic`] for a file that [`read_regular`] reads back with the same `limit`: more bytes
/// than that are an error, and the file at `path` stays as it is.
pub(crate) fn write_limited(path: &Path, bytes: &[u8], limit: u64) -> Result<(), String> {
    if bytes.len() as u64 > limit {
        return Err(format!("couldn't write {} (larger than {limit} bytes)", path.display()));
    }
    write_atomic(path, bytes)
}

/// [`read_regular`] for a text file. Text that is not UTF-8 is an error.
pub(crate) fn read_regular_text(path: &Path, limit: u64) -> std::io::Result<String> {
    String::from_utf8(read_regular(path, limit)?).map_err(|e| Error::new(ErrorKind::InvalidData, e))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    /// Makes a named pipe at `path` and runs `read`, which finds it there. A `read` that waits for
    /// a writer gets one that sends `text` once, so it returns what `text` says instead of holding
    /// up the run.
    #[cfg(unix)]
    pub(crate) fn with_pipe<T: Send>(path: &Path, text: &str, read: impl FnOnce() -> T + Send) -> T {
        use std::os::unix::fs::OpenOptionsExt;
        assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
        let nonblocking = rustix::fs::OFlags::NONBLOCK.bits().cast_signed();
        std::thread::scope(|scope| {
            let reader = scope.spawn(read);
            let mut sent = false;
            while !reader.is_finished() {
                // This open fails while nothing has the pipe open for reading.
                if let Ok(mut pipe) = OpenOptions::new().write(true).custom_flags(nonblocking).open(path)
                    && !sent
                {
                    // A reader that refused the pipe may have closed it already.
                    let _ = pipe.write_all(text.as_bytes());
                    sent = true;
                }
                std::thread::yield_now();
            }
            reader.join().unwrap()
        })
    }

    #[cfg(unix)]
    #[trial]
    fn a_named_pipe_is_refused_and_not_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let (file, pipe) = (dir.path().join("file.json"), dir.path().join("pipe.json"));
        std::fs::write(&file, "text").unwrap();
        let flags = rustix::fs::fcntl_getfl(open_regular(&file).unwrap()).unwrap();
        assert!(flags.contains(rustix::fs::OFlags::NONBLOCK), "the open must not wait for a writer");
        let read = with_pipe(&pipe, "text", || read_regular(&pipe, 100).map_err(|e| e.kind()));
        assert_eq!(read, Err(ErrorKind::InvalidInput));
    }

    #[trial]
    fn a_file_is_read_up_to_the_limit_and_refused_above_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "text").unwrap();
        assert_eq!(read_regular_text(&path, 4).unwrap(), "text");
        assert_eq!(read_regular_text(&path, 3).unwrap_err().kind(), ErrorKind::FileTooLarge);
    }

    #[trial]
    fn a_write_above_the_limit_keeps_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        write_limited(&path, b"text", 4).unwrap();
        write_limited(&path, b"longer", 4).unwrap_err();
        assert_eq!(read_regular_text(&path, 4).unwrap(), "text");
    }

    #[cfg(unix)]
    #[trial]
    fn atomic_write_does_not_follow_a_temporary_file_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installed.json");
        let victim = dir.path().join("unrelated.txt");
        std::fs::write(&victim, b"keep this file").unwrap();
        std::os::unix::fs::symlink(&victim, path.with_extension("tmp")).unwrap();
        write_atomic(&path, b"new manifest").unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep this file");
        assert_eq!(std::fs::read(&path).unwrap(), b"new manifest");
    }
}
