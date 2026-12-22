//! The MSI self-update step. Per-user copies keep updating through here until an explicit
//! migration (craft-libs#422, step 4) moves them; per-machine-only packages alone do not make
//! this route obsolete, since nothing migrates the copies that remain.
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
//! No move code is kept here, and a per-user copy stays per-user until the person acts. A future
//! migration is new code: the person agrees to it first, and it installs for everyone, checks
//! that install, and only then removes the per-user copy (craft-libs#422). The current packages
//! refuse that order.

#![cfg_attr(not(windows), allow(dead_code))]

use crate::msi_context::{MsiScope, scope_arguments};

/// What an MSI self-update does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Update in place with these `msiexec` properties.
    Update(&'static [&'static str]),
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

#[cfg(windows)]
pub(crate) mod windows {
    use std::path::Path;

    use super::{Step, plan};
    use crate::app::App;

    /// The step for `exe`'s update, asking Windows Installer for its context.
    pub(crate) fn step(app: &App, exe: &Path) -> Result<Step, String> {
        let resolved = crate::msi_copy::windows::resolve(app, exe)?;
        Ok(plan(resolved.map(|(scope, _)| scope)))
    }

    /// Runs `step` with the downloaded package `msi`. `quiet` hides the installer's window only
    /// for a per-user update; a per-machine update stays visible, since a hidden install can't
    /// ask Windows for permission.
    pub(crate) fn run_with_ui(msi: &Path, step: &Step, quiet: bool) -> Result<(), String> {
        let Step::Update(context) = step;
        crate::install::windows::reinstall_with_ui(msi, context, None, quiet)
    }
}

#[cfg(test)]
pub(crate) mod tests {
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
}
