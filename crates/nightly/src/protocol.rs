use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::env::{Env, SystemEnv};
use crate::error::ProfileError;

/// CLI flag naming the launch profile contract (for example `nightly-v1`).
pub const LAUNCH_PROFILE_FLAG: &str = "--launch-profile";

/// CLI flag specifying the isolated profile root directory.
pub const PROFILE_ROOT_FLAG: &str = "--profile-root";

/// Contract identifier for the v1 nightly profile isolation protocol.
pub const NIGHTLY_V1_CONTRACT: &str = "nightly-v1";

/// Returns the reverse-DNS nightly package identifier for `app_id`,
/// e.g. `ai.storyteller.photocraft.nightly`.
pub fn nightly_package_id(app_id: &str) -> String {
    format!("ai.storyteller.{app_id}.nightly")
}

/// Returns the Flatpak application ID for the nightly build of `app_id`,
/// replacing `-` with `_` in `app_id` before `.nightly`
/// (e.g. `craft-anything` -> `ai.storyteller.craft_anything.nightly`).
pub fn nightly_flatpak_id(app_id: &str) -> String {
    let normalized = app_id.replace('-', "_");
    format!("ai.storyteller.{normalized}.nightly")
}

/// Resolves the deterministic per-OS canonical nightly profile root for `app_id`.
///
/// Both direct nightly launches and ArtCraft Launcher share this default location so users
/// keep one consistent nightly profile regardless of how they opened the app:
/// - Inside a Nightly Flatpak (`FLATPAK_ID == nightly_flatpak_id(app_id)`):
///   `${XDG_DATA_HOME:-$HOME/.local/share}/<nightly_package_id>`
/// - Linux / BSD: `${XDG_DATA_HOME:-$HOME/.local/share}/ai.storyteller.<app_id>.nightly`
/// - macOS: `$HOME/Library/Application Support/ai.storyteller.<app_id>.nightly`
/// - Windows: `%LOCALAPPDATA%\ArtCraft\Nightly\<app_id>`
///   (falling back to `%USERPROFILE%\AppData\Local\ArtCraft\Nightly\<app_id>`)
pub fn canonical_profile_root(app_id: &str) -> Result<PathBuf, ProfileError> {
    canonical_profile_root_with_env(app_id, &SystemEnv)
}

/// Builds the CLI argument vector for launching a nightly app from ArtCraft Launcher:
/// `["--launch-profile", "nightly-v1", "--profile-root", <profile_root>, "--", <user_args...>]`.
pub fn launch_arguments(profile_root: &Path, user_args: &[OsString]) -> Vec<OsString> {
    let mut args = Vec::with_capacity(5 + user_args.len());
    args.push(OsString::from(LAUNCH_PROFILE_FLAG));
    args.push(OsString::from(NIGHTLY_V1_CONTRACT));
    args.push(OsString::from(PROFILE_ROOT_FLAG));
    args.push(profile_root.as_os_str().to_os_string());
    args.push(OsString::from("--"));
    args.extend(user_args.iter().cloned());
    args
}

/// Builds the CLI argument vector for querying a nightly app's version:
/// `["--launch-profile", "nightly-v1", "--profile-root", <profile_root>, "--version"]`.
///
/// Unlike [`launch_arguments`], no `--` separator is added, since `--version` after the
/// separator is a literal file name.
pub fn version_query_arguments(profile_root: &Path) -> Vec<OsString> {
    vec![
        OsString::from(LAUNCH_PROFILE_FLAG),
        OsString::from(NIGHTLY_V1_CONTRACT),
        OsString::from(PROFILE_ROOT_FLAG),
        profile_root.as_os_str().to_os_string(),
        OsString::from("--version"),
    ]
}

pub(crate) fn validate_app_id(app_id: &str) -> Result<(), ProfileError> {
    if app_id.is_empty() || app_id == "." || app_id == ".." || !app_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
        return Err(ProfileError::InvalidAppId(app_id.to_owned()));
    }
    Ok(())
}

pub(crate) fn canonical_profile_root_with_env(app_id: &str, env: &dyn Env) -> Result<PathBuf, ProfileError> {
    validate_app_id(app_id)?;
    let package_id = nightly_package_id(app_id);

    #[cfg(not(target_os = "windows"))]
    if is_nightly_flatpak(app_id, env) {
        return xdg_data_dir(env).map(|base| base.join(&package_id));
    }

    #[cfg(target_os = "windows")]
    {
        let _ = package_id;
        windows_local_app_data(env).map(|base| base.join("ArtCraft").join("Nightly").join(app_id))
    }

    #[cfg(target_os = "macos")]
    {
        home_dir(env).map(|home| home.join("Library").join("Application Support").join(&package_id))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        xdg_data_dir(env).map(|base| base.join(&package_id))
    }

    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = (env, package_id);
        Err(ProfileError::MissingHomeDirectory)
    }
}

#[cfg(not(target_os = "windows"))]
fn is_nightly_flatpak(app_id: &str, env: &dyn Env) -> bool {
    let expected = nightly_flatpak_id(app_id);
    // flatpak/inherited-id: allow(only this app's own nightly id counts, and the folder is the same outside a sandbox on Linux)
    env.var_os("FLATPAK_ID").and_then(|v| v.into_string().ok()).as_deref() == Some(expected.as_str())
}

#[cfg(not(target_os = "windows"))]
fn xdg_data_dir(env: &dyn Env) -> Result<PathBuf, ProfileError> {
    if let Some(xdg) = non_empty_abs_env(env, "XDG_DATA_HOME") {
        return Ok(xdg);
    }
    Ok(home_dir(env)?.join(".local").join("share"))
}

#[cfg(not(target_os = "windows"))]
fn home_dir(env: &dyn Env) -> Result<PathBuf, ProfileError> {
    non_empty_abs_env(env, "HOME").ok_or(ProfileError::MissingHomeDirectory)
}

#[cfg(target_os = "windows")]
fn windows_local_app_data(env: &dyn Env) -> Result<PathBuf, ProfileError> {
    if let Some(local) = non_empty_abs_env(env, "LOCALAPPDATA") {
        return Ok(local);
    }
    let user_profile = non_empty_abs_env(env, "USERPROFILE").ok_or(ProfileError::MissingHomeDirectory)?;
    Ok(user_profile.join("AppData").join("Local"))
}

pub(crate) fn non_empty_abs_env(env: &dyn Env, key: &str) -> Option<PathBuf> {
    let value = env.var_os(key)?;
    if value.is_empty() {
        return None;
    }
    let path = PathBuf::from(value);
    if path.is_absolute() { Some(path) } else { None }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use crate::env::TestEnv;
    use crate::protocol::{
        LAUNCH_PROFILE_FLAG, NIGHTLY_V1_CONTRACT, PROFILE_ROOT_FLAG, canonical_profile_root_with_env, launch_arguments, nightly_flatpak_id,
        nightly_package_id,
    };

    #[test]
    fn nightly_ids_format_correctly() {
        assert_eq!(nightly_package_id("photocraft"), "ai.storyteller.photocraft.nightly");
        assert_eq!(nightly_package_id("craft-anything"), "ai.storyteller.craft-anything.nightly");
        assert_eq!(nightly_flatpak_id("craft-anything"), "ai.storyteller.craft_anything.nightly");
        assert_eq!(nightly_flatpak_id("photocraft"), "ai.storyteller.photocraft.nightly");
    }

    #[test]
    fn launch_arguments_builds_expected_vector() {
        let args = launch_arguments(Path::new("/tmp/craft-prof"), &[OsString::from("doc.pdf"), OsString::from("--flag")]);
        assert_eq!(
            args,
            vec![
                OsString::from(LAUNCH_PROFILE_FLAG),
                OsString::from(NIGHTLY_V1_CONTRACT),
                OsString::from(PROFILE_ROOT_FLAG),
                OsString::from("/tmp/craft-prof"),
                OsString::from("--"),
                OsString::from("doc.pdf"),
                OsString::from("--flag"),
            ]
        );
    }

    #[test]
    fn invalid_app_id_is_rejected() {
        let env = TestEnv::new().with_var("HOME", "/home/tester");
        assert!(canonical_profile_root_with_env("", &env).is_err());
        assert!(canonical_profile_root_with_env("../escape", &env).is_err());
        assert!(canonical_profile_root_with_env("a/b", &env).is_err());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn canonical_root_uses_xdg_or_home_on_linux() {
        let env_xdg = TestEnv::new().with_var("HOME", "/home/tester").with_var("XDG_DATA_HOME", "/custom/data");
        assert_eq!(
            canonical_profile_root_with_env("photocraft", &env_xdg).expect("xdg root"),
            PathBuf::from("/custom/data/ai.storyteller.photocraft.nightly")
        );

        let env_home = TestEnv::new().with_var("HOME", "/home/tester");
        assert_eq!(
            canonical_profile_root_with_env("photocraft", &env_home).expect("home root"),
            PathBuf::from("/home/tester/.local/share/ai.storyteller.photocraft.nightly")
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn canonical_root_inside_nightly_flatpak_uses_sandbox_xdg() {
        let env = TestEnv::new()
            .with_var("FLATPAK_ID", "ai.storyteller.craft_anything.nightly")
            .with_var("HOME", "/home/tester")
            .with_var("XDG_DATA_HOME", "/home/tester/.var/app/ai.storyteller.craft_anything.nightly/data");
        assert_eq!(
            canonical_profile_root_with_env("craft-anything", &env).expect("flatpak root"),
            PathBuf::from("/home/tester/.var/app/ai.storyteller.craft_anything.nightly/data/ai.storyteller.craft-anything.nightly")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn canonical_root_uses_application_support_on_macos() {
        let env = TestEnv::new().with_var("HOME", "/Users/tester");
        assert_eq!(
            canonical_profile_root_with_env("photocraft", &env).expect("macos root"),
            PathBuf::from("/Users/tester/Library/Application Support/ai.storyteller.photocraft.nightly")
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn canonical_root_uses_localappdata_or_userprofile_on_windows() {
        let env_local = TestEnv::new().with_var("LOCALAPPDATA", r"C:\Users\tester\AppData\Local");
        assert_eq!(
            canonical_profile_root_with_env("photocraft", &env_local).expect("localappdata root"),
            PathBuf::from(r"C:\Users\tester\AppData\Local\ArtCraft\Nightly\photocraft")
        );

        let env_profile = TestEnv::new().with_var("USERPROFILE", r"C:\Users\tester");
        assert_eq!(
            canonical_profile_root_with_env("photocraft", &env_profile).expect("userprofile root"),
            PathBuf::from(r"C:\Users\tester\AppData\Local\ArtCraft\Nightly\photocraft")
        );
    }
}
