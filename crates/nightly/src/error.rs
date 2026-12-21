use std::fmt;
use std::io;
use std::path::PathBuf;

/// Errors returned while resolving, parsing, or validating a Craft nightly profile.
#[derive(Debug)]
pub enum ProfileError {
    /// The application identifier is empty or contains invalid path characters.
    InvalidAppId(String),
    /// Could not determine the user's home or local application data directory.
    MissingHomeDirectory,
    /// A required OS directory was unavailable when establishing stable storage boundaries.
    MissingStableBoundary(&'static str),
    /// A configured OS directory was not absolute or contained parent traversal.
    InvalidStableBoundary(&'static str),
    /// Nightly launch flags (`--launch-profile` or `--profile-root`) were passed to a stable build.
    NightlyFlagsInStableBuild,
    /// The app's profile-root override environment variable was set in a stable build.
    ProfileRootEnvInStableBuild(&'static str),
    /// Both CLI `--launch-profile`/`--profile-root` and the profile-root env var were supplied.
    ConflictingProfileOverrides(&'static str),
    /// A required value was missing after a nightly CLI flag.
    MissingFlagValue(&'static str),
    /// A nightly CLI flag was specified more than once.
    DuplicateFlag(&'static str),
    /// Only one of `--launch-profile` or `--profile-root` was provided.
    IncompleteLaunchFlags(&'static str),
    /// `--launch-profile` was given an unsupported contract value.
    UnsupportedLaunchProfile(String),
    /// Nightly launch flags appeared after user arguments.
    MisplacedNightlyFlag(String),
    /// The profile root path is empty.
    EmptyProfileRoot,
    /// The profile root path is not absolute.
    RelativeProfileRoot(PathBuf),
    /// The profile root path contains a parent-directory (`..`) segment.
    ParentTraversalInProfileRoot(PathBuf),
    /// The profile root path points to a filesystem root.
    FilesystemRootProfile(PathBuf),
    /// A forbidden environment variable is set while launching a nightly build.
    ForbiddenEnvVar(&'static str),
    /// `FLATPAK_ID` is set to a value that does not match the app's nightly Flatpak ID.
    MismatchedFlatpakId { actual: String, expected: String },
    /// A portable-mode marker was found beside an application executable or bundle, or where a
    /// `PortableLayoutPolicy` treats a marker as sufficient (in the profile root, an ancestor, or
    /// the parent of a named portable-data directory) without an executable beside it.
    PortableModeUnsupported { marker: &'static str, path: PathBuf },
    /// A path component of the profile root is a symlink.
    SymlinkInProfilePath(PathBuf),
    /// A path component of the profile root exists and is not a directory.
    NotADirectory(PathBuf),
    /// The profile root overlaps a forbidden directory (stable data, install dir, extra root, or a
    /// portable-data directory reserved by a `PortableLayoutPolicy`).
    ForbiddenRootOverlap { profile_root: PathBuf, forbidden_root: PathBuf },
    /// A symlink was found inside the profile root.
    SymlinkEntry(PathBuf),
    /// An entry required to be a directory is not a directory.
    ExpectedDirectoryEntry(PathBuf),
    /// A canonicalized entry resolved outside the canonical profile root.
    PathEscape { path: PathBuf, root: PathBuf },
    /// A regular file inside the profile root has more than one hard link.
    HardlinkedEntry { path: PathBuf, nlink: u64 },
    /// An unsupported filesystem entry type (such as a FIFO or socket) was found.
    UnsupportedEntryType(PathBuf),
    /// Recursive profile validation exceeded the maximum directory depth.
    MaxDepthExceeded { path: PathBuf, max_depth: usize },
    /// The profile root directory is not writable.
    NotWritable { path: PathBuf, source: io::Error },
    /// A process-wide profile was already installed with a different value.
    AlreadyInitialized,
    /// An underlying filesystem I/O error occurred.
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAppId(id) => write!(f, "invalid Craft app id for nightly profile: {id:?}"),
            Self::MissingHomeDirectory => write!(f, "unable to resolve user home or local data directory for nightly profile"),
            Self::MissingStableBoundary(var) => write!(f, "unable to establish the stable `{var}` directory boundary"),
            Self::InvalidStableBoundary(var) => write!(f, "stable `{var}` must be an absolute path with no parent traversal"),
            Self::NightlyFlagsInStableBuild => write!(f, "nightly launch flags are not permitted in a stable build"),
            Self::ProfileRootEnvInStableBuild(var) => write!(f, "profile root environment variable `{var}` is not permitted in a stable build"),
            Self::ConflictingProfileOverrides(var) => {
                write!(f, "cannot combine `--launch-profile`/`--profile-root` with environment variable `{var}`")
            }
            Self::MissingFlagValue(flag) => write!(f, "missing value after `{flag}`"),
            Self::DuplicateFlag(flag) => write!(f, "duplicate nightly launch flag `{flag}`"),
            Self::IncompleteLaunchFlags(missing) => write!(f, "incomplete nightly launch flags: missing `{missing}`"),
            Self::UnsupportedLaunchProfile(value) => write!(f, "unsupported `--launch-profile` contract `{value}`"),
            Self::MisplacedNightlyFlag(flag) => write!(f, "nightly launch flag `{flag}` must appear before user arguments"),
            Self::EmptyProfileRoot => write!(f, "nightly profile root path must not be empty"),
            Self::RelativeProfileRoot(path) => write!(f, "nightly profile root must be an absolute path: {}", path.display()),
            Self::ParentTraversalInProfileRoot(path) => {
                write!(f, "nightly profile root must not contain `..`: {}", path.display())
            }
            Self::FilesystemRootProfile(path) => write!(f, "nightly profile root must not be a filesystem root: {}", path.display()),
            Self::ForbiddenEnvVar(var) => write!(f, "environment variable `{var}` is forbidden in nightly builds"),
            Self::MismatchedFlatpakId { actual, expected } => {
                write!(f, "FLATPAK_ID `{actual}` does not match expected nightly Flatpak ID `{expected}`")
            }
            Self::PortableModeUnsupported { marker, path } => {
                write!(f, "portable marker `{marker}` at {} is not supported in nightly builds", path.display())
            }
            Self::SymlinkInProfilePath(path) => write!(f, "symlink component in nightly profile path is not allowed: {}", path.display()),
            Self::NotADirectory(path) => write!(f, "nightly profile path component is not a directory: {}", path.display()),
            Self::ForbiddenRootOverlap { profile_root, forbidden_root } => {
                write!(f, "nightly profile root {} overlaps forbidden directory {}", profile_root.display(), forbidden_root.display())
            }
            Self::SymlinkEntry(path) => write!(f, "symlink inside nightly profile root is not allowed: {}", path.display()),
            Self::ExpectedDirectoryEntry(path) => write!(f, "expected directory entry inside nightly profile root: {}", path.display()),
            Self::PathEscape { path, root } => {
                write!(f, "entry {} resolved outside nightly profile root {}", path.display(), root.display())
            }
            Self::HardlinkedEntry { path, nlink } => {
                write!(f, "regular file {} has {nlink} hard links (expected 1)", path.display())
            }
            Self::UnsupportedEntryType(path) => write!(f, "unsupported filesystem entry type in nightly profile: {}", path.display()),
            Self::MaxDepthExceeded { path, max_depth } => {
                write!(f, "nightly profile directory depth exceeded {max_depth} at {}", path.display())
            }
            Self::NotWritable { path, source } => write!(f, "nightly profile root {} is not writable: {source}", path.display()),
            Self::AlreadyInitialized => write!(f, "craft-nightly profile has already been initialized with a different profile"),
            Self::Io { path, source } => write!(f, "filesystem error at {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for ProfileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NotWritable { source, .. } | Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
