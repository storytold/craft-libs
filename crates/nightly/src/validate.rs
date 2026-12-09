use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::env::{Env, SystemEnv};
use crate::error::ProfileError;

#[cfg(not(target_os = "windows"))]
use crate::protocol::nightly_flatpak_id;

const MAX_WALK_DEPTH: usize = 64;
static PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Application-specific isolation specification used to validate a nightly profile root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppProfileSpec {
    /// Canonical lowercase app identifier (for example `"photocraft"` or `"craft-anything"`).
    pub app_id: &'static str,
    /// Human-readable application name (for example `"PhotoCraft"`).
    pub display_name: &'static str,
    /// Directory names used by the stable build under OS config/data/cache directories.
    pub stable_dir_names: &'static [&'static str],
    /// Reverse-DNS package identifier used by the stable build.
    pub stable_package_id: &'static str,
    /// Reverse-DNS package identifier used by the nightly build.
    pub nightly_package_id: &'static str,
    /// Optional environment variable name allowing explicit profile-root overrides in nightly builds.
    pub profile_root_env: Option<&'static str>,
    /// Environment variables that must not be set when launching a nightly build.
    pub forbidden_env_vars: &'static [&'static str],
    /// Filenames next to the executable that indicate portable mode (disallowed in nightly).
    pub portable_markers: &'static [&'static str],
    /// Top-level entries inside the profile root that, if present, must be directories.
    pub folder_only_entries: &'static [&'static str],
    /// Additional directories that the profile root must not overlap.
    pub extra_forbidden_roots: Vec<PathBuf>,
}

/// Validates the security fence for `root` against `spec`, creates and hardens the profile
/// directory (`0o700` on Unix), verifies recursive containment, and probes writability.
///
/// Returns the canonicalized profile root path on success.
pub fn validate_and_prepare_root(root: &Path, spec: &AppProfileSpec) -> Result<PathBuf, ProfileError> {
    let exe_path = std::env::current_exe().ok();
    validate_and_prepare_root_with(root, spec, &SystemEnv, exe_path.as_deref())
}

pub(crate) fn validate_and_prepare_root_with(
    root: &Path,
    spec: &AppProfileSpec,
    env: &dyn Env,
    exe_path: Option<&Path>,
) -> Result<PathBuf, ProfileError> {
    validate_lexical_path(root)?;
    check_environment(spec, env)?;
    check_portable_markers(spec, exe_path)?;
    check_no_symlink_components(root)?;

    let forbidden_roots = collect_forbidden_roots(spec, env, exe_path)?;
    check_forbidden_overlaps(root, &forbidden_roots)?;

    let canonical = create_and_harden_root(root)?;
    check_no_symlink_components(root)?;
    check_forbidden_overlaps(&canonical, &forbidden_roots)?;
    check_folder_only_entries(&canonical, spec.folder_only_entries)?;
    validate_tree_contents(&canonical, spec.folder_only_entries)?;
    probe_writability(&canonical)?;

    Ok(canonical)
}

fn validate_lexical_path(root: &Path) -> Result<(), ProfileError> {
    if root.as_os_str().is_empty() {
        return Err(ProfileError::EmptyProfileRoot);
    }
    if !root.is_absolute() {
        return Err(ProfileError::RelativeProfileRoot(root.to_path_buf()));
    }

    let mut has_normal = false;
    for component in root.components() {
        match component {
            Component::ParentDir => return Err(ProfileError::ParentTraversalInProfileRoot(root.to_path_buf())),
            Component::Normal(_) => has_normal = true,
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
        }
    }

    if !has_normal || root.parent().is_none() {
        return Err(ProfileError::FilesystemRootProfile(root.to_path_buf()));
    }
    Ok(())
}

fn check_environment(spec: &AppProfileSpec, env: &dyn Env) -> Result<(), ProfileError> {
    for &var in spec.forbidden_env_vars {
        if env.var_os(var).is_some() {
            return Err(ProfileError::ForbiddenEnvVar(var));
        }
    }

    #[cfg(not(target_os = "windows"))]
    if let Some(actual) = env.var_os("FLATPAK_ID") {
        let expected = nightly_flatpak_id(spec.app_id);
        if actual.to_str() != Some(expected.as_str()) {
            return Err(ProfileError::MismatchedFlatpakId { actual: actual.to_string_lossy().into_owned(), expected });
        }
    }

    Ok(())
}

fn check_portable_markers(spec: &AppProfileSpec, exe_path: Option<&Path>) -> Result<(), ProfileError> {
    let Some(exe_dir) = exe_path.and_then(Path::parent) else {
        return Ok(());
    };
    for &marker in spec.portable_markers {
        if marker.is_empty() {
            continue;
        }
        let candidate = exe_dir.join(marker);
        if candidate.exists() {
            return Err(ProfileError::PortableModeUnsupported { marker, path: candidate });
        }
    }
    Ok(())
}

fn check_no_symlink_components(root: &Path) -> Result<(), ProfileError> {
    let mut current = PathBuf::new();
    for component in root.components() {
        current.push(component.as_os_str());
        if !matches!(component, Component::Normal(_)) {
            continue;
        }
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if is_alias(&meta) {
                    return Err(ProfileError::SymlinkInProfilePath(current));
                }
                if !meta.is_dir() {
                    return Err(ProfileError::NotADirectory(current));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => break,
            Err(err) => return Err(ProfileError::Io { path: current, source: err }),
        }
    }
    Ok(())
}

fn collect_forbidden_roots(spec: &AppProfileSpec, env: &dyn Env, exe_path: Option<&Path>) -> Result<Vec<PathBuf>, ProfileError> {
    let mut forbidden = Vec::new();
    let bases = stable_os_base_dirs(env)?;
    for base in &bases {
        for &name in spec.stable_dir_names {
            if !name.is_empty() {
                forbidden.push(base.join(name));
            }
        }
        if !spec.stable_package_id.is_empty() {
            forbidden.push(base.join(spec.stable_package_id));
        }
    }

    if let Some(exe) = exe_path {
        if let Some(parent) = exe.parent() {
            forbidden.push(parent.to_path_buf());
        }
        for ancestor in exe.ancestors() {
            if ancestor.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("app")) {
                forbidden.push(ancestor.to_path_buf());
            }
        }
    }

    forbidden.extend(spec.extra_forbidden_roots.iter().cloned());
    Ok(forbidden)
}

/// Missing optional settings use the platform defaults, but an explicit nonempty setting
/// must resolve to an absolute directory boundary rather than being silently dropped.
#[cfg(any(unix, windows))]
fn configured_boundary(env: &dyn Env, key: &'static str) -> Result<Option<PathBuf>, ProfileError> {
    let Some(value) = env.var_os(key).filter(|v| !v.is_empty()) else { return Ok(None) };
    let path = PathBuf::from(value);
    if !path.is_absolute() || path.components().any(|part| matches!(part, Component::ParentDir)) {
        return Err(ProfileError::InvalidStableBoundary(key));
    }
    Ok(Some(path))
}

#[cfg(any(unix, windows))]
fn required_boundary(env: &dyn Env, key: &'static str) -> Result<PathBuf, ProfileError> {
    configured_boundary(env, key)?.ok_or(ProfileError::MissingStableBoundary(key))
}

fn stable_os_base_dirs(env: &dyn Env) -> Result<Vec<PathBuf>, ProfileError> {
    let mut bases = Vec::new();

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for key in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"] {
            if let Some(dir) = configured_boundary(env, key)? {
                bases.push(dir);
            }
        }
        let home = required_boundary(env, "HOME")?;
        bases.push(home.join(".config"));
        bases.push(home.join(".local").join("share"));
        bases.push(home.join(".cache"));
        bases.push(home.join(".local").join("state"));
    }

    #[cfg(target_os = "macos")]
    {
        let library = required_boundary(env, "HOME")?.join("Library");
        bases.push(library.join("Application Support"));
        bases.push(library.join("Caches"));
        bases.push(library.join("Preferences"));
    }

    #[cfg(target_os = "windows")]
    {
        for key in ["APPDATA", "LOCALAPPDATA"] {
            bases.push(required_boundary(env, key)?);
        }
        // App specifications also use these configured roots for installed applications.
        for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            let _ = configured_boundary(env, key)?;
        }
        if let Some(profile) = configured_boundary(env, "USERPROFILE")? {
            let app_data = profile.join("AppData");
            bases.push(app_data.join("Roaming"));
            bases.push(app_data.join("Local"));
        }
    }

    #[cfg(not(any(unix, target_os = "windows")))]
    let _ = env;

    Ok(bases)
}

fn check_forbidden_overlaps(candidate: &Path, forbidden_roots: &[PathBuf]) -> Result<(), ProfileError> {
    let norm_candidate = normalize_for_overlap(candidate);
    for forbidden in forbidden_roots {
        if forbidden.as_os_str().is_empty() {
            continue;
        }
        let norm_forbidden = normalize_for_overlap(forbidden);
        if paths_overlap(&norm_candidate, &norm_forbidden) {
            return Err(ProfileError::ForbiddenRootOverlap { profile_root: candidate.to_path_buf(), forbidden_root: forbidden.clone() });
        }
    }
    Ok(())
}

fn normalize_for_overlap(path: &Path) -> PathBuf {
    let resolved = resolve_existing_prefix(path);
    #[cfg(target_os = "windows")]
    {
        normalize_windows_comparison_path(&resolved)
    }
    #[cfg(target_os = "macos")]
    {
        // Conservatively compare case-insensitively even on case-sensitive volumes.
        PathBuf::from(resolved.to_string_lossy().to_lowercase())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        resolved
    }
}

fn resolve_existing_prefix(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    let mut suffix = Vec::new();
    let mut cursor = path;
    while let Some(parent) = cursor.parent() {
        if let Some(name) = cursor.file_name() {
            suffix.push(name.to_os_string());
        }
        if let Ok(mut canonical) = fs::canonicalize(parent) {
            for part in suffix.into_iter().rev() {
                canonical.push(part);
            }
            return canonical;
        }
        cursor = parent;
    }
    path.to_path_buf()
}

#[cfg(target_os = "windows")]
fn normalize_windows_comparison_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.into_owned()
    };
    PathBuf::from(stripped.to_lowercase())
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn create_and_harden_root(root: &Path) -> Result<PathBuf, ProfileError> {
    fs::create_dir_all(root).map_err(|source| ProfileError::Io { path: root.to_path_buf(), source })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o700);
        fs::set_permissions(root, perms).map_err(|source| ProfileError::Io { path: root.to_path_buf(), source })?;
    }

    let meta = fs::symlink_metadata(root).map_err(|source| ProfileError::Io { path: root.to_path_buf(), source })?;
    if is_alias(&meta) {
        return Err(ProfileError::SymlinkInProfilePath(root.to_path_buf()));
    }
    if !meta.is_dir() {
        return Err(ProfileError::NotADirectory(root.to_path_buf()));
    }

    fs::canonicalize(root).map_err(|source| ProfileError::Io { path: root.to_path_buf(), source })
}

fn check_folder_only_entries(canonical: &Path, folder_only_entries: &[&str]) -> Result<(), ProfileError> {
    for &entry in folder_only_entries {
        if entry.is_empty() {
            continue;
        }
        let path = canonical.join(entry);
        match fs::symlink_metadata(&path) {
            Ok(meta) if is_alias(&meta) => return Err(ProfileError::SymlinkEntry(path)),
            Ok(meta) if !meta.is_dir() => return Err(ProfileError::ExpectedDirectoryEntry(path)),
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(ProfileError::Io { path, source }),
        }
    }
    Ok(())
}

const SINGLE_INSTANCE_DIR: &str = "single-instance";

/// The top-level folder for disposable, regenerable data. A spec that lists it in
/// `folder_only_entries` lets its files be hard-linked to each other (see [`CacheLinks`]).
const CACHE_DIR: &str = "Caches";

fn validate_tree_contents(canonical: &Path, folder_only_entries: &[&str]) -> Result<(), ProfileError> {
    let mut stack = vec![(canonical.to_path_buf(), 0usize)];
    let mut cache_links = CacheLinks::default();
    while let Some((dir, depth)) = stack.pop() {
        let entries = fs::read_dir(&dir).map_err(|source| ProfileError::Io { path: dir.clone(), source })?;
        for entry_res in entries {
            let entry = entry_res.map_err(|source| ProfileError::Io { path: dir.clone(), source })?;
            validate_tree_entry(canonical, entry.path(), depth, folder_only_entries, &mut stack, &mut cache_links)?;
        }
    }
    cache_links.finish()
}

/// What a regular file's link count says about it: which file it is on its volume, and how many
/// directory entries (links) name it.
#[derive(Clone, Copy)]
struct FileLinks {
    /// Volume and file number: equal for every link to one file.
    id: (u64, u64),
    nlink: u64,
}

/// The hard-linked files met inside the profile's cache folder.
///
/// A file with more than one link is refused anywhere in the profile, because the other links
/// could be outside it: nightly would then write through to a file that belongs to something
/// else, such as the stable build's data. A cache folder is the one place an app links its own
/// files to each other (a cache serving one entry under a second key). A linked file there is
/// accepted only once every one of its links has been met inside that folder: the number of
/// entries found for it must equal its link count, so no link is left anywhere else.
#[derive(Default)]
struct CacheLinks {
    files: HashMap<(u64, u64), CacheLink>,
}

struct CacheLink {
    /// The first link met (named in the error).
    path: PathBuf,
    nlink: u64,
    /// Links met inside the cache folder.
    seen: u64,
    /// Whether a later visit reported another link count: a link was made or removed meanwhile.
    changed: bool,
}

impl CacheLinks {
    fn record(&mut self, path: &Path, links: FileLinks) {
        let link = self.files.entry(links.id).or_insert_with(|| CacheLink { path: path.to_path_buf(), nlink: links.nlink, seen: 0, changed: false });
        link.changed |= link.nlink != links.nlink;
        link.seen += 1;
    }

    /// Refuses the first file (by path, so the error is the same on every run) that has a link
    /// outside the cache folder.
    fn finish(self) -> Result<(), ProfileError> {
        match self.files.into_values().filter(|link| link.changed || link.seen != link.nlink).min_by(|a, b| a.path.cmp(&b.path)) {
            Some(link) => Err(ProfileError::HardlinkedEntry { path: link.path, nlink: link.nlink }),
            None => Ok(()),
        }
    }
}

/// Whether `path` is inside the cache folder of a profile whose spec declares it.
fn is_cache_path(canonical: &Path, path: &Path, folder_only_entries: &[&str]) -> bool {
    folder_only_entries.contains(&CACHE_DIR)
        && path
            .strip_prefix(canonical)
            .ok()
            .and_then(|rel| rel.components().next())
            .is_some_and(|first| first == Component::Normal(OsStr::new(CACHE_DIR)))
}

/// A regular file has one link, unless it is in the cache folder and all its links are too.
fn check_file_links(
    canonical: &Path,
    path: &Path,
    meta: &fs::Metadata,
    folder_only_entries: &[&str],
    cache_links: &mut CacheLinks,
) -> Result<(), ProfileError> {
    let links = regular_file_links(path, meta)?;
    if links.nlink == 1 {
        return Ok(());
    }
    if is_cache_path(canonical, path, folder_only_entries) {
        // (judged once the whole folder is read: `CacheLinks::finish`)
        cache_links.record(path, links);
        return Ok(());
    }
    Err(ProfileError::HardlinkedEntry { path: path.to_path_buf(), nlink: links.nlink })
}

fn validate_tree_entry(
    canonical: &Path,
    path: PathBuf,
    depth: usize,
    folder_only_entries: &[&str],
    stack: &mut Vec<(PathBuf, usize)>,
    cache_links: &mut CacheLinks,
) -> Result<(), ProfileError> {
    let meta = fs::symlink_metadata(&path).map_err(|source| ProfileError::Io { path: path.clone(), source })?;
    if is_allowed_single_instance_socket(canonical, &path, &meta, folder_only_entries)? {
        return Ok(());
    }
    let file_type = meta.file_type();
    if is_alias(&meta) {
        return Err(ProfileError::SymlinkEntry(path));
    }

    let entry_canonical = fs::canonicalize(&path).map_err(|source| ProfileError::Io { path: path.clone(), source })?;
    if !entry_canonical.starts_with(canonical) {
        return Err(ProfileError::PathEscape { path, root: canonical.to_path_buf() });
    }

    if file_type.is_dir() {
        if depth >= MAX_WALK_DEPTH {
            return Err(ProfileError::MaxDepthExceeded { path, max_depth: MAX_WALK_DEPTH });
        }
        stack.push((entry_canonical, depth + 1));
    } else if file_type.is_file() {
        check_file_links(canonical, &path, &meta, folder_only_entries, cache_links)?;
    } else {
        return Err(ProfileError::UnsupportedEntryType(path));
    }
    Ok(())
}

fn is_single_instance_socket_path(canonical: &Path, path: &Path, folder_only_entries: &[&str]) -> bool {
    if !folder_only_entries.contains(&SINGLE_INSTANCE_DIR) {
        return false;
    }
    if path.parent() != Some(canonical.join(SINGLE_INSTANCE_DIR).as_path()) {
        return false;
    }
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.ends_with(".sock") && name.len() > ".sock".len())
}

#[cfg(unix)]
fn is_allowed_single_instance_socket(canonical: &Path, path: &Path, meta: &fs::Metadata, folder_only_entries: &[&str]) -> Result<bool, ProfileError> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    if !is_single_instance_socket_path(canonical, path, folder_only_entries) {
        return Ok(false);
    }
    if !meta.file_type().is_socket() || meta.file_type().is_symlink() {
        return Ok(false);
    }
    let nlink = meta.nlink();
    if nlink != 1 {
        return Err(ProfileError::HardlinkedEntry { path: path.to_path_buf(), nlink });
    }
    let entry_canonical = fs::canonicalize(path).map_err(|source| ProfileError::Io { path: path.to_path_buf(), source })?;
    if !entry_canonical.starts_with(canonical) {
        return Err(ProfileError::PathEscape { path: path.to_path_buf(), root: canonical.to_path_buf() });
    }
    Ok(true)
}

#[cfg(windows)]
fn is_allowed_single_instance_socket(canonical: &Path, path: &Path, meta: &fs::Metadata, folder_only_entries: &[&str]) -> Result<bool, ProfileError> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const ERROR_CANT_ACCESS_FILE: i32 = 1920;

    if !is_single_instance_socket_path(canonical, path, folder_only_entries) {
        return Ok(false);
    }
    let attrs = meta.file_attributes();
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0
        || attrs & FILE_ATTRIBUTE_DIRECTORY != 0
        || meta.file_type().is_symlink()
        || meta.file_size() != 0
        || fs::read_link(path).is_ok()
    {
        return Ok(false);
    }
    // AF_UNIX sockets on NTFS are non-filesystem reparse points: opening them without
    // FILE_FLAG_OPEN_REPARSE_POINT fails with ERROR_CANT_ACCESS_FILE (1920), and
    // Winsock's afunix.sys verifies IO_REPARSE_TAG_AF_UNIX (returning Ok for a live
    // listener or ConnectionRefused for a stale socket, and rejecting other reparse
    // tags such as IO_REPARSE_TAG_APPEXECLINK).
    match OpenOptions::new().read(true).open(path) {
        Err(err) if err.raw_os_error() == Some(ERROR_CANT_ACCESS_FILE) => {}
        _ => return Ok(false),
    }
    match uds_windows::UnixStream::connect(path) {
        Ok(stream) => drop(stream),
        Err(err) if err.kind() == io::ErrorKind::ConnectionRefused => {}
        Err(_) => return Ok(false),
    }
    let info = windows_reparse_file_info(path)?;
    if !info.dwFileAttributes.has(winsafe::co::FILE_ATTRIBUTE::REPARSE_POINT) || info.dwFileAttributes.has(winsafe::co::FILE_ATTRIBUTE::DIRECTORY) {
        return Ok(false);
    }
    let nlink = u64::from(info.nNumberOfLinks);
    if nlink != 1 {
        return Err(ProfileError::HardlinkedEntry { path: path.to_path_buf(), nlink });
    }
    Ok(true)
}

#[cfg(not(any(unix, windows)))]
fn is_allowed_single_instance_socket(
    _canonical: &Path,
    _path: &Path,
    _meta: &fs::Metadata,
    _folder_only_entries: &[&str],
) -> Result<bool, ProfileError> {
    Ok(false)
}

#[cfg(unix)]
fn regular_file_links(_path: &Path, meta: &fs::Metadata) -> Result<FileLinks, ProfileError> {
    use std::os::unix::fs::MetadataExt;
    Ok(FileLinks { id: (meta.dev(), meta.ino()), nlink: meta.nlink() })
}

#[cfg(windows)]
fn windows_reparse_file_info(path: &Path) -> Result<winsafe::BY_HANDLE_FILE_INFORMATION, ProfileError> {
    use winsafe::{HFILE, co};
    let text = path.to_str().ok_or_else(|| ProfileError::Io {
        path: path.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidData, "non-textual Windows path"),
    })?;
    let to_io = |error: winsafe::co::ERROR| ProfileError::Io { path: path.to_path_buf(), source: io::Error::other(error.to_string()) };
    let (handle, _) = HFILE::CreateFile(
        text,
        // Zero desired access queries file metadata without requiring content read permission.
        co::GENERIC::default(),
        Some(co::FILE_SHARE::READ | co::FILE_SHARE::WRITE | co::FILE_SHARE::DELETE),
        None,
        co::DISPOSITION::OPEN_EXISTING,
        co::FILE_ATTRIBUTE::NORMAL,
        Some(co::FILE_FLAG::OPEN_REPARSE_POINT),
        None,
        None,
    )
    .map_err(to_io)?;
    handle.GetFileInformationByHandle().map_err(to_io)
}

#[cfg(windows)]
fn regular_file_links(path: &Path, _meta: &fs::Metadata) -> Result<FileLinks, ProfileError> {
    let info = windows_reparse_file_info(path)?;
    if info.dwFileAttributes.has(winsafe::co::FILE_ATTRIBUTE::REPARSE_POINT) {
        return Err(ProfileError::SymlinkEntry(path.to_path_buf()));
    }
    Ok(FileLinks { id: (u64::from(info.dwVolumeSerialNumber), info.nFileIndex()), nlink: u64::from(info.nNumberOfLinks) })
}

#[cfg(not(any(unix, windows)))]
fn regular_file_links(path: &Path, _meta: &fs::Metadata) -> Result<FileLinks, ProfileError> {
    Err(ProfileError::UnsupportedEntryType(path.to_path_buf()))
}

fn is_alias(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // All reparse points, including junctions, are outside the supported profile contract.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn probe_writability(canonical: &Path) -> Result<(), ProfileError> {
    let seq = PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let probe_name = format!(".craft-nightly-probe-{}-{seq}-{nanos}", std::process::id());
    let probe_path = canonical.join(probe_name);

    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_path)
        .map_err(|source| ProfileError::NotWritable { path: canonical.to_path_buf(), source })?;
    drop(file);
    fs::remove_file(&probe_path).map_err(|source| ProfileError::NotWritable { path: canonical.to_path_buf(), source })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::env::TestEnv;
    use crate::error::ProfileError;
    use crate::validate::{AppProfileSpec, validate_and_prepare_root_with};
    #[cfg(any(unix, windows))]
    use crate::validate::{configured_boundary, required_boundary, stable_os_base_dirs};

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
            let id = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("craft-nightly-test-{label}-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        #[cfg(any(unix, windows))]
        fn new_short(label: &str) -> Self {
            // A Unix socket's sun_path holds 104 bytes on macOS and 108 on Windows. /tmp stays well under that limit.
            #[cfg(unix)]
            let base = fs::canonicalize(Path::new("/tmp")).unwrap_or_else(|_| PathBuf::from("/tmp"));
            // Not canonicalised: that adds the `\\?\` prefix to the path the test binds.
            #[cfg(windows)]
            let base = std::env::temp_dir();
            let id = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("cn-{label}-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).expect("create short temp test dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn test_spec(extra_forbidden: Vec<PathBuf>) -> AppProfileSpec {
        AppProfileSpec {
            app_id: "photocraft",
            display_name: "PhotoCraft",
            stable_dir_names: &["photocraft", "PhotoCraft"],
            stable_package_id: "ai.storyteller.photocraft",
            nightly_package_id: "ai.storyteller.photocraft.nightly",
            profile_root_env: Some("PHOTOCRAFT_PROFILE_ROOT"),
            forbidden_env_vars: &["PHOTOCRAFT_CONFIG_DIR"],
            portable_markers: &["portable.marker"],
            folder_only_entries: &["config"],
            extra_forbidden_roots: extra_forbidden,
        }
    }

    fn test_env_with_home(home: &Path) -> TestEnv {
        #[cfg(target_os = "windows")]
        {
            TestEnv::new()
                .with_var("USERPROFILE", home)
                .with_var("APPDATA", home.join("AppData").join("Roaming"))
                .with_var("LOCALAPPDATA", home.join("AppData").join("Local"))
        }
        #[cfg(not(target_os = "windows"))]
        {
            TestEnv::new().with_var("HOME", home)
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn stable_boundary_environment_lookup_distinguishes_required_and_optional() {
        let tmp = TempDir::new("stable-boundaries");
        let configured = tmp.path().join("base");
        let env = TestEnv::new().with_var("BASE", &configured);
        assert_eq!(required_boundary(&env, "BASE").expect("configured base"), configured);
        assert_eq!(configured_boundary(&env, "OPTIONAL").expect("unset optional base"), None);
        assert!(matches!(required_boundary(&env, "REQUIRED"), Err(ProfileError::MissingStableBoundary("REQUIRED"))));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn platform_storage_boundary_defaults_are_available() {
        let tmp = TempDir::new("platform-defaults");
        let home = tmp.path().join("home");
        let env = test_env_with_home(&home);
        let dirs = stable_os_base_dirs(&env).expect("platform bases");
        #[cfg(all(unix, not(target_os = "macos")))]
        assert!(dirs.contains(&home.join(".local/share")));
        #[cfg(target_os = "macos")]
        assert!(dirs.contains(&home.join("Library/Application Support")));
        #[cfg(windows)]
        assert!(dirs.contains(&home.join("AppData/Local")));
    }

    #[test]
    fn valid_profile_root_is_created_and_hardened() {
        let tmp = TempDir::new("valid");
        let home = tmp.path().join("home");
        let profile = tmp.path().join("nightly-profile");
        let spec = test_spec(Vec::new());
        let env = test_env_with_home(&home);

        let canonical = validate_and_prepare_root_with(&profile, &spec, &env, None).expect("valid profile root");
        assert!(canonical.is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&canonical).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
    }

    #[test]
    fn rejects_relative_parent_traversal_and_root_paths() {
        let tmp = TempDir::new("lexical");
        let home = tmp.path().join("home");
        let spec = test_spec(Vec::new());
        let env = test_env_with_home(&home);

        assert!(matches!(validate_and_prepare_root_with(Path::new(""), &spec, &env, None), Err(ProfileError::EmptyProfileRoot)));
        assert!(matches!(
            validate_and_prepare_root_with(Path::new("relative/profile"), &spec, &env, None),
            Err(ProfileError::RelativeProfileRoot(_))
        ));
        // On Windows `tmp.path()` is a verbatim `\\?\` path, and `PathBuf::push` of `..` onto one pops
        // the last component, so the traversal is appended to the path text instead.
        let sep = std::path::MAIN_SEPARATOR_STR;
        let mut traversal = tmp.path().as_os_str().to_owned();
        traversal.push(format!("{sep}a{sep}..{sep}b"));
        assert!(matches!(
            validate_and_prepare_root_with(Path::new(&traversal), &spec, &env, None),
            Err(ProfileError::ParentTraversalInProfileRoot(_))
        ));
        #[cfg(unix)]
        assert!(matches!(validate_and_prepare_root_with(Path::new("/"), &spec, &env, None), Err(ProfileError::FilesystemRootProfile(_))));
    }

    #[test]
    fn rejects_stable_dir_overlap_equal_ancestor_and_descendant() {
        let tmp = TempDir::new("overlap");
        let home = tmp.path().join("home");
        let env = test_env_with_home(&home);
        let spec = test_spec(Vec::new());

        #[cfg(all(unix, not(target_os = "macos")))]
        let stable_dir = home.join(".config").join("photocraft");
        #[cfg(target_os = "macos")]
        let stable_dir = home.join("Library").join("Application Support").join("photocraft");
        #[cfg(target_os = "windows")]
        let stable_dir = home.join("AppData").join("Roaming").join("photocraft");

        assert!(matches!(validate_and_prepare_root_with(&stable_dir, &spec, &env, None), Err(ProfileError::ForbiddenRootOverlap { .. })));
        assert!(matches!(validate_and_prepare_root_with(&stable_dir.join("sub"), &spec, &env, None), Err(ProfileError::ForbiddenRootOverlap { .. })));
        assert!(matches!(validate_and_prepare_root_with(&home, &spec, &env, None), Err(ProfileError::ForbiddenRootOverlap { .. })));
    }

    #[test]
    fn rejects_forbidden_env_vars_and_portable_markers() {
        let tmp = TempDir::new("env-portable");
        let home = tmp.path().join("home");
        let profile = tmp.path().join("profile");
        let spec = test_spec(Vec::new());

        let env_forbidden = test_env_with_home(&home).with_var("PHOTOCRAFT_CONFIG_DIR", "/tmp/bad");
        assert!(matches!(
            validate_and_prepare_root_with(&profile, &spec, &env_forbidden, None),
            Err(ProfileError::ForbiddenEnvVar("PHOTOCRAFT_CONFIG_DIR"))
        ));

        let exe_dir = tmp.path().join("install");
        fs::create_dir_all(&exe_dir).expect("create install dir");
        fs::write(exe_dir.join("portable.marker"), b"").expect("write marker");
        let fake_exe = exe_dir.join("photocraft");

        let env_ok = test_env_with_home(&home);
        assert!(matches!(
            validate_and_prepare_root_with(&profile, &spec, &env_ok, Some(&fake_exe)),
            Err(ProfileError::PortableModeUnsupported { marker: "portable.marker", .. })
        ));
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn rejects_mismatched_flatpak_id_and_accepts_matching_nightly_flatpak_id() {
        let tmp = TempDir::new("flatpak");
        let home = tmp.path().join("home");
        let profile = tmp.path().join("profile");
        let spec = test_spec(Vec::new());

        let bad_env = test_env_with_home(&home).with_var("FLATPAK_ID", "ai.storyteller.photocraft");
        assert!(matches!(validate_and_prepare_root_with(&profile, &spec, &bad_env, None), Err(ProfileError::MismatchedFlatpakId { .. })));

        let good_env = test_env_with_home(&home).with_var("FLATPAK_ID", "ai.storyteller.photocraft.nightly");
        assert!(validate_and_prepare_root_with(&profile, &spec, &good_env, None).is_ok());
    }

    /// A profile under a temp dir, with the cache folder declared as a folder-only entry, and a
    /// file outside the profile that no link to it may reach. Returns the profile root, the
    /// spec and the file outside.
    #[cfg(any(unix, windows))]
    fn cache_profile(tmp: &TempDir, declare_cache: bool) -> (PathBuf, AppProfileSpec, PathBuf) {
        let profile = tmp.path().join("profile");
        fs::create_dir_all(profile.join("Caches").join("Disk Cache").join("v1").join("frames").join("06")).expect("create cache dirs");
        fs::create_dir_all(profile.join("config")).expect("create config dir");
        let outside = tmp.path().join("outside.txt");
        fs::write(&outside, b"belongs to someone else").expect("write outside file");
        let mut spec = test_spec(Vec::new());
        spec.folder_only_entries = if declare_cache { &["config", "Caches"] } else { &["config"] };
        (profile, spec, outside)
    }

    #[cfg(any(unix, windows))]
    fn frames_dir(profile: &Path) -> PathBuf {
        profile.join("Caches").join("Disk Cache").join("v1").join("frames")
    }

    #[cfg(any(unix, windows))]
    fn validate_profile(tmp: &TempDir, profile: &Path, spec: &AppProfileSpec) -> Result<PathBuf, ProfileError> {
        validate_and_prepare_root_with(profile, spec, &test_env_with_home(&tmp.path().join("home")), None)
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn accepts_files_hard_linked_to_each_other_inside_the_cache_folder() {
        let tmp = TempDir::new("cache-links");
        let (profile, spec, _outside) = cache_profile(&tmp, true);
        let frames = frames_dir(&profile);
        let first = frames.join("06").join("0635.ecc");
        fs::write(&first, b"frame").expect("write cache file");
        // Linked from the same folder, a sibling folder and another cache folder.
        fs::hard_link(&first, frames.join("06").join("0636.ecc")).expect("link in the same folder");
        fs::create_dir_all(frames.join("07")).expect("create sibling folder");
        fs::hard_link(&first, frames.join("07").join("0700.ecc")).expect("link in a sibling folder");
        fs::hard_link(&first, profile.join("Caches").join("other.bin")).expect("link in the cache folder");
        // A second linked file, with its own links.
        let second = frames.join("06").join("0640.ecc");
        fs::write(&second, b"other frame").expect("write second cache file");
        fs::hard_link(&second, frames.join("07").join("0741.ecc")).expect("link second file");
        // And a file with one link, as always.
        fs::write(profile.join("config").join("settings.toml"), b"x = 1").expect("write settings");

        let canonical = validate_profile(&tmp, &profile, &spec).expect("links inside the cache folder are accepted");
        assert_eq!(canonical, fs::canonicalize(&profile).expect("canonicalize profile"));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_a_hard_linked_file_outside_the_cache_folder() {
        let tmp = TempDir::new("cache-links-other");
        let (profile, spec, _outside) = cache_profile(&tmp, true);
        // Both links inside the profile, but not in the cache folder.
        let settings = profile.join("config").join("settings.toml");
        fs::write(&settings, b"x = 1").expect("write settings");
        fs::hard_link(&settings, profile.join("config").join("copy.toml")).expect("link settings");
        assert!(matches!(validate_profile(&tmp, &profile, &spec), Err(ProfileError::HardlinkedEntry { nlink: 2, .. })));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_a_cache_file_hard_linked_to_a_file_outside_the_profile() {
        let tmp = TempDir::new("cache-links-outside");
        let (profile, spec, outside) = cache_profile(&tmp, true);
        fs::hard_link(&outside, frames_dir(&profile).join("06").join("0635.ecc")).expect("link the outside file in");
        assert!(matches!(validate_profile(&tmp, &profile, &spec), Err(ProfileError::HardlinkedEntry { nlink: 2, .. })));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_a_cache_file_with_a_link_outside_the_cache_folder() {
        let tmp = TempDir::new("cache-links-escape");
        let (profile, spec, _outside) = cache_profile(&tmp, true);
        let frames = frames_dir(&profile);
        let first = frames.join("06").join("0635.ecc");
        fs::write(&first, b"frame").expect("write cache file");
        // Two links in the cache folder and a third elsewhere in the profile, then a third outside
        // the profile: the links met in the cache folder do not add up to the file's three.
        fs::hard_link(&first, frames.join("06").join("0636.ecc")).expect("link in the cache folder");
        fs::hard_link(&first, profile.join("config").join("frame.ecc")).expect("link in the profile");
        assert!(matches!(validate_profile(&tmp, &profile, &spec), Err(ProfileError::HardlinkedEntry { nlink: 3, .. })));
        fs::remove_file(profile.join("config").join("frame.ecc")).expect("remove the link in the profile");
        validate_profile(&tmp, &profile, &spec).expect("without it the two links are all inside the cache folder");
        fs::hard_link(&first, tmp.path().join("outside-link.ecc")).expect("link outside the profile");
        assert!(matches!(validate_profile(&tmp, &profile, &spec), Err(ProfileError::HardlinkedEntry { nlink: 3, .. })));
    }

    #[test]
    fn cache_links_refuse_a_file_whose_link_count_changed_during_the_walk() {
        use crate::validate::{CacheLinks, FileLinks};
        let at = |nlink| FileLinks { id: (1, 7), nlink };
        let mut steady = CacheLinks::default();
        steady.record(Path::new("a"), at(2));
        steady.record(Path::new("b"), at(2));
        assert!(steady.finish().is_ok());
        // Two visits, so the count met matches the first count, but a link was made in between.
        let mut grown = CacheLinks::default();
        grown.record(Path::new("a"), at(2));
        grown.record(Path::new("b"), at(3));
        assert!(matches!(grown.finish(), Err(ProfileError::HardlinkedEntry { nlink: 2, .. })));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_cache_hard_links_unless_the_spec_declares_the_cache_folder() {
        let tmp = TempDir::new("cache-links-undeclared");
        let (profile, spec, _outside) = cache_profile(&tmp, false);
        let first = frames_dir(&profile).join("06").join("0635.ecc");
        fs::write(&first, b"frame").expect("write cache file");
        fs::hard_link(&first, frames_dir(&profile).join("06").join("0636.ecc")).expect("link in the cache folder");
        assert!(matches!(validate_profile(&tmp, &profile, &spec), Err(ProfileError::HardlinkedEntry { nlink: 2, .. })));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escape_and_hardlinked_file() {
        use std::os::unix::fs::symlink;

        let tmp = TempDir::new("symlink");
        let home = tmp.path().join("home");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).expect("create outside");
        let outside_file = outside.join("secret.txt");
        fs::write(&outside_file, b"secret").expect("write outside file");

        let env = test_env_with_home(&home);
        let spec = test_spec(Vec::new());

        // Symlink as profile root component
        let link_root = tmp.path().join("link-profile");
        symlink(&outside, &link_root).expect("create root symlink");
        assert!(matches!(validate_and_prepare_root_with(&link_root, &spec, &env, None), Err(ProfileError::SymlinkInProfilePath(_))));

        // Symlink inside profile root
        let profile_with_symlink = tmp.path().join("profile-inner-symlink");
        fs::create_dir_all(&profile_with_symlink).expect("create profile");
        symlink(&outside_file, profile_with_symlink.join("escape")).expect("create inner symlink");
        assert!(matches!(validate_and_prepare_root_with(&profile_with_symlink, &spec, &env, None), Err(ProfileError::SymlinkEntry(_))));

        // Hardlink inside profile root
        let profile_with_hardlink = tmp.path().join("profile-hardlink");
        fs::create_dir_all(&profile_with_hardlink).expect("create hardlink profile");
        fs::hard_link(&outside_file, profile_with_hardlink.join("hardlinked.txt")).expect("create hardlink");
        assert!(matches!(
            validate_and_prepare_root_with(&profile_with_hardlink, &spec, &env, None),
            Err(ProfileError::HardlinkedEntry { nlink: 2, .. })
        ));
    }

    #[test]
    fn rejects_file_where_folder_only_entry_is_required() {
        let tmp = TempDir::new("folder-only");
        let home = tmp.path().join("home");
        let profile = tmp.path().join("profile");
        fs::create_dir_all(&profile).expect("create profile");
        fs::write(profile.join("config"), b"not a directory").expect("write file");

        let spec = test_spec(Vec::new());
        let env = test_env_with_home(&home);
        assert!(matches!(validate_and_prepare_root_with(&profile, &spec, &env, None), Err(ProfileError::ExpectedDirectoryEntry(_))));
    }

    #[cfg(unix)]
    #[test]
    fn allows_unix_single_instance_socket_live_and_stale_and_rejects_elsewhere() {
        use std::os::unix::fs::symlink;
        use std::os::unix::net::UnixListener;

        let tmp = TempDir::new_short("s");
        let home = tmp.path().join("h");
        let profile = tmp.path().join("p");
        let single_instance = profile.join("single-instance");
        fs::create_dir_all(&single_instance).expect("create single-instance dir");

        let mut spec = test_spec(Vec::new());
        spec.folder_only_entries = &["config", "single-instance"];
        let env = test_env_with_home(&home);

        let sock_path = single_instance.join("instance.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind unix socket");

        // Live socket inside single-instance/ is accepted (second-document handoff).
        assert!(validate_and_prepare_root_with(&profile, &spec, &env, None).is_ok());

        // Leftover/stale socket after listener exits is also accepted.
        drop(listener);
        assert!(sock_path.exists());
        assert!(validate_and_prepare_root_with(&profile, &spec, &env, None).is_ok());

        // Without "single-instance" declared in folder_only_entries, the socket is rejected.
        let spec_without = test_spec(Vec::new());
        assert!(matches!(validate_and_prepare_root_with(&profile, &spec_without, &env, None), Err(ProfileError::UnsupportedEntryType(_))));

        // Symlink named *.sock inside single-instance/ is still rejected.
        let outside = tmp.path().join("out.txt");
        fs::write(&outside, b"x").expect("write outside");
        let link_sock = single_instance.join("link.sock");
        symlink(&outside, &link_sock).expect("create symlink");
        assert!(matches!(validate_and_prepare_root_with(&profile, &spec, &env, None), Err(ProfileError::SymlinkEntry(_))));
        fs::remove_file(&link_sock).expect("remove symlink");

        // Socket outside single-instance/ is still rejected.
        let root_sock = profile.join("outside.sock");
        let _root_listener = UnixListener::bind(&root_sock).expect("bind root socket");
        assert!(matches!(validate_and_prepare_root_with(&profile, &spec, &env, None), Err(ProfileError::UnsupportedEntryType(_))));
    }

    #[cfg(windows)]
    #[test]
    fn allows_windows_single_instance_socket_live_and_stale_and_rejects_elsewhere() {
        let tmp = TempDir::new_short("w");
        let home = tmp.path().join("h");
        let profile = tmp.path().join("p");
        let single_instance = profile.join("single-instance");
        fs::create_dir_all(&single_instance).expect("create single-instance dir");

        let mut spec = test_spec(Vec::new());
        spec.folder_only_entries = &["config", "single-instance"];
        let env = test_env_with_home(&home);

        let sock_path = single_instance.join("instance-s1.sock");
        let listener = uds_windows::UnixListener::bind(&sock_path).expect("bind windows af_unix socket");

        // Live AF_UNIX socket inside single-instance\ is accepted (second-document handoff).
        assert!(validate_and_prepare_root_with(&profile, &spec, &env, None).is_ok());

        // Leftover/stale socket after listener exits is also accepted.
        drop(listener);
        assert!(validate_and_prepare_root_with(&profile, &spec, &env, None).is_ok());

        // Without "single-instance" declared in folder_only_entries, the socket is rejected.
        let spec_without = test_spec(Vec::new());
        assert!(matches!(validate_and_prepare_root_with(&profile, &spec_without, &env, None), Err(ProfileError::SymlinkEntry(_))));

        // Socket outside single-instance\ is still rejected.
        let root_sock = profile.join("outside.sock");
        let _root_listener = uds_windows::UnixListener::bind(&root_sock).expect("bind root af_unix socket");
        assert!(matches!(validate_and_prepare_root_with(&profile, &spec, &env, None), Err(ProfileError::SymlinkEntry(_))));
    }
}
