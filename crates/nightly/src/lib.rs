#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Self-contained nightly profile isolation for ArtCraft Launcher and Craft desktop apps.
//!
//! `craft-nightly` defines the shared `nightly-v1` launch protocol, deterministic per-OS
//! canonical nightly profile roots, startup CLI/environment parsing, process-wide `OnceLock`
//! state, and a parameterized filesystem/environment security fence that prevents nightly builds
//! from touching stable user data.
//!
//! Direct launches of a nightly binary automatically self-isolate into [`canonical_profile_root`]
//! while preserving all user arguments, so direct launches and ArtCraft Launcher share the same
//! default nightly profile without refusing direct startup. See the crate README for
//! the consumer rollout and existing-profile preservation contract.

mod env;
mod error;
mod protocol;
mod startup;
mod validate;

use std::ffi::OsString;
use std::path::Path;
use std::sync::OnceLock;

pub use error::ProfileError;
pub use protocol::{
    LAUNCH_PROFILE_FLAG, NIGHTLY_V1_CONTRACT, PROFILE_ROOT_FLAG, canonical_profile_root, launch_arguments, nightly_flatpak_id, nightly_package_id,
    version_query_arguments,
};
pub use startup::{BuildFlavor, Launch, Profile, StartupOptions, parse_startup};
pub use validate::{
    AllowedSocketDir, AppProfileSpec, PortableLayoutPolicy, ValidationPolicy, validate_and_prepare_root, validate_and_prepare_root_with_policy,
    validate_and_prepare_root_with_validation,
};

static CURRENT_PROFILE: OnceLock<Profile> = OnceLock::new();

/// Parses startup arguments for `flavor`, validates and prepares the isolated profile root when
/// running as [`BuildFlavor::NightlyV1`], installs the resolved [`Profile`] into the process-wide
/// `OnceLock`, and returns the [`Launch`] summary. Version-only queries perform no filesystem
/// preparation and do not install a profile. Callers must exit before initializing data paths.
///
/// Pass `std::env::args_os().skip(1)` as `args`.
pub fn prepare_launch(
    flavor: BuildFlavor,
    spec: &AppProfileSpec,
    args: impl IntoIterator<Item = OsString>,
    options: &StartupOptions,
) -> Result<Launch, ProfileError> {
    prepare_launch_with_policy(flavor, spec, &PortableLayoutPolicy::new(), args, options)
}

/// Like [`prepare_launch`], with the application's additional portable storage conventions.
pub fn prepare_launch_with_policy(
    flavor: BuildFlavor,
    spec: &AppProfileSpec,
    policy: &PortableLayoutPolicy,
    args: impl IntoIterator<Item = OsString>,
    options: &StartupOptions,
) -> Result<Launch, ProfileError> {
    let validation = ValidationPolicy::new().with_portable_layout(*policy);
    prepare_launch_with_validation(flavor, spec, &validation, args, options)
}

/// Like [`prepare_launch`], with the application's [`ValidationPolicy`] (portable storage
/// conventions and additional allowed runtime sockets).
pub fn prepare_launch_with_validation(
    flavor: BuildFlavor,
    spec: &AppProfileSpec,
    policy: &ValidationPolicy,
    args: impl IntoIterator<Item = OsString>,
    options: &StartupOptions,
) -> Result<Launch, ProfileError> {
    let mut launch = parse_startup(flavor, spec, args, options)?;
    if launch.is_version_query() {
        return Ok(launch);
    }
    if let Profile::NightlyV1(ref root) = launch.profile {
        let canonical = validate_and_prepare_root_with_validation(root, spec, policy)?;
        launch.profile = Profile::NightlyV1(canonical);
    }

    install_current_profile(&launch.profile)?;
    Ok(launch)
}

/// Returns the process-wide [`Profile`] installed by [`prepare_launch`], if initialized.
pub fn current() -> Option<&'static Profile> {
    CURRENT_PROFILE.get()
}

/// Returns the canonical nightly profile root installed by [`prepare_launch`], or `None`
/// if uninitialized or running as [`Profile::Stable`].
pub fn current_root() -> Option<&'static Path> {
    CURRENT_PROFILE.get().and_then(Profile::root)
}

fn install_current_profile(profile: &Profile) -> Result<(), ProfileError> {
    match CURRENT_PROFILE.set(profile.clone()) {
        Ok(()) => Ok(()),
        Err(_) => match CURRENT_PROFILE.get() {
            Some(existing) if existing == profile => Ok(()),
            _ => Err(ProfileError::AlreadyInitialized),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;

    use crate::{
        AppProfileSpec, BuildFlavor, Profile, StartupOptions, current, current_root, launch_arguments, prepare_launch, version_query_arguments,
    };

    #[test]
    fn prepare_launch_installs_process_wide_nightly_profile() {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!("craft-nightly-prepare-test-{}", std::process::id()));
        let spec = AppProfileSpec {
            app_id: "craft-nightly-test",
            display_name: "Craft Nightly Test",
            stable_dir_names: &["craft-nightly-test-stable"],
            stable_package_id: "ai.storyteller.craft-nightly-test",
            nightly_package_id: "ai.storyteller.craft-nightly-test.nightly",
            profile_root_env: None,
            forbidden_env_vars: &[],
            portable_markers: &[],
            folder_only_entries: &[],
            extra_forbidden_roots: Vec::new(),
        };

        let version =
            prepare_launch(BuildFlavor::NightlyV1, &spec, version_query_arguments(&root), &StartupOptions::default()).expect("version query");
        assert!(version.is_version_query());
        assert!(current().is_none());
        assert!(!root.exists());

        let args = launch_arguments(&root, &[OsString::from("sample.doc")]);
        let launch = prepare_launch(BuildFlavor::NightlyV1, &spec, args, &StartupOptions::default()).expect("prepare_launch");

        let expected_canonical = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        assert_eq!(launch.profile, Profile::NightlyV1(expected_canonical.clone()));
        assert_eq!(launch.passthrough_args, vec![OsString::from("sample.doc")]);
        assert_eq!(current(), Some(&Profile::NightlyV1(expected_canonical.clone())));
        assert_eq!(current_root(), Some(expected_canonical.as_path()));

        let _ = fs::remove_dir_all(&root);
    }
}
