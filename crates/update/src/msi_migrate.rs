//! TEMPORARY: the MSI self-update step, and a move of an app installed for one account to an
//! install for everyone. Remove this module two releases after the app packages become
//! per-machine only (craft-libs#422, step 4); from then on there are no per-user copies left.
//!
//! A self-update keeps the copy's install context: a per-user copy updates for its account, in
//! the folder it has, and a per-machine copy updates for everyone. [`plan`] never moves a copy
//! from one context to the other, because a silent move:
//!
//! - asks Windows for permission to install for everyone, which the person never asked for when
//!   they accepted an update; and
//! - has to remove the per-user copy first, since the released packages refuse a per-machine
//!   install while a per-user copy exists. If the install for everyone fails or is refused and
//!   reinstalling for the account fails too, no app is left.
//!
//! A move may only return as an explicit migration the person agrees to, which installs for
//! everyone first, checks that install, and only then removes the per-user copy. The current
//! packages refuse that order. [`Step::Move`] and [`run_move`] stay for that migration; nothing
//! selects them now.

#![cfg_attr(not(windows), allow(dead_code))]

use std::path::PathBuf;

use crate::msi_context::{MsiScope, scope_arguments};

/// What an MSI self-update does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Update in place with these `msiexec` properties.
    Update(&'static [&'static str]),
    /// Remove the per-user product, install for everyone into `folder`, and fall back to the
    /// account in `old_folder` if that fails. [`plan`] never selects this (see the module notes);
    /// it is kept for an explicit migration.
    #[allow(dead_code)]
    Move { product_code: String, folder: PathBuf, old_folder: PathBuf },
}

/// The step for a copy whose confirmed install context is `scope` (`None` for the launcher's
/// own package, which updates with the context it has). The copy always updates in its own
/// context; a self-update never moves it.
pub(crate) fn plan(scope: Option<MsiScope>) -> Step {
    match scope {
        Some(scope) => Step::Update(scope_arguments(scope)),
        None => Step::Update(&[]),
    }
}

/// Moves a copy: `remove` the per-user copy (stop if that fails, nothing has changed), install
/// `to_everyone`, and only if that fails `keep_log` of it and install `back_to_account`. The
/// person has the new version when either install succeeds, so that is success; the failed
/// move is only logged. The error says how to get the app back.
pub(crate) fn run_move(
    remove: impl FnOnce() -> Result<(), String>,
    to_everyone: impl FnOnce() -> Result<(), String>,
    keep_log: impl FnOnce(),
    back_to_account: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    remove()?;
    let Err(installed) = to_everyone() else { return Ok(()) };
    keep_log();
    match back_to_account() {
        Ok(()) => {
            log::warn!("couldn't move the app to an install for everyone ({installed}); it was updated for this account instead");
            Ok(())
        }
        Err(again) => Err(move_failure(&installed, &again)),
    }
}

/// The error when both the install for everyone and the reinstall for the account failed.
pub(crate) fn move_failure(installed: &str, again: &str) -> String {
    format!(
        "couldn't move the app to an install for everyone ({installed}), and reinstalling it for your account failed too ({again}). Run its installer to get it back; your settings and documents are untouched"
    )
}

#[cfg(windows)]
pub(crate) mod windows {
    use std::path::Path;

    use super::{Step, plan, run_move};
    use crate::app::App;
    use crate::install::windows::{reinstall, remove_product};
    use crate::msi_context::{MsiScope, scope_arguments};

    /// The step for `exe`'s update, asking Windows Installer for its context.
    pub(crate) fn step(app: &App, exe: &Path) -> Result<Step, String> {
        let resolved = crate::msi_copy::windows::resolve(app, exe)?;
        Ok(plan(resolved.map(|(scope, _)| scope)))
    }

    /// Quiet is limited to in-place per-user updates; migrations retain their permission UI.
    pub(crate) fn run_with_ui(msi: &Path, step: &Step, quiet: bool) -> Result<(), String> {
        if let Step::Update(context) = step {
            return crate::install::windows::reinstall_with_ui(msi, context, None, quiet);
        }
        run(msi, step)
    }

    /// Runs `step` with the downloaded package `msi`.
    pub(crate) fn run(msi: &Path, step: &Step) -> Result<(), String> {
        match step {
            Step::Update(context) => reinstall(msi, context, None),
            Step::Move { product_code, folder, old_folder } => run_move(
                || remove_product(product_code, &msi.with_extension("remove.log")),
                || reinstall(msi, scope_arguments(MsiScope::PerMachine), Some(folder)),
                // The fallback writes a fresh log; keep the failed install's beside it.
                || {
                    let _ = std::fs::rename(crate::install::msi_log(msi), msi.with_extension("everyone.log"));
                },
                || reinstall(msi, scope_arguments(MsiScope::PerUser), Some(old_folder)),
            ),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn a_per_user_copy_updates_for_its_account() {
        assert_eq!(plan(Some(MsiScope::PerUser)), Step::Update(scope_arguments(MsiScope::PerUser)));
    }

    #[trial]
    fn a_per_machine_copy_updates_for_everyone() {
        assert_eq!(plan(Some(MsiScope::PerMachine)), Step::Update(scope_arguments(MsiScope::PerMachine)));
    }

    #[trial]
    fn an_unresolved_copy_updates_without_a_context() {
        assert_eq!(plan(None), Step::Update(&[]));
    }

    /// Runs [`run_move`] with each step's result, recording the order the steps ran in.
    fn moved(remove: Result<(), String>, everyone: Result<(), String>, back: Result<(), String>) -> (Result<(), String>, Vec<&'static str>) {
        let calls = RefCell::new(Vec::new());
        let result = run_move(
            || {
                calls.borrow_mut().push("remove");
                remove
            },
            || {
                calls.borrow_mut().push("everyone");
                everyone
            },
            || calls.borrow_mut().push("keep_log"),
            || {
                calls.borrow_mut().push("back");
                back
            },
        );
        (result, calls.into_inner())
    }

    #[trial]
    fn a_failed_removal_stops_the_move() {
        let (result, calls) = moved(Err("busy".into()), Ok(()), Ok(()));
        assert!(result.is_err());
        assert_eq!(calls, ["remove"]);
    }

    #[trial]
    fn an_install_for_everyone_needs_no_fallback() {
        let (result, calls) = moved(Ok(()), Ok(()), Err("unused".into()));
        assert_eq!(result, Ok(()));
        assert_eq!(calls, ["remove", "everyone"]);
    }

    #[trial]
    fn a_reinstall_for_the_account_is_a_successful_update() {
        let (result, calls) = moved(Ok(()), Err("refused".into()), Ok(()));
        assert_eq!(result, Ok(()));
        assert_eq!(calls, ["remove", "everyone", "keep_log", "back"]);
    }

    #[trial]
    fn when_both_installs_fail_the_error_points_to_the_installer() {
        let (result, calls) = moved(Ok(()), Err("refused".into()), Err("disk full".into()));
        let error = result.unwrap_err();
        assert!(error.contains("installer"), "{error}");
        assert_eq!(calls, ["remove", "everyone", "keep_log", "back"]);
    }
}
