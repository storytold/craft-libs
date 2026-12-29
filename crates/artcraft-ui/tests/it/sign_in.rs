//! Sign In to ArtCraft and Is this you?.

use std::time::Duration;

use craft_artcraft_ui::{
    Approval, IdentityDialog, Installation, InvalidCode, SignInDialog, SignInProblem, SignInRequest, SignInStage, UserCode, WaitTrouble,
};
use craft_ui::contract::Role;
use craft_ui::dialog::DialogResult;
use craft_ui::runtime::env::{Direction, Word, WordRows};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::trial;
use egui::{Key, Shape, vec2};

use crate::support::{
    APP, DialogRig, OPENER, click, find, focused, has, inject_click, key, name, names, press_by_keyboard, press_by_screen_reader,
    quiet_look_has_plain_text, reads_left_to_right, said,
};

const SPELLED: &str = "B, C, D, F, G, H, J, K";

fn waiting(seconds: u64, trouble: Option<WaitTrouble>) -> SignInStage {
    let code = UserCode::new("BCDF-GHJK").expect("a code");
    SignInStage::Waiting(Approval::new(code, Duration::from_secs(seconds)).trouble(trouble))
}

fn at(stage: SignInStage) -> DialogRig {
    DialogRig::open(SignInDialog::new(APP).stage(stage))
}

fn request(rig: &mut DialogRig) -> Option<SignInRequest> {
    rig.with(SignInDialog::take_request)
}

#[trial]
fn a_code_is_eight_letters_and_its_debug_output_hides_them() {
    assert_eq!(UserCode::new("bcdfghjk"), UserCode::new("BCDF-GHJK"));
    for refused in ["", "BCDF-GHJ", "BCDF-GHJKL", "BCDF-GH1K", "BCDFÉHJK"] {
        assert_eq!(UserCode::new(refused), Err(InvalidCode), "{refused:?}");
    }
    let shown = format!("{:?}", waiting(60, None));
    assert!(!shown.contains("BCDF"), "{shown}");
}

#[trial]
fn waiting_shows_the_code_spells_it_and_counts_down() {
    let mut rig = at(waiting(1182, None));
    assert!(rig.fixture.texts().iter().any(|text| text.text == "BCDF-GHJK"), "the code as the page shows it");
    assert_eq!(focused(&rig.fixture), SPELLED, "the focus lands on the code, spelled");
    assert!(has(&rig.fixture, "19:42 left"), "{}", names(&rig.fixture));
    rig.fixture.advance(2.0).idle(1);
    assert!(has(&rig.fixture, "19:40 left"), "{}", names(&rig.fixture));
    click(&mut rig.fixture, "Open Page Again");
    assert_eq!(request(&mut rig), Some(SignInRequest::OpenPageAgain));
    assert_eq!(request(&mut rig), None, "a request is taken once");
    assert!(rig.is_open::<SignInDialog>());
}

/// The browser comes back to the app by itself, so there is nothing to compare.
#[trial]
fn a_request_without_a_code_asks_for_none_and_still_counts_down() {
    let without_code = |trouble| SignInStage::Waiting(Approval::without_code(Duration::from_secs(1182)).trouble(trouble));
    let mut rig = at(without_code(None));
    assert!(!names(&rig.fixture).contains("this code"), "{}", names(&rig.fixture));
    assert_eq!(focused(&rig.fixture), "Approve the sign-in in your browser.");
    assert!(has(&rig.fixture, "19:42 left"), "{}", names(&rig.fixture));

    press_by_keyboard(&mut rig.fixture, "Open Page Again");
    assert_eq!(request(&mut rig), Some(SignInRequest::OpenPageAgain));
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(without_code(Some(WaitTrouble::BrowserDidNotOpen))));
    rig.fixture.idle(4).settle();
    assert_eq!(focused(&rig.fixture), "Approve the sign-in in your browser.", "the pressed button is gone");
    assert!(has(&rig.fixture, "Copy Link"));
}

#[trial]
fn a_second_request_without_a_code_announces_its_own_last_minute() {
    let last_minute = ["1 minute left to approve the sign-in."];
    let without_code = |seconds| SignInStage::Waiting(Approval::without_code(Duration::from_secs(seconds)));
    let mut rig = at(without_code(61));
    said(&rig.fixture);
    rig.fixture.advance(5.0).idle(2);
    assert_eq!(said(&rig.fixture), last_minute);
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(without_code(55)));
    rig.fixture.idle(2);
    assert!(said(&rig.fixture).is_empty(), "the same request is not announced again");

    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(without_code(70)));
    rig.fixture.idle(2);
    said(&rig.fixture);
    rig.fixture.advance(11.0).idle(2);
    assert_eq!(said(&rig.fixture), last_minute);
}

#[trial]
fn the_time_is_announced_at_one_minute_and_at_the_end() {
    let mut rig = at(waiting(70, None));
    said(&rig.fixture);
    rig.fixture.advance(5.0).idle(2);
    assert!(said(&rig.fixture).is_empty(), "counting is not announced");
    rig.fixture.advance(6.0).idle(2);
    assert_eq!(said(&rig.fixture), ["1 minute left to approve the sign-in."]);
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(waiting(55, None)));
    assert!(said(&rig.fixture).is_empty(), "the same request is not announced again");
    rig.fixture.advance(56.0).idle(3).settle();
    assert_eq!(said(&rig.fixture), ["This sign-in request expired."]);
    assert!(rig.with(|dialog: &mut SignInDialog| dialog.current() == &SignInStage::Stopped(SignInProblem::Expired)));
    assert!(!has(&rig.fixture, SPELLED), "a code that ran out is gone");
    click(&mut rig.fixture, "Try Again");
    assert_eq!(request(&mut rig), Some(SignInRequest::TryAgain));
}

#[trial]
fn the_link_is_offered_only_when_the_browser_did_not_open() {
    let mut rig = at(waiting(1182, None));
    assert!(!has(&rig.fixture, "Copy Link"));
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(waiting(1180, Some(WaitTrouble::BrowserDidNotOpen))));
    assert!(names(&rig.fixture).contains("Do not send this link to anyone."));
    click(&mut rig.fixture, "Copy Link");
    assert_eq!(request(&mut rig), Some(SignInRequest::CopyLink));
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(waiting(1170, Some(WaitTrouble::Interrupted))));
    assert!(!has(&rig.fixture, "Copy Link") && names(&rig.fixture).contains("The connection was interrupted. Trying again..."));
}

#[trial]
fn a_lost_connection_does_not_restart_the_time() {
    let mut rig = at(waiting(1182, None));
    rig.fixture.advance(400.0).idle(1);
    // The browser covers the window for ten minutes, and no pass runs.
    rig.fixture.advance(600.0);
    rig.with(|dialog: &mut SignInDialog| {
        let SignInStage::Waiting(approval) = dialog.current().clone() else { panic!("the request still waits") };
        dialog.set_stage(SignInStage::Waiting(approval.trouble(Some(WaitTrouble::Interrupted))));
    });
    assert!(names(&rig.fixture).contains("The connection was interrupted."));
    assert!(names(&rig.fixture).contains("3:0"), "about three minutes are left: {}", names(&rig.fixture));
}

/// The buttons change with the trouble, so the pressed one may be gone.
#[trial]
fn the_code_takes_the_focus_of_a_button_that_is_gone() {
    let mut rig = at(waiting(1182, None));
    press_by_keyboard(&mut rig.fixture, "Open Page Again");
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(waiting(1180, Some(WaitTrouble::BrowserDidNotOpen))));
    rig.fixture.idle(4).settle();
    assert_eq!(focused(&rig.fixture), SPELLED);

    let cancel = find(&rig.fixture, "Cancel");
    rig.fixture.access(AccessActionKind::Focus, &cancel).settle();
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(waiting(1170, Some(WaitTrouble::Interrupted))));
    rig.fixture.idle(4).settle();
    assert_eq!(focused(&rig.fixture), "Cancel", "a button that stays keeps the focus");
    let other = Approval::new(UserCode::new("LMNP-QRST").expect("a code"), Duration::from_secs(1200));
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(SignInStage::Waiting(other)));
    assert_eq!(focused(&rig.fixture), "L, M, N, P, Q, R, S, T", "a new code is read out");
}

/// With one button in the place of another, the second half of a double click must not close the dialog.
#[trial]
fn a_double_click_on_try_again_does_not_cancel() {
    // The service may answer with a new code before the second click.
    for answer in [SignInStage::Opening, waiting(1182, None)] {
        let mut rig = at(SignInStage::Stopped(SignInProblem::Unreachable));
        click(&mut rig.fixture, "Try Again");
        rig.with(|dialog: &mut SignInDialog| dialog.set_stage(answer.clone()));
        click(&mut rig.fixture, "Cancel");
        assert!(rig.is_open::<SignInDialog>(), "{answer:?}");
        rig.wait();
        click(&mut rig.fixture, "Cancel");
        assert!(matches!(rig.answer::<SignInDialog>(), Some(DialogResult::Cancel)), "{answer:?}");

        let mut rig = at(SignInStage::Stopped(SignInProblem::Unreachable));
        click(&mut rig.fixture, "Try Again");
        rig.with(|dialog: &mut SignInDialog| dialog.set_stage(answer.clone()));
        key(&mut rig.fixture, Key::Escape);
        assert!(!rig.is_open::<SignInDialog>(), "Escape is no second click: {answer:?}");
    }
}

/// The try can fail before the second click, and the stopped dialog has a Close.
#[trial]
fn a_double_click_on_try_again_does_not_close_the_failure_it_brings() {
    // The title row has a Close too; the footer's is the lower one.
    let close = |rig: &mut DialogRig| {
        let buttons = rig.fixture.by_role(Role::BUTTON).into_iter().filter(|button| rig.fixture.tree().name_of(button.node) == Some("Close"));
        let close = buttons.max_by(|a, b| a.rect.top().total_cmp(&b.rect.top())).expect("a Close button");
        rig.fixture.click(&close).settle();
    };
    let failed = || {
        let mut rig = at(SignInStage::Stopped(SignInProblem::Unreachable));
        click(&mut rig.fixture, "Try Again");
        rig.with(|dialog: &mut SignInDialog| dialog.set_stage(SignInStage::Stopped(SignInProblem::NotResponding)));
        rig
    };
    let mut rig = failed();
    close(&mut rig);
    assert!(rig.is_open::<SignInDialog>(), "the person would not see why it stopped");
    rig.wait();
    close(&mut rig);
    assert!(matches!(rig.answer::<SignInDialog>(), Some(DialogResult::Cancel)));

    let mut rig = failed();
    key(&mut rig.fixture, Key::Escape);
    assert!(!rig.is_open::<SignInDialog>(), "Escape is no second click");
}

/// Cancel and Close look as in the app's other dialogs, whatever a press on them has to wait for.
#[trial]
fn the_button_that_leaves_has_the_look_of_a_cancel() {
    let stages = [SignInStage::Opening, waiting(1182, None), SignInStage::Stopped(SignInProblem::Unreachable)];
    let outlined: Vec<_> = stages.into_iter().filter(|stage| !quiet_look_has_plain_text(&mut at(stage.clone()).fixture)).collect();
    assert!(outlined.is_empty(), "{outlined:?}");
}

/// The answer to a press can put another button in the pressed one's place.
#[trial]
fn a_double_click_asks_for_one_thing() {
    let not_opened = || waiting(1182, Some(WaitTrouble::BrowserDidNotOpen));
    let stopped = SignInStage::Stopped(SignInProblem::Unreachable);
    for (before, first, after, second, wanted) in [
        (stopped, "Try Again", not_opened(), "Copy Link", SignInRequest::CopyLink),
        (not_opened(), "Try Again", waiting(1182, None), "Open Page Again", SignInRequest::OpenPageAgain),
    ] {
        let mut rig = at(before);
        click(&mut rig.fixture, first);
        assert_eq!(request(&mut rig), Some(SignInRequest::TryAgain));
        rig.with(|dialog: &mut SignInDialog| dialog.set_stage(after.clone()));
        click(&mut rig.fixture, second);
        assert_eq!(request(&mut rig), None, "the second click was on its way: {second}");
        rig.wait();
        click(&mut rig.fixture, second);
        assert_eq!(request(&mut rig), Some(wanted));
    }
}

/// Cancel can stand where Copy Link stood.
#[trial]
fn a_double_click_on_copy_link_does_not_cancel() {
    let mut rig = at(waiting(1182, Some(WaitTrouble::BrowserDidNotOpen)));
    click(&mut rig.fixture, "Copy Link");
    assert_eq!(request(&mut rig), Some(SignInRequest::CopyLink));
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(waiting(1182, None)));
    click(&mut rig.fixture, "Cancel");
    assert!(rig.is_open::<SignInDialog>());
    rig.wait();
    click(&mut rig.fixture, "Cancel");
    assert!(matches!(rig.answer::<SignInDialog>(), Some(DialogResult::Cancel)));
}

/// When the browser did not open, copying the link is the step that goes on, so it has the main button's place: the
/// last of the footer, and right before Cancel on Windows.
#[trial]
fn copy_link_has_the_main_buttons_place_in_the_footer() {
    let rig = at(waiting(1182, Some(WaitTrouble::BrowserDidNotOpen)));
    let [again, cancel, copy] = ["Try Again", "Cancel", "Copy Link"].map(|label| find(&rig.fixture, label).rect);
    let (first, last) = if cfg!(windows) { (copy, cancel) } else { (cancel, copy) };
    assert!(again.right() <= first.left() && first.right() <= last.left(), "{again:?}, {cancel:?}, {copy:?}");
    assert!(again.height() == cancel.height() && cancel.height() == copy.height(), "{again:?}, {cancel:?}, {copy:?}");
}

/// From the left edge of the title to the right edge of the close button beside it.
fn width(rig: &DialogRig, title: &str) -> f32 {
    let texts = rig.fixture.texts();
    let title = texts.iter().find(|text| text.text == title).expect("the title");
    let close = rig.fixture.by_role(Role::BUTTON).into_iter().filter(|button| rig.fixture.tree().name_of(button.node) == Some("Close"));
    let close = close.min_by(|a, b| a.rect.top().total_cmp(&b.rect.top())).expect("the close button");
    close.rect.right() - title.rect.left()
}

#[trial]
fn the_dialog_keeps_its_width_from_step_to_step() {
    let mut rig = at(SignInStage::Opening);
    let first = width(&rig, "Sign In to ArtCraft");
    for stage in [
        waiting(1182, None),
        waiting(1182, Some(WaitTrouble::BrowserDidNotOpen)),
        waiting(1182, Some(WaitTrouble::Interrupted)),
        SignInStage::Stopped(SignInProblem::Declined),
        SignInStage::Stopped(SignInProblem::NoSecureStorage),
    ] {
        rig.with(|dialog: &mut SignInDialog| dialog.set_stage(stage.clone()));
        assert!((width(&rig, "Sign In to ArtCraft") - first).abs() < 1.0, "{stage:?}: {} and {first}", width(&rig, "Sign In to ArtCraft"));
    }
    let identity = DialogRig::open(IdentityDialog::new(name("mira")));
    assert!((width(&identity, "Is this you?") - first).abs() < 1.0, "nor does the question that follows");
}

/// The time left stands beside what it is about, and the code right under the line that names it.
#[trial]
fn the_wait_says_what_the_time_is_for_in_every_trouble() {
    for trouble in [None, Some(WaitTrouble::BrowserDidNotOpen), Some(WaitTrouble::Interrupted)] {
        let rig = at(waiting(1182, trouble));
        let texts = rig.fixture.texts();
        let line = |text: &str| texts.iter().find(|line| line.text == text).unwrap_or_else(|| panic!("{trouble:?}: no `{text}`")).rect;
        let (wait, left) = (line("Waiting for your approval..."), line("19:42 left"));
        assert!((wait.center().y - left.center().y).abs() < wait.height() / 2.0, "{trouble:?}: on one line");
        let (check, code) = (line("Check that the page shows this code:"), line("BCDF-GHJK"));
        let between = texts.iter().filter(|text| text.rect.top() > check.top() && text.rect.bottom() < code.bottom()).count();
        assert!(check.bottom() < code.top() && between == 0, "{trouble:?}: {check:?} and {code:?}");
    }
}

/// The app answers a request before the next pass, as it does after each run of the host.
#[trial]
fn a_try_that_ends_the_same_way_is_announced_again() {
    const CLOSED: &str = "Your browser did not open.";
    let mut rig = at(waiting(1182, Some(WaitTrouble::BrowserDidNotOpen)));
    said(&rig.fixture);
    let other = Approval::new(UserCode::new("LMNP-QRST").expect("a code"), Duration::from_secs(1200));
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(SignInStage::Waiting(other.trouble(Some(WaitTrouble::BrowserDidNotOpen)))));
    assert_eq!(said(&rig.fixture).iter().filter(|text| text.contains(CLOSED)).count(), 1, "a new code met the same trouble");

    let stopped = SignInStage::Stopped(SignInProblem::Unreachable);
    let mut rig = at(stopped.clone());
    said(&rig.fixture);
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(stopped.clone()));
    assert!(said(&rig.fixture).is_empty(), "the stage given again is no news");
    click(&mut rig.fixture, "Try Again");
    assert!(said(&rig.fixture).is_empty(), "nothing has ended yet");
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(stopped));
    assert_eq!(said(&rig.fixture).iter().filter(|text| text.contains("could not reach ArtCraft")).count(), 1);

    rig.wait();
    click(&mut rig.fixture, "Try Again");
    let stopped = SignInStage::Stopped(SignInProblem::Unreachable);
    for stage in [SignInStage::Opening, stopped.clone()] {
        rig.with(|dialog: &mut SignInDialog| dialog.set_stage(stage.clone()));
    }
    assert_eq!(said(&rig.fixture).iter().filter(|text| text.contains("could not reach ArtCraft")).count(), 1);
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(stopped));
    assert!(said(&rig.fixture).is_empty(), "one press makes one end news");
}

#[trial]
fn missing_password_storage_offers_help() {
    let mut rig = at(SignInStage::Stopped(SignInProblem::NoSecureStorage));
    assert!(names(&rig.fixture).contains("Sample App found no secure place to keep your sign-in."));
    click(&mut rig.fixture, "Get Help");
    assert_eq!(request(&mut rig), Some(SignInRequest::Help));
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(SignInStage::Stopped(SignInProblem::Declined)));
    assert!(!has(&rig.fixture, "Get Help") && names(&rig.fixture).contains("You are not signed in."));
}

#[trial]
fn an_injected_press_asks_for_nothing_and_a_screen_reader_press_does() {
    let mut rig = at(waiting(1182, Some(WaitTrouble::BrowserDidNotOpen)));
    inject_click(&mut rig.fixture, "Copy Link");
    assert_eq!(request(&mut rig), None, "a script cannot take the approval link");
    press_by_screen_reader(&mut rig.fixture, "Copy Link");
    assert_eq!(request(&mut rig), Some(SignInRequest::CopyLink));
}

#[trial]
fn escape_cancels_and_the_focus_goes_back_to_the_opener_after_a_stage_change() {
    let mut rig = at(SignInStage::Opening);
    rig.with(|dialog: &mut SignInDialog| dialog.set_stage(waiting(1182, None)));
    assert_eq!(focused(&rig.fixture), SPELLED);
    key(&mut rig.fixture, Key::Escape);
    assert!(matches!(rig.answer::<SignInDialog>(), Some(DialogResult::Cancel)));
    rig.fixture.idle(2).settle();
    assert_eq!(focused(&rig.fixture), OPENER);
}

#[trial]
fn a_new_account_and_another_page_name_are_explained() {
    let rig = DialogRig::open(SignInDialog::new(APP).stage(waiting(60, None)).replaces(Installation::ThisCopy).page_name("Sample Page"));
    let all = names(&rig.fixture);
    assert!(all.contains("This copy of Sample App will use the new account."), "{all}");
    assert!(all.contains("The page calls this app Sample Page."), "{all}");
}

#[trial]
fn is_this_you_keeps_the_sign_in_front_of_the_name_on_a_right_to_left_screen() {
    let mut rig = DialogRig::open(IdentityDialog::new(name("mira")));
    rig.fixture.direction(Direction::Rtl).settle();
    reads_left_to_right(&mut rig.fixture, &["@mira"]);
}

#[trial]
fn is_this_you_continues_on_the_persons_press_only() {
    let mut rig = DialogRig::open(IdentityDialog::new(name("mira")));
    assert_eq!(said(&rig.fixture).iter().filter(|text| text.contains("The browser signed in as @mira.")).count(), 1);
    assert!(focused(&rig.fixture).contains("@mira"), "the focus lands on the account");
    key(&mut rig.fixture, Key::Enter);
    assert!(rig.is_open::<IdentityDialog>(), "Enter accepts nothing");
    assert!(!rig.host.borrow_mut().confirm::<IdentityDialog>(rig.fixture.ctx()), "a script cannot confirm the dialog");
    let mut rig = DialogRig::open(IdentityDialog::new(name("mira")));
    click(&mut rig.fixture, "Continue");
    assert!(rig.is_open::<IdentityDialog>(), "a click that was on its way when the dialog appeared accepts nothing");
    rig.wait();
    inject_click(&mut rig.fixture, "Continue");
    assert!(rig.is_open::<IdentityDialog>(), "nor does a script after the wait");
    click(&mut rig.fixture, "Continue");
    assert!(matches!(rig.answer::<IdentityDialog>(), Some(DialogResult::Ok(()))));
}

#[trial]
fn the_line_in_place_of_a_code_is_shown_whole() {
    let long = "Bestätigen Sie die Anmeldung in dem Browserfenster, das sich gerade geöffnet hat, und kehren Sie danach zurück.";
    let rows = WordRows::new().row(Word::keyed("artcraft.approve", "Approve the sign-in in your browser."), long);
    let stage = SignInStage::Waiting(Approval::without_code(Duration::from_secs(1182)));
    let mut rig = DialogRig::open_with(SignInDialog::new(APP).stage(stage), rows);
    rig.fixture.room(vec2(320.0, 700.0)).settle();
    let shapes = rig.fixture.frame_shapes();
    let mut lines = shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(&text.galley) } else { None });
    let line = lines.find(|galley| galley.job.text.starts_with("Bestätigen")).expect("the line");
    assert!(!line.elided && line.rows.len() > 1, "{:?}", line.text());
}

/// Two long names that differ at the end must not look the same.
#[trial]
fn is_this_you_shows_a_long_name_whole() {
    let long = "studio-shared-account-for-the-marketing-department-of-the-northern-office-in-hamburg-b";
    let mut rig = DialogRig::open(IdentityDialog::new(name(long)));
    rig.fixture.room(vec2(320.0, 600.0)).settle();
    let shown =
        rig.fixture.texts().iter().filter(|text| text.text.contains("studio-shared")).map(|text| text.text.replace('\n', "")).collect::<Vec<_>>();
    assert!(shown.iter().any(|text| text.ends_with("hamburg-b")), "{shown:?}");
}

#[trial]
fn escape_and_not_me_refuse_the_account() {
    let mut rig = DialogRig::open(IdentityDialog::new(name("mira")));
    key(&mut rig.fixture, Key::Escape);
    assert!(matches!(rig.answer::<IdentityDialog>(), Some(DialogResult::Cancel)));
    let mut rig = DialogRig::open(IdentityDialog::new(name("mira")));
    click(&mut rig.fixture, "Not Me");
    assert!(matches!(rig.answer::<IdentityDialog>(), Some(DialogResult::Cancel)));
}
