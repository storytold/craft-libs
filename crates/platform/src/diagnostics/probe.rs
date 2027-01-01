//! What the facts are read from: variables, small system files and the place of the executable. Tests give made-up ones.

use std::io::Read;
use std::path::Path;

/// The largest system file accepted, in bytes.
const MAX_FILE: u64 = 1 << 20;

/// The system whose rules apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Os {
    Linux,
    Mac,
    Windows,
}

impl Os {
    /// The running system; `None` for one that the facts do not cover.
    pub(super) const fn here() -> Option<Self> {
        if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else if cfg!(target_os = "macos") {
            Some(Self::Mac)
        } else if cfg!(windows) {
            Some(Self::Windows)
        } else {
            None
        }
    }
}

pub(super) trait Probe {
    /// An environment variable that is set to something.
    fn var(&self, name: &str) -> Option<String>;
    /// The text of a system file.
    fn read(&self, path: &str) -> Option<String>;
    fn exists(&self, path: &str) -> bool;
    /// Whether `path` is a file that can be run.
    fn is_program(&self, path: &str) -> bool;
    /// The running executable.
    fn exe(&self) -> Option<String>;
}

/// The running system.
pub(super) struct Here;

impl Probe for Here {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var_os(name).map(|value| value.to_string_lossy().into_owned()).filter(|value| !value.is_empty())
    }

    fn read(&self, path: &str) -> Option<String> {
        read_limited(std::fs::File::open(path).ok()?, MAX_FILE)
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn is_program(&self, path: &str) -> bool {
        let path = Path::new(path);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            path.is_file()
        }
    }

    fn exe(&self) -> Option<String> {
        std::env::current_exe().ok().map(|path| path.to_string_lossy().into_owned())
    }
}

/// Reads the full text if it fits within `limit` bytes.
pub(super) fn read_limited(reader: impl Read, limit: u64) -> Option<String> {
    let mut bytes = Vec::new();
    reader.take(limit.saturating_add(1)).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether `path` is the folder `dir` or inside it. Both use `/`.
pub(super) fn under(path: &str, dir: &str) -> bool {
    let dir = dir.trim_end_matches('/');
    !dir.is_empty() && path.strip_prefix(dir).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `text` as one short line without control characters; `None` when nothing is left.
pub(super) fn short_line(text: &str) -> Option<String> {
    const MAX_CHARS: usize = 80;
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()).collect();
    let line: String = words.join(" ").chars().take(MAX_CHARS).collect();
    (!line.is_empty()).then_some(line)
}
