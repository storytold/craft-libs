//! Finding and running a package's binaries from its integration tests.
//!
//! [`bin_path!`](crate::bin_path) expands in the calling test and looks the binary up in this
//! order:
//!
//! 1. `NEXTEST_BIN_EXE_<name>` with the name as written,
//! 2. `CARGO_BIN_EXE_<name>` read when the test runs (Cargo 1.94 and later, nextest 0.9.130 and
//!    later),
//! 3. `NEXTEST_BIN_EXE_<name>` with each `-` of the name written as `_` (nextest 0.9.113 and later),
//!    read only when the name holds a `-`,
//! 4. `CARGO_BIN_EXE_<name>` as Cargo set it when it compiled the test.
//!
//! On Windows, for a name that holds `_` and no `-`, steps 1 and 2 are read in the other order.
//! Windows environment names ignore case, so in a package with `CLI_tool` and `cli-tool`, nextest's `NEXTEST_BIN_EXE_cli_tool` for
//! `cli-tool` replaces `NEXTEST_BIN_EXE_CLI_tool`, and step 1 would return `cli-tool`'s file.
//! For such a name, step 1 uses the binary's own `<name>.exe`. If the variable names
//! the colliding alias instead, lookup tries the requested executable beside it.
//!
//! A value counts only when it names an absolute path to an existing regular file. An empty,
//! relative or missing path, or one that names a folder, is passed over, and the next variable is
//! read. When a test runs from an extracted nextest archive, nextest sets the nextest variables
//! to the extracted path, so the compile-time path of the build machine is not used.
//!
//! The variables that carry the exact name are read first, so a package with both `cli-tool` and
//! `cli_tool` finds each binary under its own name whenever one of those variables is set. When
//! only the underscore form is set, step 3 reads one variable for both binaries. If its file name
//! is that of the other binary, step 3 uses the requested binary's file beside it, or passes the
//! value over when there is none. A file name that differs in more than `-` and `_` is used as it
//! is. When no variable names a file, the macro fails the test with a message that lists every variable it
//! read and why each value was passed over, before anything is started. Cargo and nextest
//! normally set the whole file name.
//!
//! [`resolve_binary`] does the same lookup and returns a [`BinPathError`] instead of failing the
//! test, and [`resolve_binary_in`] reads the variables through a function the caller passes.
//!
//! [`run`] starts a program with stdin connected to nothing and returns its exit status, stdout
//! and stderr. It returns an error when either stream passes `max_output` bytes, after it has
//! stopped the program and waited for it. [`DEFAULT_MAX_OUTPUT`] is 1 MiB for each stream, a value
//! of this crate. `run` has no time limit: a program that never exits and stays under the limit
//! keeps `run` waiting.
//!
//! `run` goes through the crate's process runner, which `oracle` uses too. On Unix the child runs
//! in its own process group, so it does not receive a terminal's Ctrl-C, and when a stream passes
//! the limit the whole group is killed. On Windows the child and its descendants run in a Job
//! Object, which is closed when `run` returns, so a process the child started that is still running
//! then ends. After a failure, `run` waits up to 2 seconds for the readers of the child's output.

use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::process::{self, Observed, RunError, RunLimits};

pub use crate::process::Stream;

/// The default for `max_output` in [`run`]: 1 MiB for each of stdout and stderr.
pub const DEFAULT_MAX_OUTPUT: usize = 1 << 20;

/// Returns the path of the package's binary `$name`, or fails the test.
///
/// `$name` is the binary target's name exactly as `Cargo.toml` gives it, hyphens included
/// (`bin_path!("soundcraft-cli")`). The lookup order is described in the [`bin`](crate::bin)
/// module. The compile-time `CARGO_BIN_EXE_<name>` is read with `option_env!`, so a test compiled
/// without it still builds and reports the variable as not set.
///
/// # Panics
///
/// Fails the calling test when no variable names an existing file. The message names the binary,
/// every variable read and why each value was passed over. [`resolve_binary`] returns the same
/// information as an error.
#[macro_export]
macro_rules! bin_path {
    ($name:literal) => {{
        // Failing the test is this macro's purpose; it expands in the calling test.
        #[allow(clippy::panic)]
        let path = match $crate::bin::resolve_binary($name, ::core::option_env!(::core::concat!("CARGO_BIN_EXE_", $name))) {
            ::core::result::Result::Ok(path) => path,
            ::core::result::Result::Err(error) => ::core::panic!("{error}"),
        };
        path
    }};
}

/// Where a candidate path for a binary comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `NEXTEST_BIN_EXE_<name>` with each `-` written as `_`.
    NextestUnderscore,
    /// `NEXTEST_BIN_EXE_<name>` with the name as written.
    NextestExact,
    /// `CARGO_BIN_EXE_<name>` read when the test runs.
    CargoRuntime,
    /// `CARGO_BIN_EXE_<name>` as Cargo set it when it compiled the test.
    CargoCompileTime,
}

/// Why a candidate was passed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    /// The variable is not set.
    NotSet,
    /// The variable is set to an empty value.
    Empty,
    /// The value is a relative path.
    Relative,
    /// Nothing exists at the path.
    Missing,
    /// The path names something other than a regular file, such as a folder.
    NotAFile,
    /// The path could not be inspected.
    Inaccessible(io::ErrorKind),
    /// A nextest variable names the file of another binary, as when the variable of another
    /// binary's name has replaced it.
    OtherBinary,
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSet => f.write_str("not set"),
            Self::Empty => f.write_str("set to an empty value"),
            Self::Relative => f.write_str("a relative path"),
            Self::Missing => f.write_str("does not exist"),
            Self::NotAFile => f.write_str("not a regular file"),
            Self::Inaccessible(kind) => write!(f, "could not be inspected ({kind})"),
            Self::OtherBinary => f.write_str("names another binary's file"),
        }
    }
}

/// One variable that was read, its value and why it was passed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Which lookup step the variable belongs to.
    pub source: Source,
    /// The variable's name.
    pub variable: String,
    /// The variable's value, when it is set.
    pub value: Option<OsString>,
    /// Why the value was passed over.
    pub rejection: Rejection,
}

impl fmt::Display for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.variable)?;
        if self.source == Source::CargoCompileTime {
            f.write_str(" (compile time)")?;
        }
        match &self.value {
            Some(value) if !value.is_empty() => write!(f, ": {} ({})", Path::new(value).display(), self.rejection),
            _ => write!(f, ": {}", self.rejection),
        }
    }
}

/// The error of [`resolve_binary`] and [`resolve_binary_in`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinPathError {
    /// The binary name is empty or holds `=` or a NUL character, so no variable can carry it.
    InvalidName(String),
    /// No variable names an existing file. `candidates` lists every variable read, in order.
    NotFound {
        /// The binary name the caller passed.
        binary: String,
        /// Every variable read, with its value and why it was passed over.
        candidates: Vec<Candidate>,
    },
}

impl fmt::Display for BinPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "{name:?} is not a binary name that an environment variable can carry"),
            Self::NotFound { binary, candidates } => {
                write!(f, "no executable found for the binary `{binary}`; the variables read were:")?;
                for candidate in candidates {
                    write!(f, "\n  {candidate}")?;
                }
                Ok(())
            }
        }
    }
}

impl Error for BinPathError {}

/// Looks up the executable of the package's binary `binary` in the current environment.
///
/// `compile_time` is the value of `CARGO_BIN_EXE_<binary>` when the calling test was compiled,
/// which only the caller can read; [`bin_path!`](crate::bin_path) passes it. The environment is
/// read and never changed.
pub fn resolve_binary(binary: &str, compile_time: Option<&str>) -> Result<PathBuf, BinPathError> {
    resolve_binary_in(binary, compile_time, |name| std::env::var_os(name))
}

/// [`resolve_binary`] with the variables read through `lookup`, which takes a variable name and
/// returns its value.
pub fn resolve_binary_in(binary: &str, compile_time: Option<&str>, lookup: impl FnMut(&str) -> Option<OsString>) -> Result<PathBuf, BinPathError> {
    // Only a name with `_` and without `-` can share its nextest variable with another binary's alias.
    resolve_ordered(binary, compile_time, lookup, cfg!(windows) && binary.contains('_') && !binary.contains('-'))
}

/// The lookup of [`resolve_binary_in`]. With `cargo_first`, the runtime `CARGO_BIN_EXE_<name>` is
/// read before the exact nextest variable, which Windows reads without regard to case.
fn resolve_ordered(
    binary: &str,
    compile_time: Option<&str>,
    mut lookup: impl FnMut(&str) -> Option<OsString>,
    cargo_first: bool,
) -> Result<PathBuf, BinPathError> {
    if binary.is_empty() || binary.contains(['=', '\0']) {
        return Err(BinPathError::InvalidName(binary.to_owned()));
    }
    let cargo = format!("CARGO_BIN_EXE_{binary}");
    let mut steps = [
        (Source::NextestExact, format!("NEXTEST_BIN_EXE_{binary}")),
        (Source::CargoRuntime, cargo.clone()),
        (Source::NextestUnderscore, format!("NEXTEST_BIN_EXE_{}", binary.replace('-', "_"))),
        (Source::CargoCompileTime, cargo),
    ];
    if cargo_first {
        steps.swap(0, 1);
    }
    let mut candidates = Vec::with_capacity(steps.len());
    for (source, variable) in steps {
        // A name without `-` gives the same nextest variable twice; read it once.
        if source == Source::NextestUnderscore && !binary.contains('-') {
            continue;
        }
        let value = match source {
            Source::CargoCompileTime => compile_time.map(OsString::from),
            _ => lookup(&variable),
        };
        let checked = value.as_deref().ok_or(Rejection::NotSet).and_then(|value| {
            check(Some(value))?;
            let path = PathBuf::from(value);
            match source {
                Source::NextestExact if cargo_first => windows_nextest_path(path, binary),
                Source::NextestUnderscore => underscore_path(path, binary),
                _ => Ok(path),
            }
        });
        match checked {
            Ok(path) => return Ok(path),
            Err(rejection) => candidates.push(Candidate { source, variable, value, rejection }),
        }
    }
    Err(BinPathError::NotFound { binary: binary.to_owned(), candidates })
}

/// Recovers the requested Windows executable from an exact nextest variable that an older
/// nextest run may have overwritten with another binary's underscore alias.
fn windows_nextest_path(path: PathBuf, binary: &str) -> Result<PathBuf, Rejection> {
    let expected = format!("{binary}.exe");
    let name = path.file_name().and_then(OsStr::to_str).ok_or(Rejection::OtherBinary)?;
    if name == expected {
        return Ok(path);
    }
    if !name.contains('-') || !name.replace('-', "_").eq_ignore_ascii_case(&expected) {
        return Err(Rejection::OtherBinary);
    }
    sibling(&path, &expected)
}

/// The path to use from the underscore form of a nextest variable. Every binary whose name differs
/// from `binary` only in `-` and `_` sets the same variable, so a file with such a name is another
/// binary's, and `binary`'s own file is looked for beside it.
fn underscore_path(path: PathBuf, binary: &str) -> Result<PathBuf, Rejection> {
    let expected = format!("{binary}{}", std::env::consts::EXE_SUFFIX);
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return Ok(path);
    };
    // Only Windows reads environment names without regard to case.
    let same = |a: &str, b: &str| if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b };
    let other = !same(name, &expected) && same(&name.replace('-', "_"), &expected.replace('-', "_"));
    if other { sibling(&path, &expected) } else { Ok(path) }
}

/// The file `name` beside `path`, which names another binary's file.
fn sibling(path: &Path, name: &str) -> Result<PathBuf, Rejection> {
    let sibling = path.with_file_name(name);
    check(Some(sibling.as_os_str())).map_err(|_| Rejection::OtherBinary)?;
    Ok(sibling)
}

fn check(value: Option<&OsStr>) -> Result<(), Rejection> {
    let value = value.ok_or(Rejection::NotSet)?;
    if value.is_empty() {
        return Err(Rejection::Empty);
    }
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(Rejection::Relative);
    }
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(_) => Err(Rejection::NotAFile),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(Rejection::Missing),
        Err(error) => Err(Rejection::Inaccessible(error.kind())),
    }
}

/// The error inside the [`io::Error`] that [`run`] returns when a stream passes its limit. Read it
/// with [`io::Error::get_ref`] and `downcast_ref`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimitExceeded {
    /// The stream that passed the limit.
    pub stream: Stream,
    /// The limit in bytes.
    pub limit: usize,
}

impl fmt::Display for OutputLimitExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the child wrote more than {} bytes to {}", self.limit, self.stream)
    }
}

impl Error for OutputLimitExceeded {}

/// Runs the program at `path` with `args` and returns its exit status, stdout and stderr.
///
/// The child inherits the test's environment with each `(name, value)` pair of `env` set on top;
/// a later pair for the same name replaces an earlier one. The test's own environment is not
/// changed. stdin is connected to nothing, so a child that reads it sees the end at once.
///
/// stdout and stderr are read at the same time, each into at most `max_output` bytes
/// ([`DEFAULT_MAX_OUTPUT`] is the usual value). A non-zero exit status is returned in the
/// [`Output`], not as an error.
///
/// # Errors
///
/// - The program could not be started; the error keeps the kind of the underlying error and names
///   `path`.
/// - stdout or stderr passed `max_output` bytes: the error's kind is [`io::ErrorKind::Other`] and
///   it holds an [`OutputLimitExceeded`]. The child has been stopped and waited for.
/// - Reading a stream or waiting for the child failed. The child has been stopped and waited for.
///   On Windows this is also the error when no pipe-reader slot came free, and then the program
///   was not started.
/// - A thread to read stdout or stderr could not be started; the error keeps the kind of the
///   underlying error.
/// - The child could not be waited for after it was stopped: the error's kind is
///   [`io::ErrorKind::Other`], and its message names the first failure and the failed wait.
///
/// `run` has no time limit. A child that never exits, or that leaves a process running with its
/// output streams open, keeps `run` waiting.
pub fn run(path: &Path, args: &[OsString], env: &[(OsString, OsString)], max_output: usize) -> io::Result<Output> {
    let mut cmd = Command::new(path);
    cmd.args(args).envs(env.iter().map(|(name, value)| (name, value)));
    let limits = RunLimits { max_output_bytes: max_output, timeout: None };
    process::run(cmd, limits, &mut Observed::default()).map_err(|error| match error {
        RunError::Start(error) => io::Error::new(error.kind(), format!("could not start {}: {error}", path.display())),
        RunError::OutputLimit { stream, limit } => io::Error::other(OutputLimitExceeded { stream, limit }),
        RunError::Read(error) => error,
        RunError::ReaderThread(error) => {
            io::Error::new(error.kind(), format!("could not start a thread to read the output of {}: {error}", path.display()))
        }
        error @ RunError::Unreaped { .. } => io::Error::other(error),
        // Neither can happen without a timeout.
        error @ (RunError::InvalidTimeout(_) | RunError::Timeout(_)) => io::Error::other(error),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With environment names read without regard to case, as on Windows, the alias nextest sets
    /// for `cli-tool` replaces the exact variable of `CLI_tool`. The runtime Cargo variable is read
    /// first, so `CLI_tool` still finds its own file.
    #[test]
    fn case_folded_nextest_alias_does_not_shadow_the_cargo_variable() {
        let dir = tempfile::tempdir_in(std::path::absolute(std::env::temp_dir()).unwrap()).unwrap();
        let upper = dir.path().join("CLI_tool.exe");
        let hyphen = dir.path().join("cli-tool.exe");
        std::fs::write(&upper, b"").unwrap();
        std::fs::write(&hyphen, b"").unwrap();
        // nextest sets `CLI_tool` first, then the `cli_tool` alias of `cli-tool`, which replaces it.
        let vars = [
            ("NEXTEST_BIN_EXE_cli_tool".to_ascii_uppercase(), hyphen.clone()),
            ("CARGO_BIN_EXE_CLI_tool".to_ascii_uppercase(), upper.clone()),
            ("CARGO_BIN_EXE_cli-tool".to_ascii_uppercase(), hyphen.clone()),
        ];
        let lookup = |name: &str| vars.iter().find(|(k, _)| *k == name.to_ascii_uppercase()).map(|(_, v)| v.clone().into_os_string());
        let got = resolve_ordered("CLI_tool", None, lookup, true);
        assert_eq!(got, Ok(upper));
    }

    #[test]
    fn a_case_folded_nextest_alias_locates_the_extracted_sibling() {
        let dir = tempfile::tempdir_in(std::path::absolute(std::env::temp_dir()).unwrap()).unwrap();
        let upper = dir.path().join("CLI_tool.exe");
        let hyphen = dir.path().join("cli-tool.exe");
        std::fs::write(&upper, b"").unwrap();
        std::fs::write(&hyphen, b"").unwrap();
        let build = dir.path().join("unavailable-build-machine").join("CLI_tool.exe");
        let lookup = |name: &str| name.eq_ignore_ascii_case("NEXTEST_BIN_EXE_CLI_TOOL").then(|| hyphen.clone().into_os_string());

        assert_eq!(resolve_ordered("CLI_tool", build.to_str(), lookup, true), Ok(upper));
    }

    /// nextest 0.9.113 to 0.9.129 set the alias and no runtime Cargo variable. The replaced exact
    /// variable names `cli-tool`'s file, so it is passed over and the compile-time path is used.
    #[test]
    fn case_folded_nextest_alias_without_the_cargo_variable_is_passed_over() {
        let dir = tempfile::tempdir_in(std::path::absolute(std::env::temp_dir()).unwrap()).unwrap();
        let build = dir.path().join("build");
        std::fs::create_dir(&build).unwrap();
        let upper = build.join("CLI_tool.exe");
        let hyphen = dir.path().join("cli-tool.exe");
        std::fs::write(&upper, b"").unwrap();
        std::fs::write(&hyphen, b"").unwrap();
        let lookup = |name: &str| name.eq_ignore_ascii_case("NEXTEST_BIN_EXE_CLI_TOOL").then(|| hyphen.clone().into_os_string());
        let got = resolve_ordered("CLI_tool", upper.to_str(), lookup, true);
        assert_eq!(got, Ok(upper));
    }
}
