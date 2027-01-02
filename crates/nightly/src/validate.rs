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

/// Additional portable storage conventions retained by an application during migration.
///
/// Build one with [`PortableLayoutPolicy::new`] and the `with_*` methods, which are `const` so a
/// policy can be used in a `const` or `static`. New conventions may be added without a breaking change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PortableLayoutPolicy {
    /// Reserved portable-data directory names, independent of marker presence.
    pub data_dir_names: &'static [&'static str],
    /// Marker in the selected directory is sufficient to identify a portable layout.
    pub marker_at_root: bool,
    /// Marker in any ancestor is sufficient, without an executable beside it.
    pub marker_in_ancestors: bool,
    /// Named portable-data directories recognized by a marker in their parent.
    pub marker_parent_data_dirs: &'static [&'static str],
}

impl PortableLayoutPolicy {
    /// Creates the default policy, which adds no conventions beyond the application identity check.
    pub const fn new() -> Self {
        Self { data_dir_names: &[], marker_at_root: false, marker_in_ancestors: false, marker_parent_data_dirs: &[] }
    }

    /// Sets the reserved portable-data directory names.
    #[must_use]
    pub const fn with_data_dir_names(mut self, data_dir_names: &'static [&'static str]) -> Self {
        self.data_dir_names = data_dir_names;
        self
    }

    /// Sets whether a marker in the selected directory identifies a portable layout.
    #[must_use]
    pub const fn with_marker_at_root(mut self, marker_at_root: bool) -> Self {
        self.marker_at_root = marker_at_root;
        self
    }

    /// Sets whether a marker in any ancestor identifies a portable layout.
    #[must_use]
    pub const fn with_marker_in_ancestors(mut self, marker_in_ancestors: bool) -> Self {
        self.marker_in_ancestors = marker_in_ancestors;
        self
    }

    /// Sets the portable-data directory names recognized by a marker in their parent.
    #[must_use]
    pub const fn with_marker_parent_data_dirs(mut self, marker_parent_data_dirs: &'static [&'static str]) -> Self {
        self.marker_parent_data_dirs = marker_parent_data_dirs;
        self
    }
}

/// Application-specific isolation specification used to validate a nightly profile root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppProfileSpec {
    /// Canonical lowercase app identifier (for example `"photocraft"` or `"craft-anything"`).
    pub app_id: &'static str,
    /// Human-readable application name (for example `"PhotoCraft"`).
    pub display_name: &'static str,
    /// Directory names used by the stable build under OS config/data/cache directories. The portable
    /// layout check also matches them, with `app_id` and `display_name`, as an executable, `.exe` or `.app` name.
    pub stable_dir_names: &'static [&'static str],
    /// Reverse-DNS package identifier used by the stable build.
    pub stable_package_id: &'static str,
    /// Reverse-DNS package identifier used by the nightly build.
    pub nightly_package_id: &'static str,
    /// Optional environment variable name allowing explicit profile-root overrides in nightly builds.
    pub profile_root_env: Option<&'static str>,
    /// Environment variables that must not be set when launching a nightly build.
    pub forbidden_env_vars: &'static [&'static str],
    /// Filenames that indicate portable mode beside an executable or app bundle (disallowed in nightly).
    /// A [`PortableLayoutPolicy`] can also make a marker refuse startup without an executable beside it.
    pub portable_markers: &'static [&'static str],
    /// Top-level entries inside the profile root that, if present, must be directories.
    pub folder_only_entries: &'static [&'static str],
    /// Additional directories that the profile root must not overlap.
    pub extra_forbidden_roots: Vec<PathBuf>,
}

/// Declares runtime socket files permitted inside an application-owned subdirectory of the
/// nightly profile root.
///
/// The top-level `root_dir` must also appear in [`AppProfileSpec::folder_only_entries`];
/// otherwise the rule matches nothing. Build one with [`AllowedSocketDir::new`] and the
/// `with_*` methods, which are `const` so a rule can be used in a `const` or `static`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AllowedSocketDir {
    /// Top-level directory under the profile root (must also be in `folder_only_entries`).
    pub root_dir: &'static str,
    /// Number of intermediate normal subdirectories between `root_dir` and the socket file.
    pub subdir_depth: usize,
    /// Exact socket filenames allowed at `subdir_depth`.
    pub exact_names: &'static [&'static str],
    /// Non-empty filename suffixes allowed at `subdir_depth`; filenames must be strictly longer than the suffix.
    pub name_suffixes: &'static [&'static str],
}

impl AllowedSocketDir {
    /// Creates a rule matching sockets directly inside `<profile_root>/<root_dir>/`.
    pub const fn new(root_dir: &'static str) -> Self {
        Self { root_dir, subdir_depth: 0, exact_names: &[], name_suffixes: &[] }
    }

    /// Sets the number of intermediate normal subdirectories between `root_dir` and the socket file.
    #[must_use]
    pub const fn with_subdir_depth(mut self, subdir_depth: usize) -> Self {
        self.subdir_depth = subdir_depth;
        self
    }

    /// Sets the exact socket filenames permitted at `subdir_depth`.
    #[must_use]
    pub const fn with_exact_names(mut self, exact_names: &'static [&'static str]) -> Self {
        self.exact_names = exact_names;
        self
    }

    /// Sets the non-empty socket filename suffixes permitted at `subdir_depth`.
    #[must_use]
    pub const fn with_name_suffixes(mut self, name_suffixes: &'static [&'static str]) -> Self {
        self.name_suffixes = name_suffixes;
        self
    }
}

/// Additional validation options supplied by an application alongside [`AppProfileSpec`].
///
/// Build one with [`ValidationPolicy::new`] and the `with_*` methods, which are `const` so a
/// policy can be used in a `const` or `static`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ValidationPolicy {
    /// Additional portable storage conventions retained by the application during migration.
    pub portable_layout: PortableLayoutPolicy,
    /// Runtime socket rules permitted in addition to the built-in `single-instance/*.sock` rule.
    pub allowed_sockets: &'static [AllowedSocketDir],
}

impl ValidationPolicy {
    /// Creates the default validation policy with no extra portable conventions or socket rules.
    pub const fn new() -> Self {
        Self { portable_layout: PortableLayoutPolicy::new(), allowed_sockets: &[] }
    }

    /// Sets the additional portable storage conventions.
    #[must_use]
    pub const fn with_portable_layout(mut self, portable_layout: PortableLayoutPolicy) -> Self {
        self.portable_layout = portable_layout;
        self
    }

    /// Sets the additional runtime socket rules allowed inside the profile root.
    #[must_use]
    pub const fn with_allowed_sockets(mut self, allowed_sockets: &'static [AllowedSocketDir]) -> Self {
        self.allowed_sockets = allowed_sockets;
        self
    }
}

/// Validates the security fence for `root` against `spec`, creates and hardens the profile
/// directory (`0o700` on Unix), verifies recursive containment, and probes writability.
///
/// Returns the canonicalized profile root path on success.
pub fn validate_and_prepare_root(root: &Path, spec: &AppProfileSpec) -> Result<PathBuf, ProfileError> {
    validate_and_prepare_root_with_validation(root, spec, &ValidationPolicy::new())
}

/// Like [`validate_and_prepare_root`], with the application's additional portable storage conventions.
pub fn validate_and_prepare_root_with_policy(root: &Path, spec: &AppProfileSpec, policy: &PortableLayoutPolicy) -> Result<PathBuf, ProfileError> {
    let validation = ValidationPolicy::new().with_portable_layout(*policy);
    validate_and_prepare_root_with_validation(root, spec, &validation)
}

/// Like [`validate_and_prepare_root`], with the application's [`ValidationPolicy`] (portable
/// storage conventions and additional allowed runtime sockets).
pub fn validate_and_prepare_root_with_validation(root: &Path, spec: &AppProfileSpec, policy: &ValidationPolicy) -> Result<PathBuf, ProfileError> {
    let exe_path = std::env::current_exe().ok();
    prepare_root_with_validation(root, spec, policy, &SystemEnv, exe_path.as_deref())
}

#[cfg(test)]
pub(crate) fn prepare_root_with(
    root: &Path,
    spec: &AppProfileSpec,
    policy: &PortableLayoutPolicy,
    env: &dyn Env,
    exe_path: Option<&Path>,
) -> Result<PathBuf, ProfileError> {
    let validation = ValidationPolicy::new().with_portable_layout(*policy);
    prepare_root_with_validation(root, spec, &validation, env, exe_path)
}

pub(crate) fn prepare_root_with_validation(
    root: &Path,
    spec: &AppProfileSpec,
    policy: &ValidationPolicy,
    env: &dyn Env,
    exe_path: Option<&Path>,
) -> Result<PathBuf, ProfileError> {
    validate_lexical_path(root)?;
    check_environment(spec, env)?;
    check_portable_markers(spec, exe_path)?;
    check_no_symlink_components(root)?;
    check_portable_copy_ancestors(&resolve_existing_prefix(root), spec, &policy.portable_layout)?;

    let forbidden_roots = collect_forbidden_roots(spec, env, exe_path)?;
    check_forbidden_overlaps(root, &forbidden_roots)?;

    let canonical = create_and_harden_root(root)?;
    check_no_symlink_components(root)?;
    check_portable_copy_ancestors(&canonical, spec, &policy.portable_layout)?;
    check_forbidden_overlaps(&canonical, &forbidden_roots)?;
    check_folder_only_entries(&canonical, spec.folder_only_entries)?;
    validate_tree_contents(&canonical, spec.folder_only_entries, policy.allowed_sockets)?;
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
    let Some(exe) = exe_path else {
        return Ok(());
    };
    let Some(exe_dir) = exe.parent() else {
        return Ok(());
    };
    // A directory named `*.app` is a bundle only when the executable sits under its `Contents`.
    let bundle_parents = exe.ancestors().filter_map(|dir| {
        let is_app = dir.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| extension.eq_ignore_ascii_case("app"));
        let in_contents = exe
            .strip_prefix(dir)
            .ok()
            .and_then(|rest| rest.components().next())
            .is_some_and(|first| first.as_os_str().to_str().is_some_and(|name| name.eq_ignore_ascii_case("Contents")));
        if is_app && in_contents { dir.parent() } else { None }
    });
    for dir in std::iter::once(exe_dir).chain(bundle_parents) {
        for &marker in spec.portable_markers {
            if marker.is_empty() {
                continue;
            }
            let candidate = dir.join(marker);
            if candidate.exists() {
                return Err(ProfileError::PortableModeUnsupported { marker, path: candidate });
            }
        }
    }
    Ok(())
}

/// Recognize portable installations: a marker beside an executable, `.exe` or `.app` named after
/// the spec's `app_id`, `display_name` or one of its `stable_dir_names`, plus the `policy` conventions.
fn check_portable_copy_ancestors(root: &Path, spec: &AppProfileSpec, policy: &PortableLayoutPolicy) -> Result<(), ProfileError> {
    for dir in root.ancestors() {
        if dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| policy.data_dir_names.iter().any(|reserved| name.eq_ignore_ascii_case(reserved)))
        {
            return Err(ProfileError::ForbiddenRootOverlap { profile_root: root.to_path_buf(), forbidden_root: dir.to_path_buf() });
        }
        for &marker in spec.portable_markers {
            if marker.is_empty() {
                continue;
            }
            if dir
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| policy.marker_parent_data_dirs.iter().any(|reserved| name.eq_ignore_ascii_case(reserved)))
                && let Some(parent) = dir.parent()
            {
                let path = parent.join(marker);
                if path.exists() {
                    return Err(ProfileError::PortableModeUnsupported { marker, path });
                }
            }
            let path = dir.join(marker);
            if !path.exists() {
                continue;
            }
            if policy.marker_in_ancestors || (policy.marker_at_root && dir == root) {
                return Err(ProfileError::PortableModeUnsupported { marker, path });
            }
            let names = std::iter::once(spec.app_id).chain(std::iter::once(spec.display_name)).chain(spec.stable_dir_names.iter().copied());
            if names
                .filter(|name| !name.is_empty())
                .any(|name| dir.join(name).is_file() || dir.join(format!("{name}.exe")).is_file() || dir.join(format!("{name}.app")).is_dir())
            {
                return Err(ProfileError::PortableModeUnsupported { marker, path });
            }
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
const SINGLE_INSTANCE_SOCKETS: AllowedSocketDir = AllowedSocketDir::new(SINGLE_INSTANCE_DIR).with_name_suffixes(&[".sock"]);

fn validate_tree_contents(canonical: &Path, folder_only_entries: &[&str], allowed_sockets: &[AllowedSocketDir]) -> Result<(), ProfileError> {
    let mut stack = vec![(canonical.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let entries = fs::read_dir(&dir).map_err(|source| ProfileError::Io { path: dir.clone(), source })?;
        for entry_res in entries {
            let entry = entry_res.map_err(|source| ProfileError::Io { path: dir.clone(), source })?;
            validate_tree_entry(canonical, entry.path(), depth, folder_only_entries, allowed_sockets, &mut stack)?;
        }
    }
    Ok(())
}

fn validate_tree_entry(
    canonical: &Path,
    path: PathBuf,
    depth: usize,
    folder_only_entries: &[&str],
    allowed_sockets: &[AllowedSocketDir],
    stack: &mut Vec<(PathBuf, usize)>,
) -> Result<(), ProfileError> {
    let meta = fs::symlink_metadata(&path).map_err(|source| ProfileError::Io { path: path.clone(), source })?;
    if is_allowed_socket(canonical, &path, &meta, folder_only_entries, allowed_sockets)? {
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
        check_regular_file_nlink(&path, &meta)?;
    } else {
        return Err(ProfileError::UnsupportedEntryType(path));
    }
    Ok(())
}

fn matches_allowed_socket_dir(canonical: &Path, path: &Path, folder_only_entries: &[&str], rule: &AllowedSocketDir) -> bool {
    if rule.root_dir.is_empty() || !folder_only_entries.contains(&rule.root_dir) {
        return false;
    }
    let Ok(rel) = path.strip_prefix(canonical) else {
        return false;
    };
    let Some(expected_len) = rule.subdir_depth.checked_add(2) else {
        return false;
    };
    let mut count = 0usize;
    let mut first = None;
    let mut last = None;
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return false;
        };
        if count == 0 {
            first = Some(part);
        }
        last = Some(part);
        count += 1;
    }
    if count != expected_len || first != Some(OsStr::new(rule.root_dir)) {
        return false;
    }
    last.and_then(OsStr::to_str).is_some_and(|name| {
        rule.exact_names.contains(&name)
            || rule.name_suffixes.iter().any(|suffix| !suffix.is_empty() && name.ends_with(suffix) && name.len() > suffix.len())
    })
}

fn is_allowed_socket_path(canonical: &Path, path: &Path, folder_only_entries: &[&str], allowed_sockets: &[AllowedSocketDir]) -> bool {
    matches_allowed_socket_dir(canonical, path, folder_only_entries, &SINGLE_INSTANCE_SOCKETS)
        || allowed_sockets.iter().any(|rule| matches_allowed_socket_dir(canonical, path, folder_only_entries, rule))
}

#[cfg(unix)]
fn is_allowed_socket(
    canonical: &Path,
    path: &Path,
    meta: &fs::Metadata,
    folder_only_entries: &[&str],
    allowed_sockets: &[AllowedSocketDir],
) -> Result<bool, ProfileError> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    if !is_allowed_socket_path(canonical, path, folder_only_entries, allowed_sockets) {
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
fn is_allowed_socket(
    canonical: &Path,
    path: &Path,
    meta: &fs::Metadata,
    folder_only_entries: &[&str],
    allowed_sockets: &[AllowedSocketDir],
) -> Result<bool, ProfileError> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const ERROR_CANT_ACCESS_FILE: i32 = 1920;

    if !is_allowed_socket_path(canonical, path, folder_only_entries, allowed_sockets) {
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
fn is_allowed_socket(
    _canonical: &Path,
    _path: &Path,
    _meta: &fs::Metadata,
    _folder_only_entries: &[&str],
    _allowed_sockets: &[AllowedSocketDir],
) -> Result<bool, ProfileError> {
    Ok(false)
}

#[cfg(unix)]
fn check_regular_file_nlink(path: &Path, meta: &fs::Metadata) -> Result<(), ProfileError> {
    use std::os::unix::fs::MetadataExt;
    let nlink = meta.nlink();
    if nlink != 1 {
        return Err(ProfileError::HardlinkedEntry { path: path.to_path_buf(), nlink });
    }
    Ok(())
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
fn check_regular_file_nlink(path: &Path, _meta: &fs::Metadata) -> Result<(), ProfileError> {
    let info = windows_reparse_file_info(path)?;
    if info.dwFileAttributes.has(winsafe::co::FILE_ATTRIBUTE::REPARSE_POINT) {
        return Err(ProfileError::SymlinkEntry(path.to_path_buf()));
    }
    let nlink = u64::from(info.nNumberOfLinks);
    if nlink != 1 {
        return Err(ProfileError::HardlinkedEntry { path: path.to_path_buf(), nlink });
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn check_regular_file_nlink(path: &Path, _meta: &fs::Metadata) -> Result<(), ProfileError> {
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
    use crate::validate::{
        AllowedSocketDir, AppProfileSpec, PortableLayoutPolicy, ValidationPolicy, prepare_root_with, prepare_root_with_validation,
    };
    #[cfg(any(unix, windows))]
    use crate::validate::{configured_boundary, required_boundary, stable_os_base_dirs};

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn validate_and_prepare_root_with(
        root: &Path,
        spec: &AppProfileSpec,
        env: &dyn crate::env::Env,
        exe_path: Option<&Path>,
    ) -> Result<PathBuf, ProfileError> {
        prepare_root_with(root, spec, &PortableLayoutPolicy::new(), env, exe_path)
    }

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

    #[test]
    fn rejects_marker_beside_running_app_bundle() {
        let tmp = TempDir::new("bundle-marker");
        let install = tmp.path().join("install");
        let exe_dir = install.join("PhotoCraft.app").join("Contents").join("MacOS");
        fs::create_dir_all(&exe_dir).expect("create bundle");
        let marker = install.join("portable.marker");
        fs::write(&marker, b"").expect("write bundle marker");
        let spec = test_spec(Vec::new());
        let env = test_env_with_home(&tmp.path().join("home"));
        let profile = tmp.path().join("profile");
        assert!(matches!(
            validate_and_prepare_root_with(&profile, &spec, &env, Some(&exe_dir.join("photocraft"))),
            Err(ProfileError::PortableModeUnsupported { marker: "portable.marker", path }) if path == marker
        ));
        assert!(!profile.exists());
    }

    #[test]
    fn rejects_profile_inside_portable_copy_identified_by_application() {
        let spec = test_spec(Vec::new());
        for (case, application) in [("bare", "photocraft"), ("exe", "PhotoCraft.exe"), ("bundle", "PhotoCraft.app")] {
            let tmp = TempDir::new(&format!("portable-copy-{case}"));
            let install = tmp.path().join("install");
            fs::create_dir_all(&install).expect("create install dir");
            if case == "bundle" {
                fs::create_dir_all(install.join(application)).expect("create app bundle");
            } else {
                fs::write(install.join(application), b"").expect("write application");
            }
            let marker = install.join("portable.marker");
            fs::write(&marker, b"").expect("write marker");
            let env = test_env_with_home(&tmp.path().join("home"));
            let profile = install.join("data").join("profile");
            assert!(
                matches!(
                    validate_and_prepare_root_with(&profile, &spec, &env, None),
                    Err(ProfileError::PortableModeUnsupported { marker: "portable.marker", path }) if path == marker
                ),
                "{case}: a marker beside the application must reject the profile"
            );
            assert!(!profile.exists(), "{case}: the profile must not be created");
        }
    }

    #[test]
    fn portable_layout_policy_rejects_configured_conventions() {
        let tmp = TempDir::new("portable-policy");
        let env = test_env_with_home(&tmp.path().join("home"));
        let spec = test_spec(Vec::new());
        let policy = PortableLayoutPolicy::new().with_data_dir_names(&["PortableData"]).with_marker_parent_data_dirs(&["UserData"]);
        let check = |root: &Path, policy: &PortableLayoutPolicy| prepare_root_with(root, &spec, policy, &env, None);

        let reserved = tmp.path().join("PortableData").join("profile");
        assert!(matches!(check(&reserved, &policy), Err(ProfileError::ForbiddenRootOverlap { .. })));
        assert!(!reserved.exists());

        let copy = tmp.path().join("copy");
        fs::create_dir_all(&copy).expect("create copy dir");
        let marker = copy.join("portable.marker");
        fs::write(&marker, b"").expect("write marker");
        let user_data = copy.join("UserData").join("profile");
        assert!(matches!(
            check(&user_data, &policy),
            Err(ProfileError::PortableModeUnsupported { marker: "portable.marker", path }) if path == marker
        ));
        assert!(!user_data.exists());
        assert!(check(&copy.join("other").join("profile"), &policy).is_ok());

        let policy = policy.with_marker_in_ancestors(true);
        let anywhere = copy.join("elsewhere").join("profile");
        assert!(matches!(check(&anywhere, &policy), Err(ProfileError::PortableModeUnsupported { .. })));
        assert!(!anywhere.exists());
    }

    #[test]
    fn default_policy_ignores_configured_conventions_of_other_policies() {
        let tmp = TempDir::new("portable-default-policy");
        let env = test_env_with_home(&tmp.path().join("home"));
        let spec = test_spec(Vec::new());
        let reserved = tmp.path().join("PortableData").join("profile");
        assert!(validate_and_prepare_root_with(&reserved, &spec, &env, None).is_ok());
    }

    #[test]
    fn marker_beside_unrelated_app_directory_ancestor_is_not_a_bundle() {
        let tmp = TempDir::new("not-a-bundle");
        let exe_dir = tmp.path().join("work").join("demo.app").join("target").join("release");
        fs::create_dir_all(&exe_dir).expect("create dirs");
        fs::write(tmp.path().join("work").join("portable.marker"), b"").expect("write marker");
        let spec = test_spec(Vec::new());
        let env = test_env_with_home(&tmp.path().join("home"));
        let profile = tmp.path().join("profile");
        assert!(validate_and_prepare_root_with(&profile, &spec, &env, Some(&exe_dir.join("photocraft"))).is_ok());
    }

    #[test]
    fn rejects_marker_beside_outer_bundle_of_nested_helper() {
        let tmp = TempDir::new("nested-bundle");
        let install = tmp.path().join("install");
        let exe_dir = install.join("PhotoCraft.app").join("Contents").join("Helpers").join("Worker.app").join("Contents").join("MacOS");
        fs::create_dir_all(&exe_dir).expect("create bundle");
        let marker = install.join("portable.marker");
        fs::write(&marker, b"").expect("write marker");
        let spec = test_spec(Vec::new());
        let env = test_env_with_home(&tmp.path().join("home"));
        let profile = tmp.path().join("profile");
        assert!(matches!(
            validate_and_prepare_root_with(&profile, &spec, &env, Some(&exe_dir.join("worker"))),
            Err(ProfileError::PortableModeUnsupported { marker: "portable.marker", path }) if path == marker
        ));
    }

    #[test]
    fn standalone_portable_marker_does_not_identify_an_application() {
        let tmp = TempDir::new("standalone-marker");
        fs::write(tmp.path().join("portable.marker"), b"").expect("write unrelated marker");
        let spec = test_spec(Vec::new());
        let env = test_env_with_home(&tmp.path().join("home"));
        let profile = tmp.path().join("profile");
        assert!(validate_and_prepare_root_with(&profile, &spec, &env, None).is_ok());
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

    #[cfg(unix)]
    #[test]
    fn allows_declared_unix_sockets_with_depth_name_and_link_checks() {
        use std::os::unix::fs::symlink;
        use std::os::unix::net::UnixListener;

        const RULES: &[AllowedSocketDir] =
            &[AllowedSocketDir::new("machines").with_subdir_depth(1).with_exact_names(&["commands"]).with_name_suffixes(&[".sock", ""])];

        let tmp = TempDir::new_short("a");
        let home = tmp.path().join("h");
        let profile = tmp.path().join("p");
        let vm_dir = profile.join("machines").join("vm1");
        let single_instance = profile.join("single-instance");
        fs::create_dir_all(&vm_dir).expect("create vm dir");
        fs::create_dir_all(&single_instance).expect("create single-instance dir");

        let mut spec = test_spec(Vec::new());
        spec.folder_only_entries = &["config", "machines", "single-instance"];
        let env = test_env_with_home(&home);
        let policy = ValidationPolicy::new().with_allowed_sockets(RULES);

        let commands_sock = vm_dir.join("commands");
        let tpm_sock = vm_dir.join("tpm.sock");
        let single_sock = single_instance.join("app.sock");
        let l_commands = UnixListener::bind(&commands_sock).expect("bind commands socket");
        let l_tpm = UnixListener::bind(&tpm_sock).expect("bind tpm socket");
        let _l_single = UnixListener::bind(&single_sock).expect("bind single-instance socket");

        // Live declared sockets and built-in single-instance socket are accepted together.
        assert!(prepare_root_with_validation(&profile, &spec, &policy, &env, None).is_ok());

        // Stale declared sockets after listeners exit are also accepted.
        drop(l_commands);
        drop(l_tpm);
        assert!(commands_sock.exists() && tpm_sock.exists());
        assert!(prepare_root_with_validation(&profile, &spec, &policy, &env, None).is_ok());

        // Default validation without allowed_sockets still rejects the nested socket.
        assert!(matches!(validate_and_prepare_root_with(&profile, &spec, &env, None), Err(ProfileError::UnsupportedEntryType(_))));

        // Missing root_dir from folder_only_entries rejects the nested socket.
        let mut spec_missing = test_spec(Vec::new());
        spec_missing.folder_only_entries = &["config", "single-instance"];
        assert!(matches!(prepare_root_with_validation(&profile, &spec_missing, &policy, &env, None), Err(ProfileError::UnsupportedEntryType(_))));

        // Bare suffix ".sock" is rejected even though ".sock" is listed in name_suffixes.
        let bare_sock = vm_dir.join(".sock");
        let _l_bare = UnixListener::bind(&bare_sock).expect("bind bare suffix socket");
        assert!(matches!(prepare_root_with_validation(&profile, &spec, &policy, &env, None), Err(ProfileError::UnsupportedEntryType(_))));
        fs::remove_file(&bare_sock).expect("remove bare suffix socket");

        // Undeclared socket name is rejected even though "" is present in name_suffixes.
        let other_sock = vm_dir.join("other");
        let _l_other = UnixListener::bind(&other_sock).expect("bind undeclared socket");
        assert!(matches!(prepare_root_with_validation(&profile, &spec, &policy, &env, None), Err(ProfileError::UnsupportedEntryType(_))));
        fs::remove_file(&other_sock).expect("remove undeclared socket");

        // Wrong depth (depth 0 and depth 2) is rejected.
        let shallow_sock = profile.join("machines").join("commands");
        let _l_shallow = UnixListener::bind(&shallow_sock).expect("bind shallow socket");
        assert!(matches!(prepare_root_with_validation(&profile, &spec, &policy, &env, None), Err(ProfileError::UnsupportedEntryType(_))));
        fs::remove_file(&shallow_sock).expect("remove shallow socket");

        let nested_dir = vm_dir.join("nested");
        fs::create_dir_all(&nested_dir).expect("create nested dir");
        let deep_sock = nested_dir.join("commands");
        let _l_deep = UnixListener::bind(&deep_sock).expect("bind deep socket");
        assert!(matches!(prepare_root_with_validation(&profile, &spec, &policy, &env, None), Err(ProfileError::UnsupportedEntryType(_))));
        fs::remove_file(&deep_sock).expect("remove deep socket");
        fs::remove_dir(&nested_dir).expect("remove nested dir");

        // Symlink at an allowed socket path is rejected.
        let outside = tmp.path().join("out.txt");
        fs::write(&outside, b"x").expect("write outside");
        let link_sock = vm_dir.join("link.sock");
        symlink(&outside, &link_sock).expect("create symlink");
        assert!(matches!(prepare_root_with_validation(&profile, &spec, &policy, &env, None), Err(ProfileError::SymlinkEntry(_))));
        fs::remove_file(&link_sock).expect("remove symlink");

        // Hardlinked socket is rejected.
        let hard_sock = vm_dir.join("hard.sock");
        fs::hard_link(&tpm_sock, &hard_sock).expect("hardlink socket");
        assert!(matches!(prepare_root_with_validation(&profile, &spec, &policy, &env, None), Err(ProfileError::HardlinkedEntry { nlink: 2, .. })));
        fs::remove_file(&hard_sock).expect("remove hardlink");
        assert!(prepare_root_with_validation(&profile, &spec, &policy, &env, None).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn allows_declared_windows_sockets_with_depth_and_name_checks() {
        const RULES: &[AllowedSocketDir] =
            &[AllowedSocketDir::new("machines").with_subdir_depth(1).with_exact_names(&["commands"]).with_name_suffixes(&[".sock", ""])];

        let tmp = TempDir::new_short("wa");
        let home = tmp.path().join("h");
        let profile = tmp.path().join("p");
        let vm_dir = profile.join("machines").join("vm1");
        fs::create_dir_all(&vm_dir).expect("create vm dir");

        let mut spec = test_spec(Vec::new());
        spec.folder_only_entries = &["config", "machines"];
        let env = test_env_with_home(&home);
        let policy = ValidationPolicy::new().with_allowed_sockets(RULES);

        let commands_sock = vm_dir.join("commands");
        let listener = uds_windows::UnixListener::bind(&commands_sock).expect("bind windows af_unix socket");

        // Live declared AF_UNIX socket is accepted.
        assert!(prepare_root_with_validation(&profile, &spec, &policy, &env, None).is_ok());

        // Stale declared AF_UNIX socket after listener exits is also accepted.
        drop(listener);
        assert!(prepare_root_with_validation(&profile, &spec, &policy, &env, None).is_ok());

        // Missing root_dir from folder_only_entries rejects the nested socket.
        let spec_without = test_spec(Vec::new());
        assert!(matches!(prepare_root_with_validation(&profile, &spec_without, &policy, &env, None), Err(ProfileError::SymlinkEntry(_))));

        // Wrong depth (depth 0) is rejected.
        let shallow_sock = profile.join("machines").join("commands");
        let _l_shallow = uds_windows::UnixListener::bind(&shallow_sock).expect("bind shallow af_unix socket");
        assert!(matches!(prepare_root_with_validation(&profile, &spec, &policy, &env, None), Err(ProfileError::SymlinkEntry(_))));
        fs::remove_file(&shallow_sock).expect("remove shallow af_unix socket");

        // Undeclared name at right depth is rejected even with "" in name_suffixes.
        let other_sock = vm_dir.join("other");
        let _l_other = uds_windows::UnixListener::bind(&other_sock).expect("bind undeclared af_unix socket");
        assert!(matches!(prepare_root_with_validation(&profile, &spec, &policy, &env, None), Err(ProfileError::SymlinkEntry(_))));
    }
}
