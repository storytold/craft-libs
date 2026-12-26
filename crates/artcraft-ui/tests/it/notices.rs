//! The account's notice: which shows, when it is announced, and where the focus goes when it leaves.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_artcraft_ui::{Account, AccountAction, AccountNotices, AccountPage, Balance, Installation, LastBalance, SignOutDialog, SignedOut};
use craft_host::{AppInfo, Host};
use craft_i18n::{CalendarDate, DateTime, Digits, I18n, Region};
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::access::focused_key;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, vec2};

use crate::support::{APP, AccountRig, Shows, click, find, focused, has, inject_click, key, mira, name, names, press_by_keyboard, said};

const PAGE: Shows = Shows::Page(Installation::Shared);
const UNKNOWN: &str = "Your credit balance is not available right now.";
const SIGNED_OUT: &str = "You were signed out of ArtCraft.";
const LOCKED: &str = "Sample App could not open your saved sign-in. Unlock your computer's password storage, then try again.";

fn known(credits: u64) -> Account {
    Account::SignedIn(mira(Balance::Known(credits)))
}

fn unknown() -> Account {
    Account::SignedIn(mira(Balance::Unknown(None)))
}

fn count(said: &[String], text: &str) -> usize {
    said.iter().filter(|said| said.contains(text)).count()
}

#[trial]
fn an_unknown_balance_is_announced_once_until_a_reading_succeeds() {
    let mut rig = AccountRig::new(Shows::TwoRows, known(512));
    said(&rig.fixture);
    rig.set(unknown());
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 1, "two panels show the notice and it is said once");
    rig.set(Account::SignedIn(mira(Balance::Loading)));
    rig.set(unknown());
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 0, "a reading that fails again is no news");
    rig.set(known(500));
    assert!(!names(&rig.fixture).contains(UNKNOWN));
    rig.set(unknown());
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 1, "after a reading succeeded it is");
}

#[trial]
fn the_last_known_balance_is_given_with_its_time() {
    let day = |day| CalendarDate::new(2026, 12, day).expect("a day");
    let at = DateTime { date: day(14), hour: 10, minute: 42, second: 0 };
    let last = |today| Account::SignedIn(mira(Balance::Unknown(Some(LastBalance::new(512, at, today)))));
    let mut rig = AccountRig::new(PAGE, last(day(14)));
    let all = names(&rig.fixture);
    assert!(all.contains("The last known balance was 512 credits at 10:42"), "{all}");
    assert!(!has(&rig.fixture, "Dismiss"), "it stands until a reading succeeds");
    rig.set(last(day(16)));
    let all = names(&rig.fixture);
    assert!(all.contains("512 credits on Dec 14, 2026 at 10:42"), "a reading of another day has its date: {all}");
}

/// The time follows the person's region: Germany has 24 hours and no PM.
#[trial]
fn the_time_of_the_last_balance_follows_the_region() {
    let today = CalendarDate::new(2026, 12, 14).expect("a day");
    let at = DateTime { date: today, hour: 22, minute: 42, second: 0 };
    let mut rig = AccountRig::new(PAGE, Account::SignedIn(mira(Balance::Unknown(Some(LastBalance::new(512, at, today))))));
    let i18n = I18n::from_owned([("de".to_owned(), String::new(), String::new())], &["de"]).0;
    i18n.set_region(&Region::from_tag("de-DE"), Digits::Locale);
    rig.fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())).settle();
    assert!(names(&rig.fixture).contains("512 credits at 22:42."), "{}", names(&rig.fixture));
}

#[trial]
fn the_signed_out_notice_is_dismissed_until_the_person_signs_in_again() {
    let mut rig = AccountRig::new(Shows::Row, Account::SignedOut(SignedOut::Ended));
    assert_eq!(count(&said(&rig.fixture), SIGNED_OUT), 1);
    click(&mut rig.fixture, "Sign In with Browser");
    assert_eq!(rig.asked(), [AccountAction::SignIn]);
    click(&mut rig.fixture, "Dismiss");
    assert!(!names(&rig.fixture).contains(SIGNED_OUT));
    assert!(rig.asked().is_empty(), "dismissing asks the app for nothing");
    rig.set(known(512));
    rig.set(Account::SignedOut(SignedOut::Ended));
    assert_eq!(count(&said(&rig.fixture), SIGNED_OUT), 1, "a sign-in that ends later is news again");
}

#[trial]
fn a_sign_in_artcraft_did_not_accept_says_so() {
    let mut rig = AccountRig::new(Shows::Row, Account::SignedOut(SignedOut::NotAccepted));
    assert!(names(&rig.fixture).contains("ArtCraft did not accept your saved sign-in. Sign in again."));
    inject_click(&mut rig.fixture, "Sign In with Browser");
    assert!(rig.asked().is_empty(), "a script cannot sign in from a notice");
}

#[trial]
fn locked_storage_stands_in_place_of_the_invitation() {
    let mut rig = AccountRig::new(PAGE, Account::Locked(name("mira")));
    assert_eq!(count(&said(&rig.fixture), LOCKED), 1, "{}", names(&rig.fixture));
    assert!(!has(&rig.fixture, "Create Account"), "somebody is signed in");
    click(&mut rig.fixture, "Try Again");
    click(&mut rig.fixture, "Sign In Again");
    assert_eq!(rig.asked(), [AccountAction::TryAgain, AccountAction::SignIn]);
    click(&mut rig.fixture, "Dismiss");
    assert!(rig.asked().is_empty());
    assert!(!names(&rig.fixture).contains(LOCKED) && has(&rig.fixture, "Sign In with Browser"), "dismissing it shows the signed-out page");
}

#[trial]
fn a_sign_in_from_another_app_is_said_once_and_offers_another_account() {
    let mut rig = AccountRig::new(PAGE, Account::SignedIn(mira(Balance::Known(512)).from_other_app(true)));
    assert_eq!(count(&said(&rig.fixture), "You signed in from another Craft app."), 1);
    click(&mut rig.fixture, "Use Another Account...");
    assert_eq!(rig.asked(), [AccountAction::UseAnother]);
    click(&mut rig.fixture, "Dismiss");
    assert!(!has(&rig.fixture, "Use Another Account..."));
    let noor = craft_artcraft_ui::SignedIn::new(name("noor"), Balance::Known(3)).from_other_app(true);
    rig.set(Account::SignedIn(noor));
    assert!(has(&rig.fixture, "Use Another Account..."), "another account is news");
}

#[trial]
fn an_unknown_balance_comes_before_the_other_app_line() {
    let rig = AccountRig::new(PAGE, Account::SignedIn(mira(Balance::Unknown(None)).from_other_app(true)));
    assert!(names(&rig.fixture).contains(UNKNOWN));
    assert!(!has(&rig.fixture, "Use Another Account..."), "one notice at a time");
}

#[trial]
fn a_notice_waits_until_the_person_lets_go() {
    let mut rig = AccountRig::new(Shows::Row, known(512));
    said(&rig.fixture);
    let from = find(&rig.fixture, "512 credits").rect.center();
    rig.fixture.drag_hold_at(from, vec2(20.0, 30.0));
    *rig.account.borrow_mut() = unknown();
    rig.fixture.frame_held(Vec::new());
    rig.fixture.frame_held(Vec::new());
    assert!(!names(&rig.fixture).contains(UNKNOWN), "nothing moves under a drag");
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 0);
    rig.fixture.release_at(from + vec2(20.0, 30.0)).idle(2).settle();
    assert!(names(&rig.fixture).contains(UNKNOWN));
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 1);
}

#[trial]
fn a_notice_takes_no_focus_and_leaves_its_focus_to_refresh() {
    let mut rig = AccountRig::new(Shows::Row, known(512));
    press_by_keyboard(&mut rig.fixture, "Buy Credits on Website");
    rig.set(Account::SignedIn(mira(Balance::Known(512)).from_other_app(true)));
    assert_eq!(focused(&rig.fixture), "Buy Credits on Website", "a new notice leaves the focus where it is");
    press_by_keyboard(&mut rig.fixture, "Dismiss");
    rig.fixture.idle(2).settle();
    assert_eq!(focused(&rig.fixture), "Refresh");
}

/// With the notice in two panels, the focus stays in the panel whose notice had it.
#[trial]
fn the_focus_stays_in_the_panel_of_the_notice_that_had_it() {
    let mut rig = AccountRig::new(Shows::TwoRows, unknown());
    let lowest = |rig: &AccountRig| {
        let refresh = rig.fixture.by_role(Role::BUTTON).into_iter().filter(|button| rig.fixture.tree().name_of(button.node) == Some("Refresh"));
        refresh.max_by(|a, b| a.rect.top().total_cmp(&b.rect.top())).expect("a Refresh")
    };
    // Each row has the Refresh of its notice alone.
    let action = lowest(&rig);
    rig.fixture.access(AccessActionKind::Focus, &action).settle();
    assert_eq!(focused_key(rig.fixture.tree()), action.node);
    rig.set(known(512));
    let row = lowest(&rig);
    assert_ne!(row.node, action.node, "the notice and its Refresh are gone");
    assert_eq!(focused_key(rig.fixture.tree()), row.node, "the lower panel's Refresh has the focus");
}

/// The balance arrives in the frame in which the person tabs on from the notice.
#[trial]
fn a_tab_in_the_frame_the_notice_leaves_keeps_where_it_went() {
    let mut rig = AccountRig::new(PAGE, unknown());
    let refresh = find(&rig.fixture, "Refresh");
    rig.fixture.access(AccessActionKind::Focus, &refresh).settle();
    *rig.account.borrow_mut() = known(512);
    key(&mut rig.fixture, Key::Tab);
    rig.fixture.idle(2).settle();
    assert_eq!(focused(&rig.fixture), "Buy Credits on Website");
}

/// The credits line gives way to the notice when a reading fails, with the Refresh that started it.
#[trial]
fn a_reading_that_fails_leaves_the_focus_of_refresh_to_the_notice() {
    for shows in [PAGE, Shows::Row] {
        let mut rig = AccountRig::new(shows, known(512));
        press_by_keyboard(&mut rig.fixture, "Refresh");
        assert_eq!(focused(&rig.fixture), "Refresh", "the reading keeps the focus in place");
        rig.set(unknown());
        assert_eq!(focused(&rig.fixture), UNKNOWN, "the notice takes it");
        press_by_keyboard(&mut rig.fixture, "Refresh");
        assert_eq!(rig.asked(), [AccountAction::Refresh; 2]);
        rig.set(known(700));
        assert_eq!(focused(&rig.fixture), "Refresh", "the credits line has it back");
        assert!(!rig.focus_lost.get());
    }

    let mut elsewhere = AccountRig::new(Shows::Row, known(512));
    press_by_keyboard(&mut elsewhere.fixture, "Buy Credits on Website");
    elsewhere.set(unknown());
    assert_eq!(focused(&elsewhere.fixture), "Buy Credits on Website", "a control that stays keeps it");
}

#[trial]
fn a_signed_out_notice_leaves_its_focus_to_signing_in() {
    let mut rig = AccountRig::new(PAGE, Account::Locked(name("mira")));
    press_by_keyboard(&mut rig.fixture, "Dismiss");
    rig.fixture.idle(2).settle();
    assert_eq!(focused(&rig.fixture), "Sign In with Browser");

    let mut row = AccountRig::new(Shows::Row, Account::Locked(name("mira")));
    press_by_keyboard(&mut row.fixture, "Dismiss");
    row.fixture.idle(2).settle();
    assert!(row.focus_lost.get(), "a row without Refresh tells the panel to move the focus");
}

#[trial]
fn the_credits_are_announced_after_the_persons_refresh_only() {
    let mut rig = AccountRig::new(Shows::Row, known(512));
    said(&rig.fixture);
    rig.set(known(500));
    assert!(said(&rig.fixture).is_empty(), "credits spent are not announced");
    click(&mut rig.fixture, "Refresh");
    assert!(said(&rig.fixture).is_empty(), "nothing is said before the reading ends");
    rig.set(known(700));
    assert_eq!(said(&rig.fixture), ["700 credits"]);
    rig.set(Account::SignedIn(mira(Balance::Known(700)).refreshing(true)));
    rig.set(known(800));
    assert!(said(&rig.fixture).is_empty(), "a reading the app started is not announced");
}

#[trial]
fn a_refresh_the_app_answers_without_a_reading_is_announced_once() {
    let mut rig = AccountRig::new(Shows::Row, known(512));
    said(&rig.fixture);
    rig.reads.set(false);
    click(&mut rig.fixture, "Refresh");
    assert!(said(&rig.fixture).is_empty(), "the app has a moment to start");
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(said(&rig.fixture), ["512 credits"], "the person hears the balance the app has");
    rig.set(Account::SignedIn(mira(Balance::Known(512)).refreshing(true)));
    rig.set(known(700));
    assert!(said(&rig.fixture).is_empty(), "the app's next own reading is not the person's");
}

#[trial]
fn a_try_that_fails_again_is_announced() {
    let mut rig = AccountRig::new(Shows::Row, unknown());
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 1);
    click(&mut rig.fixture, "Refresh");
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 0, "the reading still runs");
    rig.set(unknown());
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 1, "the reading the person asked for failed");

    let mut locked = AccountRig::new(PAGE, Account::Locked(name("mira")));
    said(&locked.fixture);
    click(&mut locked.fixture, "Try Again");
    assert_eq!(count(&said(&locked.fixture), LOCKED), 0, "the try still runs");
    locked.notices.borrow_mut().still_locked();
    locked.fixture.idle(2).settle();
    assert_eq!(count(&said(&locked.fixture), LOCKED), 1, "the storage is still locked");
}

#[trial]
fn a_notice_is_news_again_for_a_new_sign_in_and_for_another_account() {
    let mut rig = AccountRig::new(PAGE, unknown());
    said(&rig.fixture);
    rig.set(Account::SignedOut(SignedOut::ByChoice));
    rig.set(unknown());
    assert_eq!(count(&said(&rig.fixture), UNKNOWN), 1, "the same person signed in again");

    let mut locked = AccountRig::new(PAGE, Account::Locked(name("mira")));
    click(&mut locked.fixture, "Dismiss");
    locked.set(Account::Locked(name("noor")));
    assert!(names(&locked.fixture).contains(LOCKED), "dismissing one account's notice says nothing of another's");
}

#[trial]
fn a_control_that_leaves_with_the_account_hands_its_focus_on() {
    let mut rig = AccountRig::new(PAGE, known(512));
    press_by_keyboard(&mut rig.fixture, "Sign Out...");
    rig.set(Account::SignedOut(SignedOut::ByChoice));
    assert_eq!(focused(&rig.fixture), "Sign In with Browser");
    rig.set(known(512));
    assert_eq!(focused(&rig.fixture), "Refresh");

    for shows in [PAGE, Shows::Row] {
        let mut locked = AccountRig::new(shows, known(512));
        press_by_keyboard(&mut locked.fixture, "Buy Credits on Website");
        locked.set(Account::Locked(name("mira")));
        assert_eq!(focused(&locked.fixture), LOCKED, "the notice of the locked storage takes it");
        key(&mut locked.fixture, Key::Tab);
        assert_eq!(focused(&locked.fixture), "Try Again", "and Tab goes on to its button");
        assert!(!locked.focus_lost.get());
    }

    let mut unfocused = AccountRig::new(PAGE, known(512));
    unfocused.set(Account::SignedOut(SignedOut::ByChoice));
    assert_eq!(focused(&unfocused.fixture), "", "a page without the focus takes none");
}

/// The page in a window whose dialog signs the person out: the button that opened the dialog is gone when it closes.
#[trial]
fn signing_out_through_the_dialog_leaves_the_focus_on_signing_in() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let (mut account, mut notices) = (known(512), AccountNotices::new());
    let mut fixture = Fixture::new(move |ui| {
        let action = AccountPage::new(APP, &account, Installation::Shared, &mut notices).show(ui);
        let mut host = shown.borrow_mut();
        if action == Some(AccountAction::SignOut) {
            host.open(SignOutDialog::new(APP, Installation::Shared));
        }
        host.run(ui);
        if let Some(dialog) = host.get_mut::<SignOutDialog>()
            && dialog.take_request().is_some()
        {
            dialog.finish();
            account = Account::SignedOut(SignedOut::ByChoice);
        }
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    press_by_keyboard(&mut fixture, "Sign Out...");
    // The dialog stays open longer than a few passes.
    fixture.idle(8).settle();
    press_by_keyboard(&mut fixture, "Sign Out");
    fixture.idle(8).settle();
    assert!(!host.borrow().is_open::<SignOutDialog>());
    assert_eq!(focused(&fixture), "Sign In with Browser");
}
