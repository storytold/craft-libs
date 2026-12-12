//! The check dialog's choices in each state.

use super::*;
use craft_ui::testing::trial;

fn release() -> Release {
    Release { tag: "v2.0.0".into(), html_url: "https://example.org/releases/v2.0.0".into(), ..Release::default() }
}

/// A release the updater still holds after checks were turned off does not hide the Off
/// message: the dialog offers OK alone, with no release notes link.
#[trial]
fn checks_off_shows_the_off_state_over_a_held_release() {
    let mut dialog = UpdateCheckDialog::new("1.0.0").with_self_updating(true);
    dialog.set_available(Some(release()));
    assert_eq!(dialog.offered(true), vec![(CheckChoice::Update, DialogRole::Accept), (CheckChoice::CheckAgain, DialogRole::Other)]);
    dialog.set_status(Status::Off);
    assert_eq!(dialog.offered(true), vec![(CheckChoice::Close, DialogRole::Accept)]);
    assert!(dialog.notes_url().is_none());
    dialog.set_installing(true);
    assert!(dialog.answerable(CheckChoice::Close));
    assert_eq!(dialog.confirm(&Context::default()), Some(CheckChoice::Close));
}

/// A copy updated by a package manager offers OK and Check Again for an available release, never
/// Update or Download, and Off still takes precedence over a held release.
#[trial]
fn a_package_managed_check_dialog_offers_only_close_and_check_again() {
    let mut dialog = UpdateCheckDialog::new("1.0.0").with_self_updating(true);
    dialog.set_available(Some(release()));
    dialog.set_distribution(Some(Distribution::new("Nix", "Rebuild to update.")));
    dialog.set_known_install(Some(("v2.0.0", true)));
    assert_eq!(dialog.known_eligibility(), Some(false));
    assert!(!dialog.can_update(Some(&crate::suite::SOUNDCRAFT)));
    assert!(dialog.installs_read_for.is_none());
    assert_eq!(dialog.offered(true), vec![(CheckChoice::Close, DialogRole::Accept), (CheckChoice::CheckAgain, DialogRole::Other)]);
    assert_eq!(dialog.confirm(&Context::default()), Some(CheckChoice::Close));
    dialog.set_choice(CheckChoice::Update);
    assert_eq!(dialog.confirm(&Context::default()), None);
    dialog.set_choice(CheckChoice::Download);
    assert_eq!(dialog.confirm(&Context::default()), None);
    dialog.set_choice(CheckChoice::CheckAgain);
    assert_eq!(dialog.confirm(&Context::default()), Some(CheckChoice::CheckAgain));
    // Checks turned off still wins over the held release.
    dialog.set_status(Status::Off);
    assert_eq!(dialog.offered(true), vec![(CheckChoice::Close, DialogRole::Accept)]);
    assert!(dialog.notes_url().is_none());
}

/// Checking again can change the worker's answer for the same release. A host confirmation and the
/// visible buttons must use the same answer, including when host detection recovers.
#[trial]
fn the_worker_can_revise_installability_for_the_displayed_release() {
    let mut dialog = UpdateCheckDialog::new("1.0.0");
    dialog.set_available(Some(release()));
    let ctx = Context::default();
    for (installs, action) in [(false, CheckChoice::Download), (true, CheckChoice::Update), (false, CheckChoice::Download)] {
        dialog.set_known_install(Some(("v2.0.0", installs)));
        assert_eq!(dialog.confirm(&ctx), Some(action));
        assert_eq!(dialog.can_update(None), installs);
    }
    dialog.set_known_install(Some(("another-release", true)));
    assert!(!dialog.can_update(None));
    assert_eq!(dialog.confirm(&ctx), Some(CheckChoice::Download));
    dialog.set_known_install(None);
    assert!(!dialog.can_update(None));
}

/// A host may disable updates or opt in to them. An opt-in still checks the offered files when
/// the worker cannot install, while an explicit opt-out always offers Download.
#[trial]
fn the_host_override_and_worker_result_both_apply_to_the_update_choice() {
    let mut dialog = UpdateCheckDialog::new("1.0.0").with_self_updating(true);
    dialog.set_available(Some(release()));
    dialog.set_known_install(Some(("v2.0.0", false)));
    assert_eq!(dialog.known_eligibility(), None);
    let app = &crate::suite::SOUNDCRAFT;
    assert_eq!(dialog.can_update(Some(app)), self_update::release_installs(app, &release()));
    assert_eq!(dialog.installs_read_for.as_ref().map(|(id, tag)| (*id, tag.as_str())), Some((app.id, "v2.0.0")));
    dialog.set_known_install(Some(("v2.0.0", false)));
    assert!(dialog.installs_read_for.is_some());
    dialog.set_known_install(Some(("v2.0.0", true)));
    assert!(dialog.installs_read_for.is_none());
    assert!(dialog.can_update(None));
    let mut opted_out = dialog.with_self_updating(false);
    assert!(!opted_out.can_update(None));
    assert_eq!(opted_out.confirm(&Context::default()), Some(CheckChoice::Download));
}
