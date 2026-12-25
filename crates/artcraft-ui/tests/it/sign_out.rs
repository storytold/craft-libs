//! Sign out of ArtCraft?.

use craft_artcraft_ui::{Installation, SignOutDialog, SignOutRequest};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, vec2};

use crate::support::{APP, DialogRig, OPENER, click, focused, has, inject_click, key, names, quiet_look_has_plain_text, said};

const FORGET: &str = "Also remove this account's descriptions and picture list from this computer";

fn open(installation: Installation) -> DialogRig {
    DialogRig::open(SignOutDialog::new(APP, installation))
}

fn request(rig: &mut DialogRig) -> Option<SignOutRequest> {
    rig.with(SignOutDialog::take_request)
}

#[trial]
fn cancel_has_the_focus_and_enter_signs_nobody_out() {
    let mut rig = open(Installation::Shared);
    assert_eq!(focused(&rig.fixture), "Cancel");
    key(&mut rig.fixture, Key::Enter);
    assert!(rig.is_open::<SignOutDialog>());
    assert_eq!(request(&mut rig), None);
    key(&mut rig.fixture, Key::Escape);
    assert!(matches!(rig.answer::<SignOutDialog>(), Some(DialogResult::Cancel)));
    rig.fixture.idle(2).settle();
    assert_eq!(focused(&rig.fixture), OPENER, "the focus goes back to Sign Out");
}

#[trial]
fn signing_out_waits_for_the_app_and_then_closes() {
    let mut rig = open(Installation::Shared);
    click(&mut rig.fixture, FORGET);
    click(&mut rig.fixture, "Sign Out");
    assert!(matches!(request(&mut rig), Some(SignOutRequest::SignOut { forget: true, .. })));
    assert!(!has(&rig.fixture, "Sign Out"), "a second press cannot ask twice");
    let titled = |rig: &DialogRig, title: &str| rig.fixture.texts().iter().any(|text| text.text == title);
    assert!(titled(&rig, "Signing Out of ArtCraft") && !titled(&rig, "Sign out of ArtCraft?"), "the question is answered");
    rig.with(SignOutDialog::finish);
    assert!(matches!(rig.answer::<SignOutDialog>(), Some(DialogResult::Ok(()))));
}

#[trial]
fn a_double_click_on_sign_out_does_not_close_the_dialog() {
    let mut rig = open(Installation::Shared);
    click(&mut rig.fixture, "Sign Out");
    // The title row has a Close too; the footer's is the lower one.
    let close = |rig: &mut DialogRig| {
        let buttons = rig.fixture.by_role(Role::BUTTON).into_iter().filter(|button| rig.fixture.tree().name_of(button.node) == Some("Close"));
        let close = buttons.max_by(|a, b| a.rect.top().total_cmp(&b.rect.top())).expect("a Close button");
        rig.fixture.click(&close).settle();
    };
    close(&mut rig);
    assert!(rig.is_open::<SignOutDialog>(), "the person would not see how it went");
    rig.wait();
    close(&mut rig);
    assert!(matches!(rig.answer::<SignOutDialog>(), Some(DialogResult::Cancel)));

    let mut rig = open(Installation::Shared);
    click(&mut rig.fixture, "Sign Out");
    key(&mut rig.fixture, Key::Escape);
    assert!(!rig.is_open::<SignOutDialog>(), "Escape is no second click");
}

/// The app may answer before the second half of a double click, and Cancel stands beside the pressed button.
#[trial]
fn a_double_click_does_not_cancel_the_answer_that_comes_at_once() {
    for answer in [SignOutDialog::unreachable, SignOutDialog::not_removed] {
        let mut rig = open(Installation::Shared);
        click(&mut rig.fixture, "Sign Out");
        rig.with(answer);
        click(&mut rig.fixture, "Cancel");
        assert!(rig.is_open::<SignOutDialog>(), "the person would not see how it went");
        key(&mut rig.fixture, Key::Enter);
        assert!(rig.is_open::<SignOutDialog>() && request(&mut rig).is_some(), "Enter answers nothing");
        assert_eq!(request(&mut rig), None, "nor asks again");
        rig.wait();
        click(&mut rig.fixture, "Cancel");
        assert!(matches!(rig.answer::<SignOutDialog>(), Some(DialogResult::Cancel)));
    }
}

/// Cancel and Close look as in the app's other dialogs, whatever a press on them has to wait for.
#[trial]
fn the_button_that_leaves_has_the_look_of_a_cancel() {
    let answers: [fn(&mut SignOutDialog); 3] = [|_| {}, SignOutDialog::unreachable, SignOutDialog::not_removed];
    let mut outlined = Vec::new();
    for (at, answer) in answers.into_iter().enumerate() {
        let mut rig = open(Installation::Shared);
        click(&mut rig.fixture, "Sign Out");
        rig.with(answer);
        if !quiet_look_has_plain_text(&mut rig.fixture) {
            outlined.push(at);
        }
    }
    assert!(outlined.is_empty(), "{outlined:?}");
}

#[trial]
fn the_question_names_who_is_signed_out_and_what_a_running_picture_does() {
    for (installation, line) in [
        (Installation::Shared, "This signs out every Craft app on this computer."),
        (Installation::ThisCopy, "This signs out this copy of Sample App."),
        (Installation::PortableFolder, "This signs out every Craft app in the same portable folder."),
    ] {
        let rig = open(installation);
        let all = names(&rig.fixture);
        assert!(all.contains(line) && !all.contains("still being made"), "{all}");
    }
    let rig = DialogRig::open(SignOutDialog::new(APP, Installation::Shared).picture_running(true));
    assert!(names(&rig.fixture).contains("A picture is still being made."));
}

#[trial]
fn an_unreachable_artcraft_warns_before_removing_the_sign_in_here() {
    let mut rig = open(Installation::Shared);
    click(&mut rig.fixture, "Sign Out");
    assert!(matches!(request(&mut rig), Some(SignOutRequest::SignOut { forget: false, .. })));
    said(&rig.fixture);
    rig.with(SignOutDialog::unreachable);
    assert_eq!(said(&rig.fixture).iter().filter(|text| text.contains("ArtCraft could not be reached.")).count(), 1);
    assert_eq!(focused(&rig.fixture), "Cancel");
    click(&mut rig.fixture, "Remove from This Computer");
    assert_eq!(request(&mut rig), None, "the first press only warns");
    assert!(names(&rig.fixture).contains("reset your ArtCraft password"));
    click(&mut rig.fixture, "Remove Sign-In");
    assert_eq!(request(&mut rig), None, "a double click does not answer the warning");
    rig.wait();
    click(&mut rig.fixture, "Remove Sign-In");
    assert!(matches!(request(&mut rig), Some(SignOutRequest::RemoveHere { forget: false, .. })));
}

#[trial]
fn trying_again_asks_for_the_same_sign_out() {
    let mut rig = open(Installation::Shared);
    click(&mut rig.fixture, FORGET);
    click(&mut rig.fixture, "Sign Out");
    request(&mut rig);
    rig.with(SignOutDialog::unreachable);
    click(&mut rig.fixture, "Try Again");
    assert!(matches!(request(&mut rig), Some(SignOutRequest::SignOut { forget: true, .. })), "the ticked box still counts");
}

#[trial]
fn a_sign_in_the_computer_keeps_is_said_and_removed_on_another_try() {
    let mut rig = open(Installation::Shared);
    click(&mut rig.fixture, FORGET);
    click(&mut rig.fixture, "Sign Out");
    rig.with(SignOutDialog::unreachable);
    click(&mut rig.fixture, "Remove from This Computer");
    rig.wait();
    click(&mut rig.fixture, "Remove Sign-In");
    request(&mut rig);
    said(&rig.fixture);
    rig.with(SignOutDialog::not_removed);
    assert_eq!(kept(&rig.fixture), 1);
    assert!(!names(&rig.fixture).contains("ArtCraft could not be reached"), "the cause is this computer");
    click(&mut rig.fixture, "Try Again");
    assert!(matches!(request(&mut rig), Some(SignOutRequest::RemoveHere { forget: true, .. })), "the same request once more");
}

/// How often it was announced that the sign-in is still on this computer.
fn kept(fixture: &Fixture) -> usize {
    said(fixture).iter().filter(|text| text.contains("it is still saved here")).count()
}

/// An app that answers right after the host runs, so that no pass shows it working.
#[trial]
fn a_try_that_fails_at_once_is_announced_each_time() {
    let mut host = DialogHost::new();
    host.open(SignOutDialog::new(APP, Installation::Shared));
    let mut fixture = Fixture::new(move |ui| {
        host.run(ui);
        if let Some(dialog) = host.get_mut::<SignOutDialog>()
            && dialog.take_request().is_some()
        {
            dialog.not_removed();
        }
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    click(&mut fixture, "Sign Out");
    assert_eq!(kept(&fixture), 1);
    click(&mut fixture, "Try Again");
    assert_eq!(kept(&fixture), 1, "the second failure is news too");
}

#[trial]
fn an_injected_press_signs_nobody_out() {
    let mut rig = open(Installation::Shared);
    inject_click(&mut rig.fixture, FORGET);
    click(&mut rig.fixture, "Sign Out");
    assert!(matches!(request(&mut rig), Some(SignOutRequest::SignOut { forget: false, .. })), "a script ticks nothing for the person");

    let mut rig = open(Installation::Shared);
    inject_click(&mut rig.fixture, "Sign Out");
    assert_eq!(request(&mut rig), None);
    assert!(has(&rig.fixture, "Sign Out"), "the question still stands");
    assert!(!rig.host.borrow_mut().confirm::<SignOutDialog>(rig.fixture.ctx()), "automation cannot confirm it");
}
