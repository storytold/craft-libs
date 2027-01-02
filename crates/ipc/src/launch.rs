//! Find and start a Craft app.
//!
//! `resolve` reads the process environment. The decision itself is
//! `resolve_with`, which takes an env map, a home directory, the directory of
//! the running program, the candidate directories, and the folders that hold
//! macOS bundles. Tests call that function, so they do not change the process
//! environment and do not find the apps installed on the computer.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::client::{Client, HelloClient};
use crate::error::LinkError;
use crate::trust;
use crate::{Discovery, InstanceRecord, RuntimeDir};

const RECORD_WAIT: Duration = Duration::from_secs(15);
const RECORD_POLL: Duration = Duration::from_millis(50);
/// Largest `installed.json` that is read.
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;

/// Progress reported by [`launch_at`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Spawned,
    RecordSeen,
    HelloOk,
}

/// Find the binary for `app` from the process environment.
pub fn resolve(app: &str) -> Result<PathBuf, LinkError> {
    let env = env_of(std::env::vars_os());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let exe_dir = std::env::current_exe().ok().and_then(|path| path.parent().map(Path::to_path_buf));
    let search = default_search_dirs(home.as_deref());
    let bundles = default_bundle_dirs(home.as_deref());
    resolve_with(app, &env, home.as_deref(), exe_dir.as_deref(), &search, &bundles)
}

/// Environment variables by name. The values stay as they are, because a path need not be Unicode. A
/// name that is not Unicode is left out. Windows ignores the case of a name (`Path`), so there the
/// names are in capitals.
type Env = BTreeMap<String, OsString>;

fn env_of(vars: impl Iterator<Item = (OsString, OsString)>) -> Env {
    vars.filter_map(|(key, value)| {
        let key = key.into_string().ok()?;
        Some((if cfg!(windows) { key.to_uppercase() } else { key }, value))
    })
    .collect()
}

/// [`resolve`] then [`launch_at`] with no args and the real runtime directory.
pub fn launch(app: &str, extra_env: &[(&str, &str)]) -> Result<InstanceRecord, LinkError> {
    let bin = resolve(app)?;
    launch_at(app, &bin, &[], extra_env, None, &mut |_| {})
}

/// Spawn `bin` and wait until its discovery record answers `link.hello`.
///
/// `extra_env` is applied with [`Command::env`]. This function does not mint
/// an activation token. `XDG_ACTIVATION_TOKEN` and `DESKTOP_STARTUP_ID` are
/// passed through when the caller puts them in `extra_env`.
///
/// `runtime` `None` scans [`RuntimeDir::resolve`]. The returned record is one
/// this function observed for the spawned pid.
pub fn launch_at(
    app: &str,
    bin: &Path,
    args: &[OsString],
    extra_env: &[(&str, &str)],
    runtime: Option<&RuntimeDir>,
    on_phase: &mut dyn FnMut(Phase),
) -> Result<InstanceRecord, LinkError> {
    launch_at_within(app, bin, args, extra_env, runtime, Duration::from_secs(crate::wire::REPLY_DEADLINE_SECS), on_phase)
}

/// Like [`launch_at`], and the program has `answer_timeout` for each of its two answers, to `auth` and
/// to `link.hello`. It is at most [`wire::REPLY_DEADLINE_SECS`](crate::wire::REPLY_DEADLINE_SECS). The
/// wait for the discovery record before that is up to 15 seconds and does not depend on it.
pub fn launch_at_within(
    app: &str,
    bin: &Path,
    args: &[OsString],
    extra_env: &[(&str, &str)],
    runtime: Option<&RuntimeDir>,
    answer_timeout: Duration,
    on_phase: &mut dyn FnMut(Phase),
) -> Result<InstanceRecord, LinkError> {
    // `resolve` already checked `bin`. The caller may pass any path, and time has passed.
    trust::check_executable(bin)?;
    let mut cmd = Command::new(bin);
    cmd.args(args);
    // The launched app gets its package manager setting from its own wrapper, not from this
    // process: craft_update::distribution's MANAGED_BY_VAR and MANAGED_HINT_VAR (craft-ipc
    // doesn't depend on craft-update). `extra_env` can still set them.
    cmd.env_remove("CRAFT_UPDATE_MANAGED_BY").env_remove("CRAFT_UPDATE_MANAGED_HINT");
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    // A new process group. The child is not in this process's group.
    // The waiter thread reaps it. kill_on_drop stays off.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(LinkError::io)?;
    let pid = child.id();
    std::thread::Builder::new()
        .name("craft-ipc-wait".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .map_err(LinkError::io)?;
    on_phase(Phase::Spawned);
    if let Some(dir) = runtime {
        finish_launch(app, pid, dir, answer_timeout, on_phase)
    } else {
        let owned = RuntimeDir::resolve()?;
        finish_launch(app, pid, &owned, answer_timeout, on_phase)
    }
}

fn finish_launch(
    app: &str,
    pid: u32,
    dir: &RuntimeDir,
    answer_timeout: Duration,
    on_phase: &mut dyn FnMut(Phase),
) -> Result<InstanceRecord, LinkError> {
    let record = wait_for_record(dir, app, pid)?;
    on_phase(Phase::RecordSeen);
    greet(&record, app, answer_timeout)?;
    on_phase(Phase::HelloOk);
    Ok(record)
}

fn wait_for_record(dir: &RuntimeDir, app: &str, pid: u32) -> Result<InstanceRecord, LinkError> {
    let deadline = Instant::now() + RECORD_WAIT;
    loop {
        let records = Discovery::scan(dir)?;
        if let Some(record) = records.into_iter().find(|record| record.app == app && record.pid == pid) {
            return Ok(record);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(LinkError::Timeout);
        }
        std::thread::sleep(RECORD_POLL.min(deadline.saturating_duration_since(now)));
    }
}

fn greet(record: &InstanceRecord, app: &str, answer_timeout: Duration) -> Result<(), LinkError> {
    let mut client = Client::connect_within(record, answer_timeout).map_err(as_not_ready)?;
    let identity = HelloClient {
        app: app.to_string(),
        app_version: "launch".into(),
        pid: std::process::id(),
        instance: crate::random_uuid().map_err(as_not_ready)?,
        protocol_min: crate::wire::PROTOCOL_MIN,
        protocol_max: crate::wire::PROTOCOL_MAX,
    };
    client.hello(&identity).map_err(as_not_ready)?;
    Ok(())
}

fn as_not_ready(err: LinkError) -> LinkError {
    match err {
        LinkError::Timeout => LinkError::Timeout,
        LinkError::NotReady(_) => err,
        other => LinkError::NotReady(other.to_string()),
    }
}

fn resolve_with(
    app: &str,
    env: &Env,
    home: Option<&Path>,
    exe_dir: Option<&Path>,
    search_dirs: &[PathBuf],
    bundle_dirs: &[PathBuf],
) -> Result<PathBuf, LinkError> {
    if let Some(found) = env_override(app, env) {
        return found;
    }
    if let Some(manifest) = manifest_path(env, home, exe_dir)
        && let Some(bin) = from_manifest(app, &manifest)
    {
        return Ok(bin);
    }
    if let Some(bin) = from_path_env(app, std::env::consts::EXE_SUFFIX, env) {
        return Ok(bin);
    }
    for dir in search_dirs {
        if let Some(bin) = search_dir(app, dir) {
            return Ok(bin);
        }
    }
    for dir in bundle_dirs {
        if let Some(bin) = bundle_program(app, dir) {
            return Ok(bin);
        }
    }
    Err(LinkError::NotInstalled { app: app.to_string() })
}

/// `CRAFT_<APP>_BIN`. Set means authoritative, including a missing file.
fn env_override(app: &str, env: &Env) -> Option<Result<PathBuf, LinkError>> {
    let value = env.get(&bin_env_key(app))?;
    let path = PathBuf::from(value);
    if !path.is_file() {
        return Some(Err(LinkError::NotInstalled { app: app.to_string() }));
    }
    Some(trust::check_executable(&path).map(|()| path))
}

fn bin_env_key(app: &str) -> String {
    let mut key = String::from("CRAFT_");
    for byte in app.bytes() {
        if byte.is_ascii_alphanumeric() {
            key.push(byte.to_ascii_uppercase() as char);
        } else {
            key.push('_');
        }
    }
    key.push_str("_BIN");
    key
}

fn manifest_path(env: &Env, home: Option<&Path>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = exe_dir
        && dir.join("portable.txt").is_file()
    {
        return Some(dir.join("ArtCraftLauncherData").join("data").join("installed.json"));
    }
    Some(data_dir(env, home)?.join(launcher_dir_name()).join("installed.json"))
}

fn launcher_dir_name() -> &'static str {
    if cfg!(any(target_os = "macos", windows)) { "ArtCraft Launcher" } else { "artcraft-launcher" }
}

fn data_dir(env: &Env, home: Option<&Path>) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        linux_data_dir(env, home)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = env;
        home.map(|dir| dir.join("Library").join("Application Support"))
    }
    #[cfg(windows)]
    {
        let _ = home;
        env.get("LOCALAPPDATA").map(PathBuf::from).filter(|path| path.is_absolute())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (env, home);
        None
    }
}

#[cfg(target_os = "linux")]
fn linux_data_dir(env: &Env, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(xdg) = env.get("XDG_DATA_HOME") {
        let path = PathBuf::from(xdg);
        if path.is_absolute() {
            return Some(path);
        }
    }
    home.map(|dir| dir.join(".local").join("share"))
}

/// Only `path` is required. An unknown `kind` is ignored. A path that is not a file is skipped.
/// So is a manifest that is not a file or is larger than [`MAX_MANIFEST_BYTES`].
fn from_manifest(app: &str, path: &Path) -> Option<PathBuf> {
    let bytes = crate::fsopen::read_regular(path, MAX_MANIFEST_BYTES).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let text = value.get("apps")?.get(app)?.get("path")?.as_str()?;
    let bin = PathBuf::from(text);
    trust::check_executable(&bin).is_ok().then_some(bin)
}

/// The program `{app}{suffix}` in a folder of `PATH`, or `{app}` in a folder without it. `suffix` is
/// `.exe` on Windows and empty elsewhere. A `PATH` entry that is empty or relative names the current
/// directory, so it is skipped.
fn from_path_env(app: &str, suffix: &str, env: &Env) -> Option<PathBuf> {
    let name = format!("{app}{suffix}");
    let path = env.get("PATH")?;
    for dir in std::env::split_paths(path) {
        if !dir.is_absolute() {
            continue;
        }
        let candidates = [dir.join(&name), dir.join(app)];
        if let Some(found) = candidates.into_iter().find(|candidate| trust::check_executable(candidate).is_ok()) {
            return Some(found);
        }
    }
    None
}

fn default_search_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let mut dirs = Vec::new();
        if let Some(home) = home {
            dirs.push(home.join("Applications"));
            dirs.push(home.join("AppImages"));
            dirs.push(home.join(".local").join("bin"));
        }
        dirs.push(PathBuf::from("/usr/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = home;
        Vec::new()
    }
}

fn search_dir(app: &str, dir: &Path) -> Option<PathBuf> {
    let exact = dir.join(app);
    if trust::check_executable(&exact).is_ok() {
        return Some(exact);
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut names = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().into_string() else { continue };
        if is_appimage(app, &name) {
            names.push(name);
        }
    }
    names.sort();
    for name in names {
        let path = dir.join(name);
        if trust::check_executable(&path).is_ok() {
            return Some(path);
        }
    }
    None
}

/// `{app}.appimage` in any ASCII case, or a name that starts with `{app}-` and ends with `.AppImage`.
fn is_appimage(app: &str, name: &str) -> bool {
    const EXT: &str = ".appimage";
    let Some(split) = name.len().checked_sub(EXT.len()) else {
        return false;
    };
    let Some(ext) = name.get(split..) else {
        return false;
    };
    let Some(base) = name.get(..split) else {
        return false;
    };
    if !ext.eq_ignore_ascii_case(EXT) {
        return false;
    }
    if base.eq_ignore_ascii_case(app) {
        return true;
    }
    let mut prefix = String::with_capacity(app.len() + 1);
    prefix.push_str(app);
    prefix.push('-');
    name.starts_with(&prefix)
}

/// An id that ends with `craft` becomes `PrefixCraft` (`filmcraft` to `FilmCraft`).
/// Used by the macOS bundle search. Linux resolves AppImages without this name.
fn display_name(app: &str) -> String {
    if let Some(prefix) = app.strip_suffix("craft") {
        let mut name = String::new();
        let mut chars = prefix.chars();
        if let Some(first) = chars.next() {
            name.push(first.to_ascii_uppercase());
            name.push_str(chars.as_str());
        }
        name.push_str("Craft");
        return name;
    }
    let mut chars = app.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut name = String::new();
    name.push(first.to_ascii_uppercase());
    name.push_str(chars.as_str());
    name
}

/// The folders that hold macOS bundles, and none on other platforms.
/// Windows uninstall-registry lookup is not implemented (no winreg).
/// PATH, `CRAFT_<APP>_BIN`, and `installed.json` still apply on Windows.
fn default_bundle_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let mut dirs = vec![PathBuf::from("/Applications")];
    dirs.extend(home.map(|home| home.join("Applications")));
    dirs
}

/// The program inside `app`'s macOS bundle in `dir`.
fn bundle_program(app: &str, dir: &Path) -> Option<PathBuf> {
    let bundle = dir.join(format!("{}.app", display_name(app)));
    if !bundle.is_dir() {
        return None;
    }
    let exe = bundle.join("Contents").join("MacOS").join(app);
    trust::check_executable(&exe).is_ok().then_some(exe)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    struct Tmp {
        path: PathBuf,
    }

    impl Tmp {
        fn new(label: &str) -> Self {
            let mut bytes = [0u8; 4];
            getrandom::getrandom(&mut bytes).unwrap();
            let path = std::env::temp_dir().join(format!("cl-{label}-{}", crate::auth::encode_hex(&bytes)));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, b"bin").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// Mode of the directory that holds `path`, for the trust tests.
    #[cfg(unix)]
    fn chmod(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_found_when_the_environment_is_not_unicode() {
        use std::os::unix::ffi::OsStringExt;
        let root = Tmp::new("bytes");
        let bin = root.path().join("bin").join("effectcraft");
        touch(&bin);
        // The folder that a conversion to text would search in place of the first one.
        let bytes = |name: &[u8]| [root.path().as_os_str().as_encoded_bytes(), b"/", name].concat();
        touch(&root.path().join("caf\u{fffd}").join("effectcraft"));
        let path = [bytes(b"caf\xe9"), bytes(b"bin")].join(&b':');
        let vars = [("PATH".into(), OsString::from_vec(path)), ("NAME".into(), OsString::from_vec(b"\xff".to_vec()))];
        let env = super::env_of(vars.into_iter());
        assert_eq!(super::resolve_with("effectcraft", &env, None, None, &[], &[]).unwrap(), bin);
    }

    #[test]
    fn a_program_with_the_file_extension_of_the_system_is_found_on_path() {
        let root = Tmp::new("suffix");
        let bin = root.path().join("effectcraft.exe");
        touch(&bin);
        let env = env_map(&[("PATH", root.path().to_str().unwrap())]);
        assert_eq!(super::from_path_env("effectcraft", ".exe", &env), Some(bin));
        assert_eq!(super::from_path_env("effectcraft", "", &env), None);
        // Windows names the variable `Path`.
        let env = super::env_of([("Path".into(), "folder".into())].into_iter());
        assert_eq!(env.contains_key("PATH"), cfg!(windows));
    }

    #[cfg(unix)]
    #[test]
    fn relative_and_empty_path_entries_are_skipped() {
        let root = Tmp::new("relpath");
        let cwd = std::env::current_dir().unwrap();
        // A program in the current directory must not be found through "" or ".".
        let here = cwd.join(format!("effectcraft-relpath-{}", std::process::id()));
        touch(&here);
        let name = here.file_name().unwrap().to_str().unwrap().to_string();
        let good_dir = root.path().join("bin");
        for path in ["", ".", "./", "bin:", ":bin"] {
            let env = env_map(&[("PATH", path)]);
            let err = super::resolve_with(&name, &env, None, None, &[], &[]);
            assert!(err.is_err(), "PATH={path:?} found {err:?}");
        }
        // An absolute entry later in the list still works.
        touch(&good_dir.join(&name));
        let path = format!(":.:{}", good_dir.display());
        let env = env_map(&[("PATH", path.as_str())]);
        assert_eq!(super::resolve_with(&name, &env, None, None, &[], &[]).unwrap(), good_dir.join(&name));
        std::fs::remove_file(&here).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn loose_programs_and_directories_are_not_run() {
        let root = Tmp::new("loose");
        let bin_dir = root.path().join("bin");
        let bin = bin_dir.join("effectcraft");
        touch(&bin);
        let env = env_map(&[("PATH", bin_dir.to_str().unwrap())]);
        assert!(super::resolve_with("effectcraft", &env, None, None, &[], &[]).is_ok());
        chmod(&bin_dir, 0o777);
        assert!(super::resolve_with("effectcraft", &env, None, None, &[], &[]).is_err(), "world-writable directory");
        // The same holds for the override, the manifest and the fixed search directories.
        let by_env = env_map(&[("CRAFT_EFFECTCRAFT_BIN", bin.to_str().unwrap())]);
        assert!(matches!(super::resolve_with("effectcraft", &by_env, None, None, &[], &[]), Err(LinkError::Refused { .. })));
        assert!(super::resolve_with("effectcraft", &env_map(&[]), None, None, std::slice::from_ref(&bin_dir), &[]).is_err());
        let data = root.path().join("xdg");
        let home = root.path().join("home");
        write_manifest(&installed_manifest(&home, Some(&data)), "effectcraft", &bin);
        let by_manifest = data_env(&data);
        chmod(&bin_dir, 0o755);
        assert_eq!(super::resolve_with("effectcraft", &by_manifest, Some(&home), None, &[], &[]).unwrap(), bin);
        chmod(&bin_dir, 0o777);
        assert!(super::resolve_with("effectcraft", &by_manifest, Some(&home), None, &[], &[]).is_err());
        chmod(&bin_dir, 0o755);
        chmod(&bin, 0o666);
        assert!(super::resolve_with("effectcraft", &env, None, None, &[], &[]).is_err(), "not executable and world-writable");
        chmod(&bin, 0o644);
        assert!(super::resolve_with("effectcraft", &env, None, None, &[], &[]).is_err(), "not executable");
        // A relative override is refused, not run from the current directory.
        let relative = env_map(&[("CRAFT_EFFECTCRAFT_BIN", "Cargo.toml")]);
        assert!(super::resolve_with("effectcraft", &relative, None, None, &[], &[]).is_err());
        // launch_at checks the path too.
        let err = launch_at("effectcraft", &bin, &[], &[], None, &mut |_| {}).unwrap_err();
        assert!(matches!(err, LinkError::Refused { .. }), "{err:?}");
    }

    fn env_map(pairs: &[(&str, &str)]) -> super::Env {
        pairs.iter().map(|(key, value)| ((*key).to_string(), (*value).into())).collect()
    }

    // Independent fixture paths for the launcher's documented native install record.
    fn installed_manifest(home: &Path, xdg: Option<&Path>) -> PathBuf {
        if cfg!(target_os = "macos") {
            home.join("Library/Application Support/ArtCraft Launcher/installed.json")
        } else if cfg!(windows) {
            xdg.unwrap_or(home).join("ArtCraft Launcher/installed.json")
        } else {
            xdg.map_or_else(|| home.join(".local/share"), Path::to_path_buf).join("artcraft-launcher/installed.json")
        }
    }

    fn data_env(data: &Path) -> super::Env {
        let key = if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_DATA_HOME" };
        env_map(&[(key, data.to_str().unwrap())])
    }

    fn write_manifest(path: &Path, app: &str, bin: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let body = serde_json::json!({
            "apps": {
                app: {"kind": "mystery", "path": bin}
            }
        });
        std::fs::write(path, serde_json::to_vec(&body).unwrap()).unwrap();
    }

    #[test]
    fn bin_env_key_uppercases_and_replaces_other_bytes() {
        assert_eq!(super::bin_env_key("effectcraft"), "CRAFT_EFFECTCRAFT_BIN");
        assert_eq!(super::bin_env_key("film-craft"), "CRAFT_FILM_CRAFT_BIN");
    }

    #[test]
    fn display_name_for_craft_apps() {
        assert_eq!(super::display_name("filmcraft"), "FilmCraft");
        assert_eq!(super::display_name("effectcraft"), "EffectCraft");
        assert_eq!(super::display_name("pdfcraft"), "PdfCraft");
    }

    #[test]
    fn appimage_names() {
        assert!(super::is_appimage("effectcraft", "effectcraft.AppImage"));
        assert!(super::is_appimage("effectcraft", "EffectCraft.appimage"));
        assert!(super::is_appimage("effectcraft", "effectcraft-0.8.3-linux-x86_64.AppImage"));
        assert!(!super::is_appimage("effectcraft", "effectcraft-0.8.3.deb"));
        assert!(!super::is_appimage("effectcraft", "not-effectcraft.AppImage"));
        assert!(!super::is_appimage("effectcraft", "effectcraft.AppImage.zsync"));
    }

    #[test]
    fn env_override_missing_file_does_not_fall_through() {
        let root = Tmp::new("miss");
        let missing = root.path().join("nope");
        let real_dir = root.path().join("bin");
        let real = real_dir.join("effectcraft");
        touch(&real);
        let env = env_map(&[("CRAFT_EFFECTCRAFT_BIN", missing.to_str().unwrap()), ("PATH", real_dir.to_str().unwrap())]);
        let err = super::resolve_with("effectcraft", &env, None, None, &[real_dir], &[]).unwrap_err();
        match err {
            LinkError::NotInstalled { app } => assert_eq!(app, "effectcraft"),
            other => panic!("expected NotInstalled, got {other}"),
        }
    }

    #[test]
    fn env_override_existing_file_is_that_path() {
        let root = Tmp::new("envok");
        let bin = root.path().join("custom");
        touch(&bin);
        let env = env_map(&[("CRAFT_EFFECTCRAFT_BIN", bin.to_str().unwrap())]);
        let got = super::resolve_with("effectcraft", &env, None, None, &[], &[]).unwrap();
        assert_eq!(got, bin);
    }

    #[test]
    fn installed_json_supplies_the_path() {
        let root = Tmp::new("man");
        let data = root.path().join("xdg");
        let bin = root.path().join("from-manifest");
        touch(&bin);
        let home = root.path().join("home");
        let manifest = installed_manifest(&home, Some(&data));
        write_manifest(&manifest, "effectcraft", &bin);
        let env = data_env(&data);
        let got = super::resolve_with("effectcraft", &env, Some(&home), None, &[], &[]).unwrap();
        assert_eq!(got, bin);
    }

    #[test]
    fn installed_json_is_read_up_to_the_size_limit() {
        let root = Tmp::new("man-size");
        let bin = root.path().join("from-manifest");
        touch(&bin);
        let manifest = root.path().join("installed.json");
        write_manifest(&manifest, "effectcraft", &bin);
        // Spaces after the JSON value leave the manifest valid.
        let mut bytes = std::fs::read(&manifest).unwrap();
        bytes.resize(usize::try_from(super::MAX_MANIFEST_BYTES).unwrap(), b' ');
        std::fs::write(&manifest, &bytes).unwrap();
        assert_eq!(super::from_manifest("effectcraft", &manifest), Some(bin));
        bytes.push(b' ');
        std::fs::write(&manifest, &bytes).unwrap();
        assert_eq!(super::from_manifest("effectcraft", &manifest), None);
    }

    // The pipe offers a manifest that names a program. A search that read it would return that program.
    #[cfg(unix)]
    #[test]
    fn a_named_pipe_in_place_of_installed_json_is_skipped() {
        let root = Tmp::new("man-pipe");
        let bin = root.path().join("from-manifest");
        touch(&bin);
        let manifest = root.path().join("installed.json");
        write_manifest(&manifest, "effectcraft", &bin);
        assert_eq!(super::from_manifest("effectcraft", &manifest), Some(bin));
        let offered = std::fs::read(&manifest).unwrap();
        std::fs::remove_file(&manifest).unwrap();
        let found = crate::fsopen::with_offered_pipe(&manifest, &offered, || super::from_manifest("effectcraft", &manifest));
        assert_eq!(found, None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn relative_xdg_data_home_uses_home() {
        let root = Tmp::new("rel");
        let home = root.path().join("home");
        let bin = root.path().join("home-bin");
        touch(&bin);
        let manifest = installed_manifest(&home, None);
        write_manifest(&manifest, "effectcraft", &bin);
        let env = env_map(&[("XDG_DATA_HOME", "relative/data")]);
        let got = super::resolve_with("effectcraft", &env, Some(&home), None, &[], &[]).unwrap();
        assert_eq!(got, bin);
    }

    #[cfg(windows)]
    #[test]
    fn relative_localappdata_is_not_used() {
        let env = env_map(&[("LOCALAPPDATA", "relative/data")]);
        assert!(matches!(super::resolve_with("effectcraft", &env, None, None, &[], &[]), Err(LinkError::NotInstalled { .. })));
    }

    #[test]
    fn portable_manifest_wins_over_native_data_directory() {
        let root = Tmp::new("port");
        let exe = root.path().join("exe-dir");
        std::fs::create_dir_all(&exe).unwrap();
        std::fs::write(exe.join("portable.txt"), b"1").unwrap();
        let bin = root.path().join("portable-bin");
        touch(&bin);
        write_manifest(&exe.join("ArtCraftLauncherData").join("data").join("installed.json"), "effectcraft", &bin);
        let xdg = root.path().join("xdg");
        let decoy = root.path().join("decoy-bin");
        touch(&decoy);
        let home = root.path().join("home");
        write_manifest(&installed_manifest(&home, Some(&xdg)), "effectcraft", &decoy);
        let env = data_env(&xdg);
        let got = super::resolve_with("effectcraft", &env, Some(&home), Some(&exe), &[], &[]).unwrap();
        assert_eq!(got, bin);
    }

    #[test]
    fn manifest_directory_is_skipped_for_path() {
        let root = Tmp::new("skip");
        let data = root.path().join("xdg");
        let folder = root.path().join("not-a-file");
        std::fs::create_dir_all(&folder).unwrap();
        let home = root.path().join("home");
        write_manifest(&installed_manifest(&home, Some(&data)), "effectcraft", &folder);
        let bin_dir = root.path().join("bin");
        let bin = bin_dir.join("effectcraft");
        touch(&bin);
        let mut env = data_env(&data);
        env.insert("PATH".into(), bin_dir.to_str().unwrap().into());
        let got = super::resolve_with("effectcraft", &env, Some(&home), None, &[], &[]).unwrap();
        assert_eq!(got, bin);
    }

    #[test]
    fn path_supplies_the_path() {
        let root = Tmp::new("path");
        let bin_dir = root.path().join("bin");
        let bin = bin_dir.join("effectcraft");
        touch(&bin);
        let env = env_map(&[("PATH", bin_dir.to_str().unwrap())]);
        let got = super::resolve_with("effectcraft", &env, None, None, &[], &[]).unwrap();
        assert_eq!(got, bin);
    }

    #[test]
    fn linux_location_supplies_the_path() {
        let root = Tmp::new("fs");
        let apps = root.path().join("Applications");
        let image = apps.join("effectcraft-1.0.0.AppImage");
        touch(&image);
        std::fs::write(apps.join("not-effectcraft.AppImage"), b"no").unwrap();
        let later = root.path().join("usr-bin");
        let exact = later.join("effectcraft");
        touch(&exact);
        let env = env_map(&[("PATH", root.path().join("empty").to_str().unwrap())]);
        let got = super::resolve_with("effectcraft", &env, None, None, &[apps.clone(), later], &[]).unwrap();
        assert_eq!(got, image);
    }

    #[test]
    fn bundle_in_an_application_folder_supplies_the_path() {
        let root = Tmp::new("bundle");
        let shared = root.path().join("Applications");
        let own = root.path().join("home").join("Applications");
        let in_bundle = |dir: &Path| dir.join("EffectCraft.app").join("Contents").join("MacOS").join("effectcraft");
        let env = env_map(&[]);
        let dirs = [shared.clone(), own.clone()];
        let find = || super::resolve_with("effectcraft", &env, None, None, &[], &dirs);
        assert!(matches!(find(), Err(LinkError::NotInstalled { .. })));
        touch(&in_bundle(&own));
        assert_eq!(find().unwrap(), in_bundle(&own));
        // The first folder wins, unless its bundle has no program to run.
        std::fs::create_dir_all(shared.join("EffectCraft.app")).unwrap();
        assert_eq!(find().unwrap(), in_bundle(&own));
        touch(&in_bundle(&shared));
        assert_eq!(find().unwrap(), in_bundle(&shared));
        #[cfg(unix)]
        {
            chmod(&in_bundle(&shared), 0o644);
            assert_eq!(find().unwrap(), in_bundle(&own), "not executable");
        }
        // A program on PATH is used before any bundle.
        let bin_dir = root.path().join("bin");
        let bin = bin_dir.join("effectcraft");
        touch(&bin);
        let env = env_map(&[("PATH", bin_dir.to_str().unwrap())]);
        assert_eq!(super::resolve_with("effectcraft", &env, None, None, &[], &dirs).unwrap(), bin);
    }

    #[test]
    fn application_folders_are_searched_on_macos_only() {
        let home = Path::new("/home-of-the-test");
        let dirs = default_bundle_dirs(Some(home));
        if cfg!(target_os = "macos") {
            assert_eq!(dirs, [PathBuf::from("/Applications"), home.join("Applications")]);
            assert_eq!(default_bundle_dirs(None), [PathBuf::from("/Applications")]);
        } else {
            assert!(dirs.is_empty(), "{dirs:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn launch_at_reaches_hello() {
        // The child branch returns at once when CRAFT_LAUNCH_DIR is unset.
        // A normal cargo test takes the parent path and does not park.
        if let Ok(dir) = std::env::var("CRAFT_LAUNCH_DIR") {
            child_launch(&dir);
        }
        parent_launch(None);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_publishes_its_record_and_does_not_answer_in_time_is_a_timeout() {
        // No time at all, so the result does not depend on how fast the child is.
        parent_launch(Some(Duration::ZERO));
    }

    #[cfg(unix)]
    fn child_launch(dir: &str) -> ! {
        use std::io::BufReader;
        use std::os::unix::net::UnixListener;

        let runtime = RuntimeDir::at(dir).unwrap();
        let app = "effectcraft";
        let pid = std::process::id();
        std::fs::write(runtime.path().join("child.pid"), pid.to_string()).unwrap();
        // The parent scans meanwhile, and deletes a socket whose lock nobody holds.
        let claim = Discovery::claim(&runtime, app, pid).unwrap();
        let sock = runtime.socket_file(app, pid);
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        crate::discovery::enforce_mode(&sock, 0o600).unwrap();
        let endpoint = runtime.unix_endpoint(app, pid).unwrap();
        let record = InstanceRecord::new(app, "0.8.3", pid, endpoint).unwrap();
        let published = claim.publish(record.clone()).unwrap();
        std::fs::write(runtime.path().join("ready"), pid.to_string()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut reader = BufReader::new(stream);
        let auth = crate::wire::read_line(&mut reader, crate::wire::MAX_LINE).unwrap().unwrap();
        let auth_value: Value = serde_json::from_slice(&auth).unwrap();
        assert_eq!(auth_value["method"], "auth");
        assert_eq!(auth_value["params"]["token"], record.token);
        crate::wire::write_line(reader.get_mut(), &crate::wire::auth_success(&serde_json::json!(0))).unwrap();
        let hello = crate::wire::read_line(&mut reader, crate::wire::MAX_LINE).unwrap().unwrap();
        let hello_value: Value = serde_json::from_slice(&hello).unwrap();
        assert_eq!(hello_value["method"], "link.hello");
        let id = hello_value.get("id").cloned().unwrap_or(serde_json::json!(1));
        let result = serde_json::json!({
            "app": app,
            "app_version": record.app_version,
            "pid": record.pid,
            "instance": record.instance,
            "protocol": 1,
        });
        crate::wire::write_line(reader.get_mut(), &crate::wire::reply_ok(&id, result)).unwrap();
        let _keep = (published, listener, reader);
        // park can wake without an unpark. Loop so Drop does not run until SIGKILL.
        loop {
            std::thread::park();
        }
    }

    /// Launch the child. `answer_timeout` is for a launch that is expected to run out of time.
    #[cfg(unix)]
    fn parent_launch(answer_timeout: Option<Duration>) {
        let _spawning = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut bytes = [0u8; 4];
        getrandom::getrandom(&mut bytes).unwrap();
        let path = std::env::temp_dir().join(format!("cl-launch-{}", crate::auth::encode_hex(&bytes)));
        let _ = std::fs::remove_dir_all(&path);
        let runtime = RuntimeDir::at(&path).unwrap();
        let _cleanup = LaunchCleanup { dir: path.clone() };
        let exe = std::env::current_exe().unwrap();
        let args = vec![OsString::from("--exact"), OsString::from("launch::tests::launch_at_reaches_hello"), OsString::from("--test-threads=1")];
        let dir_text = path.to_str().unwrap();
        let mut phases = Vec::new();
        // The test binary can sit on a file system that marks every file 0777, and `launch_at`
        // refuses such a program. A private launcher script that execs it keeps the pid.
        let script = path.join("launcher");
        std::fs::write(&script, format!("#!/bin/sh\nexec '{}' \"$@\"\n", exe.display())).unwrap();
        chmod(&script, 0o755);
        let env = [("CRAFT_LAUNCH_DIR", dir_text)];
        let mut on_phase = |phase: Phase| phases.push(phase);
        if let Some(limit) = answer_timeout {
            let result = launch_at_within("effectcraft", &script, &args, &env, Some(&runtime), limit, &mut on_phase);
            assert!(matches!(result, Err(LinkError::Timeout)), "{result:?}");
            assert_eq!(phases, vec![Phase::Spawned, Phase::RecordSeen]);
            return;
        }
        let result = launch_at("effectcraft", &script, &args, &env, Some(&runtime), &mut on_phase);
        let record = result.unwrap_or_else(|err| panic!("launch_at failed: {err}; phases={phases:?}"));
        assert_eq!(phases, vec![Phase::Spawned, Phase::RecordSeen, Phase::HelloOk]);
        let ready = std::fs::read_to_string(path.join("ready")).unwrap();
        let child_pid: u32 = ready.trim().parse().unwrap();
        assert_eq!(record.pid, child_pid);
        assert_eq!(record.app, "effectcraft");
    }

    #[cfg(unix)]
    struct LaunchCleanup {
        dir: PathBuf,
    }

    #[cfg(unix)]
    impl Drop for LaunchCleanup {
        fn drop(&mut self) {
            kill_recorded(&self.dir);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[cfg(unix)]
    fn kill_recorded(dir: &Path) {
        for name in ["child.pid", "ready"] {
            let Ok(text) = std::fs::read_to_string(dir.join(name)) else { continue };
            let Ok(pid) = text.trim().parse::<u32>() else { continue };
            let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
            let proc = PathBuf::from(format!("/proc/{pid}"));
            let deadline = Instant::now() + Duration::from_secs(2);
            while proc.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            return;
        }
    }
}
