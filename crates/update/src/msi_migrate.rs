//! TEMPORARY: moves an app installed for one account to an install for everyone during its own
//! update. Remove this module two releases after the app packages become per-machine only
//! (craft-libs#422, step 4); from then on there are no per-user copies left to move.
//!
//! The released packages refuse a per-machine install while a per-user copy exists, so the move
//! removes first and installs second:
//!
//! 1. Remove the per-user copy (no permission prompt). If that fails nothing has changed.
//! 2. Install the new version for everyone (Windows asks for permission).
//! 3. If that fails or permission is refused, install the new version for the account again, in
//!    the folder it had. The person always keeps a working app; settings and documents live
//!    outside the program folder and are never touched.
//!
//! Which copies move: one in a per-user default folder goes to `Program Files\ArtCraft\<App>`; one
//! in a folder the person chose outside their profile moves in place; one in a chosen folder
//! inside the profile keeps updating for the account, since program files for everyone must not
//! live in one person's profile. The launcher's own package never moves.

#![cfg_attr(not(windows), allow(dead_code))]

use crate::Reason;

use std::path::{Path, PathBuf};

use crate::msi_context::{MsiScope, scope_arguments};

/// What an MSI self-update does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Update in place with these `msiexec` properties.
    Update(&'static [&'static str]),
    /// Remove the per-user product, install for everyone into `folder`, and fall back to the
    /// account in `old_folder` if that fails.
    Move { product_code: String, folder: PathBuf, old_folder: PathBuf },
}

/// Where this account's files live. `roots` are `USERPROFILE`, `LOCALAPPDATA` and `APPDATA`, which
/// may be redirected away from one another; `defaults` are the app's per-user default folders
/// ([`default_folders`]). All resolved the way the exe's folder is, so links and `subst` drives
/// compare as the same place.
#[derive(Clone, Debug, Default)]
pub(crate) struct Profile {
    pub roots: Vec<PathBuf>,
    pub defaults: Vec<PathBuf>,
}

/// The per-user default folders of `app_name` under `local_app_data`: the suite folder
/// `Programs\ArtCraft\<App>`, then the older `Programs\<App>`.
pub(crate) fn default_folders(local_app_data: &Path, app_name: &str) -> [PathBuf; 2] {
    let programs = local_app_data.join("Programs");
    [programs.join("ArtCraft").join(app_name), programs.join(app_name)]
}

/// The step for a copy whose exe is in `dir`. `resolved` is its confirmed context and product
/// code (`None` for the launcher's own package); `program_files` is the root a new install for
/// everyone goes under, for this package's architecture.
pub(crate) fn plan(resolved: Option<(MsiScope, String)>, dir: &Path, app_name: &str, profile: &Profile, program_files: Option<&Path>) -> Step {
    let Some((scope, product_code)) = resolved else { return Step::Update(&[]) };
    if scope == MsiScope::PerMachine {
        return Step::Update(scope_arguments(scope));
    }
    let stay = Step::Update(scope_arguments(MsiScope::PerUser));
    let folder = if profile.defaults.iter().any(|default| same_path(default, dir)) {
        match program_files {
            Some(root) => root.join("ArtCraft").join(app_name),
            None => return stay,
        }
    } else if profile.roots.iter().any(|root| is_within(dir, root)) {
        return stay;
    } else {
        dir.to_path_buf()
    };
    Step::Move { product_code, folder, old_folder: dir.to_path_buf() }
}

/// Windows paths compare without regard to case or a trailing separator.
fn normal(path: &Path) -> String {
    path.as_os_str().to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

fn same_path(a: &Path, b: &Path) -> bool {
    normal(a) == normal(b)
}

/// Whether `path` is `root` or inside it, by whole folder names.
fn is_within(path: &Path, root: &Path) -> bool {
    let (path, root) = (normal(path), normal(root));
    !root.is_empty() && (path == root || path.strip_prefix(&root).is_some_and(|rest| rest.starts_with('\\')))
}

/// Moves a copy in the only safe order: `remove` the per-user copy (stop if that fails, nothing has
/// changed), install `to_everyone`, and only if that fails `keep_log` of it and install
/// `back_to_account`. The error says where the app is now.
pub(crate) fn run_move_reason(
    remove: impl FnOnce() -> Result<(), Reason>,
    to_everyone: impl FnOnce() -> Result<(), Reason>,
    keep_log: impl FnOnce(),
    back_to_account: impl FnOnce() -> Result<(), Reason>,
) -> Result<(), Reason> {
    remove()?;
    let Err(installed) = to_everyone() else { return Ok(()) };
    keep_log();
    Err(move_failure_reason(installed, back_to_account()))
}

/// The error a failed move reports, saying where the app now is.
fn move_failure_reason(installed: Reason, rollback: Result<(), Reason>) -> Reason {
    match rollback {
        Ok(()) => installed.context("couldn't move the app to an install for everyone ({reason}); it was updated for your account instead", &[]),
        Err(again) => installed
            .context("couldn't move the app to an install for everyone ({reason}), and reinstalling it for your account failed too", &[])
            .joined(again.context("({reason}). Run its installer to get it back; your settings and documents are untouched", &[])),
    }
}

#[cfg(windows)]
pub(crate) mod windows {
    use std::path::{Path, PathBuf};

    use super::{Profile, Step, plan, run_move_reason};
    use crate::Reason;
    use crate::app::App;
    use crate::install::windows::{reinstall_reason, remove_product_reason};
    use crate::msi_context::{MsiScope, scope_arguments};

    fn env_path(name: &str) -> Option<PathBuf> {
        std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
    }

    /// The step for `exe`'s update, asking Windows Installer for its context.
    /// Structured counterpart retaining authored failure context.
    pub(crate) fn step_reason(app: &App, exe: &Path) -> Result<Step, Reason> {
        let resolved = crate::msi_copy::windows::resolve_reason(app, exe)?;
        let dir = exe.parent().ok_or_else(|| Reason::new("{arg0} isn't in a folder", &[("arg0", app.name)]))?;
        let dir = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        // Resolved like `dir`, whole path at a time, so a profile or a default folder reached
        // through a junction or a `subst` drive still matches.
        let canonical = |p: PathBuf| dunce::canonicalize(&p).unwrap_or(p);
        let profile = Profile {
            roots: ["USERPROFILE", "LOCALAPPDATA", "APPDATA"].into_iter().filter_map(env_path).map(canonical).collect(),
            defaults: crate::folders::data_local_dir()
                .map(|local| super::default_folders(&local, app.name).into_iter().map(canonical).collect())
                .unwrap_or_default(),
        };
        // This process has the package's architecture (the helper is a copy of the app), so its
        // own `ProgramFiles` is the right root: `Program Files (x86)` for a 32-bit app.
        Ok(plan(resolved, &dir, app.name, &profile, env_path("ProgramFiles").as_deref()))
    }

    /// Quiet is limited to in-place per-user updates; migrations retain their permission UI.
    /// Structured counterpart retaining authored failure context.
    pub(crate) fn run_with_ui_reason(msi: &Path, step: &Step, quiet: bool) -> Result<(), Reason> {
        if let Step::Update(context) = step {
            return crate::install::windows::reinstall_with_ui_reason(msi, context, None, quiet);
        }
        run_reason(msi, step)
    }

    /// Runs `step` with the downloaded package `msi`.
    /// Structured counterpart retaining authored failure context.
    pub(crate) fn run_reason(msi: &Path, step: &Step) -> Result<(), Reason> {
        match step {
            Step::Update(context) => reinstall_reason(msi, context, None),
            Step::Move { product_code, folder, old_folder } => run_move_reason(
                || remove_product_reason(product_code, &msi.with_extension("remove.log")),
                || reinstall_reason(msi, scope_arguments(MsiScope::PerMachine), Some(folder)),
                // The fallback writes a fresh log; keep the failed install's beside it.
                || {
                    let _ = std::fs::rename(crate::install::msi_log(msi), msi.with_extension("everyone.log"));
                },
                || reinstall_reason(msi, scope_arguments(MsiScope::PerUser), Some(old_folder)),
            ),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    const CODE: &str = "{500F5254-26F4-4AAA-B90D-6F3FD9947D14}";

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn profile() -> Profile {
        Profile {
            roots: vec![p(r"C:\Users\Ann"), p(r"C:\Users\Ann\AppData\Local"), p(r"C:\Users\Ann\AppData\Roaming")],
            defaults: [r"C:\Users\Ann\AppData\Local\Programs\ArtCraft\GridCraft", r"C:\Users\Ann\AppData\Local\Programs\GridCraft"].map(p).to_vec(),
        }
    }

    fn user() -> Option<(MsiScope, String)> {
        Some((MsiScope::PerUser, CODE.to_string()))
    }

    fn moved(folder: &str, old: &str) -> Step {
        Step::Move { product_code: CODE.to_string(), folder: p(folder), old_folder: p(old) }
    }

    fn pf() -> Option<&'static Path> {
        Some(Path::new(r"C:\Program Files"))
    }

    #[trial]
    fn a_folder_that_only_shares_a_prefix_with_the_profile_is_outside_it() {
        let old = r"C:\Users\Anna\GridCraft";
        assert_eq!(plan(user(), &p(old), "GridCraft", &profile(), pf()), moved(old, old));
    }

    /// A remove failure must leave the old copy alone; a successful install needs no rollback.
    #[trial]
    fn a_move_stops_after_failed_removal_and_never_rolls_back_a_successful_install() {
        use std::cell::RefCell;
        let calls = RefCell::new(Vec::new());
        let refused = Reason::new("remove {detail}", &[("detail", "denied {reason}")]);
        let result = run_move_reason(
            || {
                calls.borrow_mut().push("remove");
                Err(refused.clone())
            },
            || {
                calls.borrow_mut().push("install");
                Ok(())
            },
            || calls.borrow_mut().push("keep log"),
            || {
                calls.borrow_mut().push("rollback");
                Ok(())
            },
        );
        assert_eq!(result, Err(refused));
        assert_eq!(calls.take(), ["remove"]);
        assert_eq!(
            run_move_reason(
                || {
                    calls.borrow_mut().push("remove");
                    Ok(())
                },
                || {
                    calls.borrow_mut().push("install");
                    Ok(())
                },
                || calls.borrow_mut().push("keep log"),
                || {
                    calls.borrow_mut().push("rollback");
                    Ok(())
                },
            ),
            Ok(())
        );
        assert_eq!(calls.take(), ["remove", "install"]);
    }

    /// The original failure and the rollback's result remain structured until the app displays them.
    #[trial]
    fn a_failed_move_keeps_the_install_reason_and_the_rollback_outcome() {
        use std::cell::RefCell;
        let translate = |text: &str, args: &[(&str, &str)]| format!("translated[{}]", crate::translate::fill(text, args));
        for rollback_fails in [false, true] {
            let calls = RefCell::new(Vec::new());
            let installed = Reason::new("install {detail}", &[("detail", "denied {reason} Ω")]);
            let rollback = Reason::new("rollback {detail}", &[("detail", "busy {path}")]);
            let reason = run_move_reason(
                || {
                    calls.borrow_mut().push("remove");
                    Ok(())
                },
                || {
                    calls.borrow_mut().push("install");
                    Err(installed.clone())
                },
                || calls.borrow_mut().push("keep log"),
                || {
                    calls.borrow_mut().push("rollback");
                    if rollback_fails { Err(rollback.clone()) } else { Ok(()) }
                },
            )
            .unwrap_err();
            assert_eq!(calls.take(), ["remove", "install", "keep log", "rollback"]);
            let shown = reason.translated(translate);
            assert!(shown.contains("translated[install denied {reason} Ω]"), "{shown}");
            if rollback_fails {
                assert!(shown.contains("translated[rollback busy {path}]"), "{shown}");
                assert!(shown.contains("reinstalling it for your account failed too"), "{shown}");
                assert!(shown.contains("settings and documents are untouched"), "{shown}");
            } else {
                assert!(shown.contains("it was updated for your account instead"), "{shown}");
                assert!(!shown.contains("rollback busy"), "{shown}");
            }
            // The persistence representation keeps both authored frames and literal data too.
            let restored: Reason = serde_json::from_value(serde_json::to_value(&reason).unwrap()).unwrap();
            assert_eq!(restored.translated(translate), shown);
            assert!(restored.to_string().contains("install denied {reason} Ω"));
        }
    }
}
