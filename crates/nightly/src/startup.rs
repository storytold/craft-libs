use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::env::{Env, SystemEnv};
use crate::error::ProfileError;
use crate::protocol::{LAUNCH_PROFILE_FLAG, NIGHTLY_V1_CONTRACT, PROFILE_ROOT_FLAG, canonical_profile_root_with_env};
use crate::validate::AppProfileSpec;

/// Build channel flavor compiled into the host binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildFlavor {
    /// Standard release build using the app's normal OS storage directories.
    Stable,
    /// Nightly v1 build using an isolated profile root.
    NightlyV1,
}

/// Resolved runtime profile for the current process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Standard stable profile (no nightly override).
    Stable,
    /// Isolated nightly v1 profile rooted at the contained directory.
    NightlyV1(PathBuf),
}

impl Profile {
    /// Returns the isolated profile root directory when running as a nightly profile.
    pub fn root(&self) -> Option<&Path> {
        match self {
            Self::Stable => None,
            Self::NightlyV1(path) => Some(path.as_path()),
        }
    }

    /// Returns `true` when this profile is a nightly isolated profile.
    pub fn is_nightly(&self) -> bool {
        matches!(self, Self::NightlyV1(_))
    }
}

/// Parsed startup result separating nightly launch metadata from application arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// Resolved profile (stable or nightly v1 with its root path).
    pub profile: Profile,
    /// Application arguments after stripping leading flags and nightly launch protocol flags.
    pub passthrough_args: Vec<OsString>,
    /// Configured leading flags (for example `["--safe-gpu"]`) preserved before `--launch-profile`.
    pub leading_flags: Vec<OsString>,
    /// Whether the explicit launcher `--` separator terminated the nightly protocol header.
    has_launcher_separator: bool,
}

impl Launch {
    /// Returns `true` when the passthrough arguments are a `--version` or `-V` query
    /// A launcher header followed directly by the flag is also a query; after the explicit
    /// literal-file separator `--`, option-looking filenames remain files.
    pub fn is_version_query(&self) -> bool {
        !self.has_launcher_separator
            && self.passthrough_args.len() == 1
            && self.passthrough_args.first().and_then(|arg| arg.to_str()).is_some_and(|arg| matches!(arg, "--version" | "-V"))
    }

    /// Returns `true` when an explicit `--` separator followed the nightly launch protocol header.
    pub fn has_launcher_separator(&self) -> bool {
        self.has_launcher_separator
    }

    /// Returns `passthrough_args`, prepending `"--"` when the launch arrived through the explicit
    /// launcher `--` separator so downstream option parsers treat forwarded file arguments as
    /// positional paths even if they begin with `-`.
    pub fn passthrough_args_with_launcher_separator(&self) -> Vec<OsString> {
        if self.has_launcher_separator {
            let mut args = Vec::with_capacity(self.passthrough_args.len() + 1);
            args.push(OsString::from("--"));
            args.extend(self.passthrough_args.iter().cloned());
            args
        } else {
            self.passthrough_args.clone()
        }
    }
}

/// Startup parsing options supplied by an application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartupOptions {
    /// Leading flags permitted before `--launch-profile` (for example `["--safe-gpu"]`).
    pub allowed_leading_flags: &'static [&'static str],
}

impl StartupOptions {
    /// Creates default startup options with no leading flags.
    pub const fn new() -> Self {
        Self { allowed_leading_flags: &[] }
    }

    /// Creates startup options permitting the given leading flags before `--launch-profile`.
    pub const fn with_leading_flags(allowed_leading_flags: &'static [&'static str]) -> Self {
        Self { allowed_leading_flags }
    }
}

/// Parses startup CLI arguments (excluding `argv[0]`) and environment overrides for `flavor`.
///
/// Pass `std::env::args_os().skip(1)` as `args`.
///
/// Resolution priority for [`BuildFlavor::NightlyV1`]:
/// 1. Explicit CLI `--launch-profile nightly-v1 --profile-root <dir> [-- <args...>]`
///    (cannot be combined with `spec.profile_root_env`).
/// 2. Explicit environment variable override `spec.profile_root_env` when configured and set.
/// 3. Self-isolated direct launch: resolves [`crate::canonical_profile_root`] for `spec.app_id`
///    and preserves all user arguments in `passthrough_args`.
///
/// For [`BuildFlavor::Stable`], nightly CLI flags and `spec.profile_root_env` are rejected.
pub fn parse_startup(
    flavor: BuildFlavor,
    spec: &AppProfileSpec,
    args: impl IntoIterator<Item = OsString>,
    options: &StartupOptions,
) -> Result<Launch, ProfileError> {
    parse_startup_with_env(flavor, spec, args, options, &SystemEnv)
}

pub(crate) fn parse_startup_with_env(
    flavor: BuildFlavor,
    spec: &AppProfileSpec,
    args: impl IntoIterator<Item = OsString>,
    options: &StartupOptions,
    env: &dyn Env,
) -> Result<Launch, ProfileError> {
    let raw_args: Vec<OsString> = args.into_iter().collect();
    let (leading_flags, rest) = split_leading_flags(&raw_args, options.allowed_leading_flags);

    if rest.first().is_some_and(|arg| is_nightly_flag(arg)) {
        return parse_cli_nightly_launch(flavor, spec, leading_flags, rest, env);
    }

    if let Some(misplaced) = find_misplaced_nightly_flag(rest) {
        return match flavor {
            BuildFlavor::Stable => Err(ProfileError::NightlyFlagsInStableBuild),
            BuildFlavor::NightlyV1 => Err(ProfileError::MisplacedNightlyFlag(misplaced)),
        };
    }

    resolve_without_cli_flags(flavor, spec, leading_flags, rest.to_vec(), env)
}

fn split_leading_flags<'a>(args: &'a [OsString], allowed: &[&str]) -> (Vec<OsString>, &'a [OsString]) {
    let mut leading = Vec::new();
    let mut idx = 0;
    while let Some(arg) = args.get(idx) {
        if arg.to_str().is_some_and(|s| allowed.contains(&s)) {
            leading.push(arg.clone());
            idx += 1;
        } else {
            break;
        }
    }
    (leading, args.get(idx..).unwrap_or_default())
}

fn is_nightly_flag(arg: &OsStr) -> bool {
    arg.to_str()
        .is_some_and(|s| s == LAUNCH_PROFILE_FLAG || s == PROFILE_ROOT_FLAG || s.starts_with("--launch-profile=") || s.starts_with("--profile-root="))
}

fn find_misplaced_nightly_flag(args: &[OsString]) -> Option<String> {
    for arg in args {
        if arg == "--" {
            break;
        }
        if is_nightly_flag(arg) {
            return Some(arg.to_string_lossy().into_owned());
        }
    }
    None
}

fn parse_cli_nightly_launch(
    flavor: BuildFlavor,
    spec: &AppProfileSpec,
    leading_flags: Vec<OsString>,
    rest: &[OsString],
    env: &dyn Env,
) -> Result<Launch, ProfileError> {
    if flavor == BuildFlavor::Stable {
        return Err(ProfileError::NightlyFlagsInStableBuild);
    }

    let (profile_root, passthrough_args, has_launcher_separator) = parse_nightly_flag_header(rest)?;
    if let Some(env_var) = spec.profile_root_env
        && env.var_os(env_var).is_some()
    {
        return Err(ProfileError::ConflictingProfileOverrides(env_var));
    }

    Ok(Launch { profile: Profile::NightlyV1(profile_root), passthrough_args, leading_flags, has_launcher_separator })
}

fn parse_nightly_flag_header(args: &[OsString]) -> Result<(PathBuf, Vec<OsString>, bool), ProfileError> {
    let mut saw_contract = false;
    let mut profile_root: Option<PathBuf> = None;
    let mut idx = 0;
    let mut saw_separator = false;

    while let Some(arg) = args.get(idx) {
        if arg == "--" {
            idx += 1;
            saw_separator = true;
            break;
        }
        if let Some(consumed) = try_consume_launch_profile(args, idx, &mut saw_contract)? {
            idx += consumed;
            continue;
        }
        if let Some(consumed) = try_consume_profile_root(args, idx, &mut profile_root)? {
            idx += consumed;
            continue;
        }
        break;
    }

    if !saw_contract {
        return Err(ProfileError::IncompleteLaunchFlags(LAUNCH_PROFILE_FLAG));
    }
    let root = profile_root.ok_or(ProfileError::IncompleteLaunchFlags(PROFILE_ROOT_FLAG))?;
    let remaining = args.get(idx..).unwrap_or_default();
    if !saw_separator && let Some(misplaced) = find_misplaced_nightly_flag(remaining) {
        return Err(ProfileError::MisplacedNightlyFlag(misplaced));
    }
    Ok((root, remaining.to_vec(), saw_separator))
}

fn try_consume_launch_profile(args: &[OsString], idx: usize, saw_contract: &mut bool) -> Result<Option<usize>, ProfileError> {
    let Some(arg) = args.get(idx) else {
        return Ok(None);
    };
    let (value, consumed) = if arg == LAUNCH_PROFILE_FLAG {
        let val = args.get(idx + 1).ok_or(ProfileError::MissingFlagValue(LAUNCH_PROFILE_FLAG))?;
        (val.to_string_lossy().into_owned(), 2)
    } else if let Some(val) = arg.to_str().and_then(|s| s.strip_prefix("--launch-profile=")) {
        (val.to_owned(), 1)
    } else {
        return Ok(None);
    };

    if *saw_contract {
        return Err(ProfileError::DuplicateFlag(LAUNCH_PROFILE_FLAG));
    }
    if value != NIGHTLY_V1_CONTRACT {
        return Err(ProfileError::UnsupportedLaunchProfile(value));
    }
    *saw_contract = true;
    Ok(Some(consumed))
}

fn try_consume_profile_root(args: &[OsString], idx: usize, profile_root: &mut Option<PathBuf>) -> Result<Option<usize>, ProfileError> {
    let Some(arg) = args.get(idx) else {
        return Ok(None);
    };
    let (value, consumed) = if arg == PROFILE_ROOT_FLAG {
        let val = args.get(idx + 1).ok_or(ProfileError::MissingFlagValue(PROFILE_ROOT_FLAG))?;
        (val.clone(), 2)
    } else if let Some(val) = arg.to_str().and_then(|s| s.strip_prefix("--profile-root=")) {
        (OsString::from(val), 1)
    } else {
        return Ok(None);
    };

    if profile_root.is_some() {
        return Err(ProfileError::DuplicateFlag(PROFILE_ROOT_FLAG));
    }
    if value.is_empty() {
        return Err(ProfileError::EmptyProfileRoot);
    }
    *profile_root = Some(PathBuf::from(value));
    Ok(Some(consumed))
}

fn resolve_without_cli_flags(
    flavor: BuildFlavor,
    spec: &AppProfileSpec,
    leading_flags: Vec<OsString>,
    passthrough_args: Vec<OsString>,
    env: &dyn Env,
) -> Result<Launch, ProfileError> {
    match flavor {
        BuildFlavor::Stable => {
            if let Some(env_var) = spec.profile_root_env
                && env.var_os(env_var).is_some()
            {
                return Err(ProfileError::ProfileRootEnvInStableBuild(env_var));
            }
            Ok(Launch { profile: Profile::Stable, passthrough_args, leading_flags, has_launcher_separator: false })
        }
        BuildFlavor::NightlyV1 => {
            if let Some(env_var) = spec.profile_root_env
                && let Some(val) = env.var_os(env_var)
            {
                if val.is_empty() {
                    return Err(ProfileError::EmptyProfileRoot);
                }
                return Ok(Launch {
                    profile: Profile::NightlyV1(PathBuf::from(val)),
                    passthrough_args,
                    leading_flags,
                    has_launcher_separator: false,
                });
            }
            let root = canonical_profile_root_with_env(spec.app_id, env)?;
            Ok(Launch { profile: Profile::NightlyV1(root), passthrough_args, leading_flags, has_launcher_separator: false })
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use crate::env::TestEnv;
    use crate::error::ProfileError;
    use crate::protocol::{canonical_profile_root_with_env, launch_arguments};
    use crate::startup::{BuildFlavor, Profile, StartupOptions, parse_startup_with_env};
    use crate::validate::AppProfileSpec;

    fn sample_spec() -> AppProfileSpec {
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
            extra_forbidden_roots: Vec::new(),
        }
    }

    fn base_env() -> TestEnv {
        #[cfg(target_os = "windows")]
        {
            TestEnv::new().with_var("LOCALAPPDATA", r"C:\Users\tester\AppData\Local")
        }
        #[cfg(not(target_os = "windows"))]
        {
            TestEnv::new().with_var("HOME", "/home/tester")
        }
    }

    #[test]
    fn direct_nightly_launch_resolves_canonical_root_and_preserves_args() {
        let spec = sample_spec();
        let env = base_env();
        let expected_root = canonical_profile_root_with_env(spec.app_id, &env).expect("canonical root");

        let launch = parse_startup_with_env(
            BuildFlavor::NightlyV1,
            &spec,
            [OsString::from("photo.pcraft"), OsString::from("--open")],
            &StartupOptions::default(),
            &env,
        )
        .expect("direct nightly launch should succeed");

        assert_eq!(launch.profile, Profile::NightlyV1(expected_root));
        assert!(launch.profile.is_nightly());
        assert_eq!(launch.passthrough_args, vec![OsString::from("photo.pcraft"), OsString::from("--open")]);
        assert!(launch.leading_flags.is_empty());
        assert!(!launch.is_version_query());
    }

    #[test]
    fn explicit_cli_flags_override_canonical_root_and_split_passthrough() {
        let spec = sample_spec();
        let env = base_env();
        let custom_root = PathBuf::from("/tmp/custom-nightly");

        let launch = parse_startup_with_env(
            BuildFlavor::NightlyV1,
            &spec,
            [
                OsString::from("--launch-profile"),
                OsString::from("nightly-v1"),
                OsString::from("--profile-root"),
                custom_root.as_os_str().to_os_string(),
                OsString::from("--"),
                OsString::from("file.pdf"),
            ],
            &StartupOptions::default(),
            &env,
        )
        .expect("explicit launch should succeed");

        assert_eq!(launch.profile, Profile::NightlyV1(custom_root));
        assert_eq!(launch.passthrough_args, vec![OsString::from("file.pdf")]);
    }

    #[test]
    fn leading_flags_are_preserved_before_launch_profile() {
        let spec = sample_spec();
        let env = base_env();
        let options = StartupOptions::with_leading_flags(&["--safe-gpu"]);

        let launch = parse_startup_with_env(
            BuildFlavor::NightlyV1,
            &spec,
            [
                OsString::from("--safe-gpu"),
                OsString::from("--launch-profile"),
                OsString::from("nightly-v1"),
                OsString::from("--profile-root"),
                OsString::from("/tmp/nightly-safe"),
                OsString::from("--"),
                OsString::from("image.png"),
            ],
            &options,
            &env,
        )
        .expect("leading flag launch should succeed");

        assert_eq!(launch.leading_flags, vec![OsString::from("--safe-gpu")]);
        assert_eq!(launch.profile.root(), Some(Path::new("/tmp/nightly-safe")));
        assert_eq!(launch.passthrough_args, vec![OsString::from("image.png")]);
    }

    #[test]
    fn env_override_applies_when_cli_flags_absent_and_conflicts_when_combined() {
        let spec = sample_spec();
        let env = base_env().with_var("PHOTOCRAFT_PROFILE_ROOT", "/tmp/env-nightly");

        let launch = parse_startup_with_env(BuildFlavor::NightlyV1, &spec, [OsString::from("doc.pcraft")], &StartupOptions::default(), &env)
            .expect("env override should succeed");
        assert_eq!(launch.profile, Profile::NightlyV1(PathBuf::from("/tmp/env-nightly")));
        assert_eq!(launch.passthrough_args, vec![OsString::from("doc.pcraft")]);

        let cli_args = launch_arguments(Path::new("/tmp/cli-nightly"), &[OsString::from("doc.pcraft")]);
        let conflict = parse_startup_with_env(BuildFlavor::NightlyV1, &spec, cli_args, &StartupOptions::default(), &env);
        assert!(matches!(conflict, Err(ProfileError::ConflictingProfileOverrides("PHOTOCRAFT_PROFILE_ROOT"))));
    }

    #[test]
    fn stable_build_refuses_nightly_flags_and_env_override() {
        let spec = sample_spec();
        let env = base_env();

        let cli_args = launch_arguments(Path::new("/tmp/nightly"), &[]);
        let cli_err = parse_startup_with_env(BuildFlavor::Stable, &spec, cli_args, &StartupOptions::default(), &env);
        assert!(matches!(cli_err, Err(ProfileError::NightlyFlagsInStableBuild)));

        let env_override = base_env().with_var("PHOTOCRAFT_PROFILE_ROOT", "/tmp/nightly");
        let env_err = parse_startup_with_env(BuildFlavor::Stable, &spec, Vec::new(), &StartupOptions::default(), &env_override);
        assert!(matches!(env_err, Err(ProfileError::ProfileRootEnvInStableBuild("PHOTOCRAFT_PROFILE_ROOT"))));

        let ok = parse_startup_with_env(BuildFlavor::Stable, &spec, [OsString::from("a.png")], &StartupOptions::default(), &env)
            .expect("normal stable launch should succeed");
        assert_eq!(ok.profile, Profile::Stable);
        assert!(!ok.profile.is_nightly());
        assert_eq!(ok.profile.root(), None);
        assert_eq!(ok.passthrough_args, vec![OsString::from("a.png")]);
    }

    #[test]
    fn launch_arguments_round_trips_through_parse_startup() {
        let spec = sample_spec();
        let env = base_env();
        let root = PathBuf::from("/tmp/roundtrip-profile");
        let user_args = vec![OsString::from("first.pdf"), OsString::from("--page"), OsString::from("2")];

        let encoded = launch_arguments(&root, &user_args);
        let parsed =
            parse_startup_with_env(BuildFlavor::NightlyV1, &spec, encoded, &StartupOptions::default(), &env).expect("round-trip should succeed");

        assert_eq!(parsed.profile, Profile::NightlyV1(root));
        assert_eq!(parsed.passthrough_args, user_args);
        assert!(parsed.leading_flags.is_empty());
    }

    #[test]
    fn recognizes_version_queries_plain_and_via_launcher() {
        let spec = sample_spec();
        let env = base_env();

        let plain = parse_startup_with_env(BuildFlavor::NightlyV1, &spec, [OsString::from("--version")], &StartupOptions::default(), &env)
            .expect("plain --version");
        assert!(plain.is_version_query());

        let short = parse_startup_with_env(BuildFlavor::Stable, &spec, [OsString::from("-V")], &StartupOptions::default(), &env).expect("plain -V");
        assert!(short.is_version_query());

        let mut via_launcher_args = launch_arguments(Path::new("/tmp/ver-prof"), &[]);
        assert_eq!(via_launcher_args.pop(), Some(OsString::from("--")));
        via_launcher_args.push(OsString::from("--version"));
        let via_launcher =
            parse_startup_with_env(BuildFlavor::NightlyV1, &spec, via_launcher_args, &StartupOptions::default(), &env).expect("launcher --version");
        assert!(via_launcher.is_version_query());
        assert_eq!(via_launcher.passthrough_args, vec![OsString::from("--version")]);

        for name in ["--version", "-V"] {
            let literal = parse_startup_with_env(
                BuildFlavor::NightlyV1,
                &spec,
                launch_arguments(Path::new("/tmp/ver-prof"), &[OsString::from(name)]),
                &StartupOptions::default(),
                &env,
            )
            .expect("literal filename");
            assert!(!literal.is_version_query());
            assert_eq!(literal.passthrough_args, vec![OsString::from(name)]);
            assert_eq!(literal.passthrough_args_with_launcher_separator(), vec![OsString::from("--"), OsString::from(name)]);
        }
    }

    #[test]
    fn explicit_header_rejects_misplaced_protocol_flags_without_separator_and_preserves_after_separator() {
        let spec = sample_spec();
        let env = base_env();

        let misplaced = parse_startup_with_env(
            BuildFlavor::NightlyV1,
            &spec,
            [
                OsString::from("--launch-profile"),
                OsString::from("nightly-v1"),
                OsString::from("--profile-root"),
                OsString::from("/nightly"),
                OsString::from("file.pcraft"),
                OsString::from("--profile-root"),
                OsString::from("/other"),
            ],
            &StartupOptions::default(),
            &env,
        );
        assert!(matches!(misplaced, Err(ProfileError::MisplacedNightlyFlag(flag)) if flag == "--profile-root"));

        let preserved = parse_startup_with_env(
            BuildFlavor::NightlyV1,
            &spec,
            [
                OsString::from("--launch-profile"),
                OsString::from("nightly-v1"),
                OsString::from("--profile-root"),
                OsString::from("/nightly"),
                OsString::from("--"),
                OsString::from("file.pcraft"),
                OsString::from("--profile-root"),
                OsString::from("/other"),
            ],
            &StartupOptions::default(),
            &env,
        )
        .expect("args after `--` should be preserved");
        assert_eq!(preserved.profile, Profile::NightlyV1(PathBuf::from("/nightly")));
        assert_eq!(preserved.passthrough_args, vec![OsString::from("file.pcraft"), OsString::from("--profile-root"), OsString::from("/other")]);
        assert!(preserved.has_launcher_separator());
        assert_eq!(
            preserved.passthrough_args_with_launcher_separator(),
            vec![OsString::from("--"), OsString::from("file.pcraft"), OsString::from("--profile-root"), OsString::from("/other")]
        );
    }

    #[test]
    fn launcher_separator_helper_preserves_boundary_for_launcher_and_omits_for_direct() {
        let spec = sample_spec();
        let env = base_env();

        let launcher_args = launch_arguments(Path::new("/tmp/nightly"), &[OsString::from("--library"), OsString::from("--memory")]);
        let via_launcher = parse_startup_with_env(BuildFlavor::NightlyV1, &spec, launcher_args, &StartupOptions::default(), &env)
            .expect("launcher launch should succeed");
        assert!(via_launcher.has_launcher_separator());
        assert_eq!(
            via_launcher.passthrough_args_with_launcher_separator(),
            vec![OsString::from("--"), OsString::from("--library"), OsString::from("--memory")]
        );

        let direct = parse_startup_with_env(
            BuildFlavor::NightlyV1,
            &spec,
            [OsString::from("--library"), OsString::from("/tmp/lib")],
            &StartupOptions::default(),
            &env,
        )
        .expect("direct nightly launch should succeed");
        assert!(!direct.has_launcher_separator());
        assert_eq!(direct.passthrough_args_with_launcher_separator(), vec![OsString::from("--library"), OsString::from("/tmp/lib")]);
    }
}
