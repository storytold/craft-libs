//! The account page and row: what each state shows and reports.

use std::sync::Arc;

use craft_artcraft_ui::{
    Account, AccountAction, AccountName, AccountNotices, AccountPage, ArtCraftWords, Balance, Installation, SignedIn, SignedOut, WebPage,
};
use craft_host::{AppInfo, Host};
use craft_i18n::{Format, I18n, strip_isolates};
use craft_ui::contract::Role;
use craft_ui::runtime::env::{Direction, Scale, Word, WordRows, WordSet as _, WordsOverride, with_env};
use craft_ui::testing::relations::{above, inside};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Rect, vec2};

use crate::support::{
    APP, AccountRig, Shows, click, find, has, inject_click, lines_read_left_to_right, mira, name, names, names_as_drawn, press_by_screen_reader,
    reads_left_to_right,
};

const PAGE: Shows = Shows::Page(Installation::Shared);

fn signed_in(credits: u64) -> Account {
    Account::SignedIn(mira(Balance::Known(credits)))
}

#[trial]
fn an_account_name_is_cleaned_and_starts_with_one_at_sign() {
    assert_eq!(name("mira").as_str(), "@mira");
    assert_eq!(name("@mira").as_str(), "@mira", "the server's own sign is not doubled");
    assert_eq!(name("mi\u{202E}ra\n").as_str(), "@mira", "a hidden character cannot disguise a name");
    assert!(AccountName::new("").is_none() && AccountName::new(" @\u{200B} ").is_none(), "a name nobody could read is refused");
}

#[trial]
fn a_very_long_name_is_cut_on_the_page_and_stays_another_account() {
    let long = |end: &str| name(&format!("{}{end}", "a".repeat(200)));
    assert_ne!(long("b"), long("c"), "names that differ only at the end are two accounts");
    let rig = AccountRig::new(PAGE, Account::SignedIn(SignedIn::new(long("b"), Balance::Known(512))));
    let texts = rig.fixture.texts();
    let line = texts.iter().find(|painted| painted.text.starts_with("Signed in as")).expect("whose account it is");
    assert!(line.elided && line.clip.contains_rect(line.rect), "{line:?}");
    assert!(names(&rig.fixture).contains(long("b").as_str()), "a screen reader gets the whole name");
}

#[trial]
fn a_cut_name_on_a_right_to_left_page_is_read_once() {
    let long = name(&"a".repeat(200));
    let label = format!("Signed in as {}", long.as_str());
    let mut rig = AccountRig::new(PAGE, Account::SignedIn(SignedIn::new(long, Balance::Known(512))));
    rig.fixture.direction(Direction::Rtl).settle();
    let line = rig.fixture.texts().iter().find(|painted| strip_isolates(&painted.text) == label).expect("whose account it is");
    assert!(line.elided, "{line:?}");
    let node = find(&rig.fixture, &label).node;
    assert_eq!(rig.fixture.tree().description_of(node), None);
}

/// A name that fits its line is not cut.
#[trial]
fn a_name_is_whole_while_there_is_room() {
    let long = "mirabellawatercolorandinkstudio-of-the-northern-lakes";
    for shows in [PAGE, Shows::Row] {
        let mut rig = AccountRig::new(shows, Account::SignedIn(SignedIn::new(name(long), Balance::Known(512))));
        rig.fixture.room(vec2(440.0, 600.0)).settle();
        let texts = rig.fixture.texts();
        let line = texts.iter().find(|painted| painted.text.contains("@mira")).expect("whose account it is");
        assert!(line.text.ends_with("northern-lakes") && !line.elided, "{line:?}");
    }
}

#[trial]
fn the_signed_in_page_reports_each_control() {
    let mut rig = AccountRig::new(PAGE, signed_in(512));
    assert!(has(&rig.fixture, "Signed in as @mira") && has(&rig.fixture, "512 credits"), "{}", names(&rig.fixture));
    assert!(!has(&rig.fixture, "Sign In with Browser"));
    for (label, action) in [
        ("Sign Out...", AccountAction::SignOut),
        ("Refresh", AccountAction::Refresh),
        ("Buy Credits on Website", AccountAction::Open(WebPage::BuyCredits)),
        ("Open ArtCraft Website", AccountAction::Open(WebPage::Website)),
        ("Get Help", AccountAction::Open(WebPage::Help)),
        ("AI Integrations", AccountAction::AiIntegrations),
    ] {
        click(&mut rig.fixture, label);
        assert_eq!(rig.asked(), [action], "{label}");
    }
}

#[trial]
fn the_signed_out_page_offers_signing_in_and_shows_no_notice() {
    let mut rig = AccountRig::new(PAGE, Account::SignedOut(SignedOut::ByChoice));
    assert!(names(&rig.fixture).contains("Sign in to use your ArtCraft account"));
    assert!(!names(&rig.fixture).contains("You were signed out"), "someone who never signed in is not told they are signed out");
    assert!(!has(&rig.fixture, "Buy Credits on Website"));
    for (label, action) in [
        ("Sign In with Browser", AccountAction::SignIn),
        ("Create Account", AccountAction::Open(WebPage::CreateAccount)),
        ("Get Help", AccountAction::Open(WebPage::Help)),
    ] {
        click(&mut rig.fixture, label);
        assert_eq!(rig.asked(), [action], "{label}");
    }
}

#[trial]
fn an_injected_press_is_not_reported_and_a_screen_reader_press_is() {
    let mut rig = AccountRig::new(PAGE, Account::SignedOut(SignedOut::ByChoice));
    inject_click(&mut rig.fixture, "Sign In with Browser");
    assert!(rig.asked().is_empty(), "a script cannot start a sign-in");
    press_by_screen_reader(&mut rig.fixture, "Sign In with Browser");
    assert_eq!(rig.asked(), [AccountAction::SignIn], "a screen reader's press is the person's");

    let mut rig = AccountRig::new(Shows::Row, signed_in(512));
    inject_click(&mut rig.fixture, "Buy Credits on Website");
    assert!(rig.asked().is_empty(), "nor open the website from the row");
}

#[trial]
fn the_line_under_buy_names_the_account_the_website_needs() {
    for shows in [PAGE, Shows::Row] {
        let rig = AccountRig::new(shows, signed_in(512));
        let texts = rig.fixture.texts();
        let check = texts.iter().find(|painted| painted.text.contains("check that the website is signed in as @mira.")).expect("the line");
        assert!(check.text.ends_with("Credits go to the account that is signed in there."), "it says why: {check:?}");
        let buy = find(&rig.fixture, "Buy Credits on Website");
        assert!(above(buy.rect, check.rect), "{:?} above {:?}", buy.rect, check.rect);
        let description = rig.fixture.tree().description_of(buy.node).unwrap_or_default().to_owned();
        assert!(description.contains("Sample App uses @mira"), "the tip names the account too: {description:?}");
    }
}

#[trial]
fn on_a_right_to_left_screen_the_name_keeps_its_sign_in_front() {
    let check = "Before you buy, check that the website is signed in as @mira. Credits go to the account that is signed in there.";
    let mut page = AccountRig::new(PAGE, signed_in(512));
    page.fixture.direction(Direction::Rtl).settle();
    let on_website = format!("Plans, payments and account settings are on the website. {check}");
    lines_read_left_to_right(&mut page.fixture, &["Signed in as @mira", &on_website]);
    let mut row = AccountRig::new(Shows::Row, signed_in(512));
    row.fixture.direction(Direction::Rtl).settle();
    lines_read_left_to_right(&mut row.fixture, &["@mira", check]);
    let tip = "Sample App uses @mira. Credits bought in another account do not appear here.";
    let buy = find(&row.fixture, "Buy Credits on Website");
    assert_eq!(row.fixture.tree().description_of(buy.node), Some(tip), "a screen reader gets the tip without marks");
    row.fixture.frame(vec![pointer::moved(buy.rect.center())]).advance(2.0).idle(2).settle();
    reads_left_to_right(&mut row.fixture, &[tip]);
}

/// A translated sentence keeps its own direction around the name, and a name in right-to-left letters keeps its own.
#[trial]
fn right_to_left_text_keeps_its_direction() {
    let account = |user: &str| Account::SignedIn(SignedIn::new(name(user), Balance::Known(512)));
    let shown = account("mira");
    let mut notices = AccountNotices::new();
    let mut page = Fixture::new(move |ui| {
        let rows = WordRows::new()
            .row(Word::keyed("artcraft.signedInAs", "Signed in as {name}"), "تم تسجيل الدخول باسم {name}")
            .row(ArtCraftWords::word("artcraft.checkWebsite").expect("the word"), "تحقق من {name}.");
        with_env(
            ui,
            |overrides| overrides.words = Some(WordsOverride::Overlay(rows)),
            |ui| {
                let _ = AccountPage::new(APP, &shown, Installation::Shared, &mut notices).show(ui);
            },
        );
    });
    page.room(vec2(520.0, 700.0)).direction(Direction::Rtl).settle();
    let lines = names_as_drawn(&mut page);
    let (_, line) = lines.iter().find(|(written, _)| written.starts_with('ت')).expect("the translated line");
    assert!(line.starts_with("@mira"), "the sentence begins at the right and ends with the name at the left: {line:?}");
    let (_, note) = lines.iter().find(|(written, _)| written.starts_with("Plans")).expect("the line about the website");
    assert!(note.contains("website."), "the sentence that is not translated ends at its right: {note:?}");
    assert!(note.contains(".@mira"), "the translated one after it ends at its left: {note:?}");

    let mut row = AccountRig::new(Shows::Row, account("سارة"));
    row.fixture.direction(Direction::Rtl).settle();
    let lines = names_as_drawn(&mut row.fixture);
    let (_, drawn) = lines.iter().find(|(written, _)| written == "@سارة").expect("the name");
    assert!(drawn.ends_with('@'), "the name begins at the right: {drawn:?}");
}

/// The painted text that says the balance.
fn balance(fixture: &Fixture) -> Rect {
    let texts = fixture.texts();
    texts.iter().find(|painted| painted.text.ends_with(" credits")).unwrap_or_else(|| panic!("no balance: {texts:?}")).rect
}

#[trial]
fn buy_stands_at_the_end_of_the_balance_line_and_under_it_on_a_narrow_page() {
    let mut rig = AccountRig::new(PAGE, signed_in(512));
    for (width, one_line) in [(440.0, true), (280.0, false)] {
        rig.fixture.room(vec2(width, 600.0)).settle();
        let (credits, buy) = (balance(&rig.fixture), find(&rig.fixture, "Buy Credits on Website").rect);
        let refresh = refreshes(&rig)[0].rect;
        assert!(credits.right() <= refresh.left(), "{credits:?} before {refresh:?}");
        if one_line {
            assert!(credits.y_range().contains(buy.center().y) && refresh.right() <= buy.left(), "{buy:?} beside {credits:?}");
        } else {
            assert!(above(refresh, buy) && buy.left() <= refresh.left(), "{buy:?} under {credits:?}");
        }
    }
}

/// A balance of many digits stays on one line beside Refresh instead of breaking between the number and its word.
#[trial]
fn a_large_balance_takes_one_line_on_a_narrow_page() {
    let mut rig = AccountRig::new(PAGE, signed_in(512));
    rig.fixture.room(vec2(280.0, 600.0)).settle();
    let small = balance(&rig.fixture);
    rig.set(signed_in(1_234_567));
    let large = balance(&rig.fixture);
    assert!(large.height() < small.height(), "a smaller type on one line: {large:?} and {small:?}");
    assert!(large.right() <= refreshes(&rig)[0].rect.left());
}

/// The row's first line keeps its height and the name its place when the credits give way to the notice.
#[trial]
fn the_rows_name_stays_in_place_without_the_credits() {
    let mut rig = AccountRig::new(Shows::Row, signed_in(512));
    let places = |rig: &AccountRig| (find(&rig.fixture, "@mira").rect.min, find(&rig.fixture, "Buy Credits on Website").rect.min);
    let known = places(&rig);
    rig.set(Account::SignedIn(mira(Balance::Unknown(None))));
    let unknown = places(&rig);
    assert!((known.0 - unknown.0).length() <= 0.5 && (known.1 - unknown.1).length() <= 0.5, "{known:?} and {unknown:?}");
}

/// Refresh ends where the buttons and notices of the panel end, with no room of a square box beside its glyph.
#[trial]
fn the_rows_refresh_ends_at_the_panels_edge() {
    let rig = AccountRig::new(Shows::Row, signed_in(512));
    let (refresh, shown) = (refreshes(&rig)[0].rect, rig.fixture.shown());
    assert!((refresh.right() - shown.right()).abs() <= 0.5, "{refresh:?} in {shown:?}");
    assert!(refresh.width() < refresh.height(), "{refresh:?} is narrower than a square button");
}

#[trial]
fn a_balance_that_is_not_known_is_never_shown_as_a_number() {
    let mut rig = AccountRig::new(PAGE, Account::SignedIn(mira(Balance::Loading)));
    assert!(has(&rig.fixture, "Checking your credits..."));
    rig.set(Account::SignedIn(mira(Balance::Unknown(None))));
    assert!(!has(&rig.fixture, "Checking your credits..."));
    assert!(!names(&rig.fixture).contains("0 credits"), "{}", names(&rig.fixture));
    rig.set(signed_in(1));
    assert!(has(&rig.fixture, "1 credit"), "one credit is singular");
    rig.set(signed_in(0));
    assert!(has(&rig.fixture, "0 credits"), "a balance read as 0 is shown");
}

fn refreshes(rig: &AccountRig) -> Vec<Target> {
    let buttons = rig.fixture.by_role(Role::BUTTON).into_iter();
    buttons.filter(|button| rig.fixture.tree().name_of(button.node) == Some("Refresh")).collect()
}

/// The notice says that the balance is not known and has the one Refresh. While the app reads, that button says so in
/// its place and takes no press.
#[trial]
fn an_unknown_balance_is_said_once_with_one_refresh() {
    for shows in [PAGE, Shows::Row] {
        let mut rig = AccountRig::new(shows, Account::SignedIn(mira(Balance::Unknown(None))));
        assert_eq!(rig.fixture.texts().iter().filter(|text| text.text.contains("not available")).count(), 1, "{:?}", rig.fixture.texts());
        assert_eq!(refreshes(&rig).len(), 1);
        let (refresh, buy) = (refreshes(&rig)[0].rect, find(&rig.fixture, "Buy Credits on Website").rect);
        click(&mut rig.fixture, "Refresh");
        assert_eq!(rig.asked(), [AccountAction::Refresh]);
        assert!(refreshes(&rig).is_empty(), "{}", names(&rig.fixture));
        let checking = find(&rig.fixture, "Checking your credits...").rect;
        assert_eq!((checking.min.y, checking.max.y), (refresh.min.y, refresh.max.y), "the button keeps its line");
        assert_eq!(find(&rig.fixture, "Buy Credits on Website").rect, buy, "and nothing else moves");
        rig.fixture.click_at(refresh.center()).settle();
        assert!(rig.asked().is_empty(), "the second half of a double click asks for no second reading");
        rig.set(Account::SignedIn(mira(Balance::Unknown(None))));
        assert_eq!(refreshes(&rig)[0].rect, refresh, "a reading that fails leaves it as it was");
    }
}

/// A reading changes no place on the page and takes no second press.
#[trial]
fn a_reading_moves_nothing_under_the_credits() {
    for shows in [PAGE, Shows::Row] {
        let mut rig = AccountRig::new(shows, signed_in(512));
        let places = |rig: &AccountRig| (refreshes(rig)[0].rect, find(&rig.fixture, "Buy Credits on Website").rect);
        let still = places(&rig);
        click(&mut rig.fixture, "Refresh");
        assert_eq!(rig.asked(), [AccountAction::Refresh]);
        assert_eq!(places(&rig), still, "the spinner stands in the icon's place");
        click(&mut rig.fixture, "Refresh");
        assert!(rig.asked().is_empty(), "the reading already runs");
        rig.set(Account::SignedIn(mira(Balance::Loading)));
        assert_eq!(places(&rig).1, still.1, "nor does the first reading move what stands under it");
    }
}

/// The page's own button signs in, so the notice above it has no second one. A row has only the notice's.
#[trial]
fn a_sign_in_that_ended_is_offered_one_way_back() {
    for ended in [SignedOut::Ended, SignedOut::NotAccepted] {
        for shows in [PAGE, Shows::Row] {
            let rig = AccountRig::new(shows, Account::SignedOut(ended));
            let ways = rig.fixture.by_role(Role::BUTTON).into_iter();
            let ways = ways.filter(|button| rig.fixture.tree().name_of(button.node) == Some("Sign In with Browser")).count();
            assert_eq!(ways, 1, "{ended:?}: {}", names(&rig.fixture));
        }
    }
}

#[trial]
fn credits_follow_the_persons_number_format() {
    let mut rig = AccountRig::new(PAGE, signed_in(12_512));
    let i18n = I18n::from_owned([("de".to_owned(), String::new(), String::new())], &["de"]).0;
    i18n.set_format(Format::from_tag("de"));
    rig.fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())).settle();
    assert!(has(&rig.fixture, "12.512 credits"), "{}", names(&rig.fixture));
}

#[trial]
fn the_page_says_which_apps_share_the_sign_in() {
    for (installation, line) in [
        (Installation::Shared, "This sign-in is shared by the Craft apps on this computer."),
        (Installation::ThisCopy, "This sign-in is used only by this copy of Sample App."),
        (Installation::PortableFolder, "This sign-in is shared by the Craft apps in the same portable folder."),
    ] {
        let rig = AccountRig::new(Shows::Page(installation), signed_in(512));
        assert!(has(&rig.fixture, line), "{}", names(&rig.fixture));
    }
}

#[trial]
fn the_web_build_only_leads_to_the_desktop_app() {
    let mut rig = AccountRig::new(Shows::Page(Installation::Web), Account::SignedOut(SignedOut::Ended));
    assert!(!has(&rig.fixture, "Sign In with Browser"), "the web build has no sign-in");
    click(&mut rig.fixture, "Get the Desktop App");
    assert_eq!(rig.asked(), [AccountAction::Open(WebPage::DesktopApp)]);
}

#[trial]
fn a_name_of_wide_letters_is_cut_at_the_edge_of_a_narrow_row() {
    let account = Account::SignedIn(SignedIn::new(name(&"W".repeat(31)), Balance::Known(512)));
    let mut notices = craft_artcraft_ui::AccountNotices::new();
    let mut fixture = Fixture::new(move |ui| {
        let _ = craft_artcraft_ui::AccountRow::new(APP, &account, &mut notices).show(ui);
    });
    fixture.room(vec2(260.0, 500.0)).settle();
    let texts = fixture.texts();
    let shown: Vec<_> = texts.iter().filter(|painted| painted.text.contains("@WWW")).collect();
    assert_eq!(shown.len(), 2, "the name, and the line that says which account the website needs: {texts:?}");
    assert!(shown[0].elided, "{:?}", shown[0]);
    assert!(shown[1].text.contains("W… Credits"), "one ellipsis ends the name and no period follows: {:?}", shown[1]);
    for painted in shown {
        assert!(painted.rect.right() <= 260.0 && painted.clip.contains_rect(painted.rect), "{painted:?}");
    }
    assert!(has(&fixture, "512 credits") && has(&fixture, "Refresh"), "{}", names(&fixture));
}

/// A translation twice as long as the English at both interface scales: every control stays inside the panel and the
/// buttons still answer.
#[trial]
fn long_translations_stay_inside_a_narrow_panel() {
    for scale in [1.0, 2.0] {
        let account = signed_in(123_456_789);
        let mut notices = craft_artcraft_ui::AccountNotices::new();
        let mut fixture = Fixture::new(move |ui| {
            let rows = WordRows::new()
                .row(Word::keyed("artcraft.buy", "Buy Credits on Website"), "Zusätzliches Guthaben jetzt auf der Webseite kaufen")
                .row(Word::keyed("artcraft.refresh", "Refresh"), "Guthaben jetzt aktualisieren");
            with_env(
                ui,
                |overrides| overrides.words = Some(WordsOverride::Overlay(rows)),
                |ui| {
                    let _ = craft_artcraft_ui::AccountRow::new(APP, &account, &mut notices).show(ui);
                },
            );
        });
        let room = vec2(260.0, 500.0) * scale;
        fixture.scale(Scale::new(scale)).room(room).settle();
        let panel = Rect::from_min_size(fixture.shown().min, room);
        let refresh = find(&fixture, "Guthaben jetzt aktualisieren").rect;
        let buy = find(&fixture, "Zusätzliches Guthaben jetzt auf der Webseite kaufen").rect;
        assert!(refresh.right() <= panel.right() && buy.right() <= panel.right(), "{refresh:?} and {buy:?} in {panel:?}");
        assert!(above(refresh, buy) && !inside(buy, refresh), "the controls do not overlap");
        let cut = |text: &str| fixture.texts().iter().any(|painted| painted.elided && painted.text.starts_with(text));
        assert!(!cut("Guthaben") && !cut("123"), "a line too short for all of it wraps instead of cutting words");
    }
}
