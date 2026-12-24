//! Stories of the account screens. The names, codes and balances are made up.

use std::time::Duration;

use craft_i18n::{CalendarDate, DateTime};
use craft_ui::dialog::stories::hosted;
use craft_ui::runtime::env::{Word, WordRows, WordsOverride, with_env};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use crate::{
    Account, AccountName, AccountNotices, AccountPage, AccountRow, Approval, Balance, IdentityDialog, Installation, LastBalance, SignInDialog,
    SignInProblem, SignInStage, SignOutDialog, SignedIn, SignedOut, UserCode, WaitTrouble,
};

const APP: &str = "Sample App";

fn page(ui: &mut Ui, data: &mut StoryData, account: Option<Account>, installation: Installation) -> StoryOutput {
    let Some(account) = account else { return StoryOutput::default() };
    let action = AccountPage::new(APP, &account, installation, data.note("notices", AccountNotices::new())).show(ui);
    StoryOutput { clicked: action.is_some(), ..StoryOutput::default() }
}

fn row(ui: &mut Ui, data: &mut StoryData, account: Option<Account>) -> StoryOutput {
    let Some(account) = account else { return StoryOutput::default() };
    let out = AccountRow::new(APP, &account, data.note("notices", AccountNotices::new())).show(ui);
    StoryOutput { clicked: out.action.is_some(), ..StoryOutput::default() }
}

fn mira(balance: Balance) -> Option<SignedIn> {
    AccountName::new("mira").map(|name| SignedIn::new(name, balance))
}

/// A name longer than a narrow panel, with no place to break.
fn long_name() -> Option<AccountName> {
    AccountName::new("mirabellawatercolorandinkstudio-of-the-northern-lakes")
}

/// Shows `body` with texts as long as a German translation. They are made up for these stories.
fn in_long_words<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let rows = LONG_WORDS.iter().fold(WordRows::new(), |rows, (key, english, long)| rows.row(Word::keyed(key, english), *long));
    with_env(ui, |overrides| overrides.words = Some(WordsOverride::Overlay(rows)), body)
}

const LONG_WORDS: &[(&str, &str, &str)] = &[
    ("artcraft.signedInAs", "Signed in as {name}", "Sie sind derzeit angemeldet als {name}"),
    ("artcraft.checkWebsite", "Check that the website is signed in as {name}.", "Prüfen Sie, ob Sie auf der Website als {name} angemeldet sind."),
    ("artcraft.refresh", "Refresh", "Guthaben jetzt aktualisieren"),
    ("artcraft.creditsUnknown", "Credits not available", "Guthaben ist zurzeit nicht verfügbar"),
    ("artcraft.buy", "Buy Credits on Website", "Zusätzliches Guthaben auf der Website kaufen"),
    ("artcraft.signOutOpen", "Sign Out...", "Vom Konto abmelden..."),
    ("artcraft.website", "Open ArtCraft Website", "Website von ArtCraft im Browser öffnen"),
    ("artcraft.help", "Get Help", "Hilfe und Unterstützung"),
    ("artcraft.useAnother", "Use Another Account...", "Ein anderes Benutzerkonto verwenden..."),
    (
        "artcraft.approve",
        "Approve the sign-in in your browser. Check that the page shows this code:",
        "Bestätigen Sie die Anmeldung in Ihrem Browser. Prüfen Sie, ob auf der Seite dieser Code angezeigt wird:",
    ),
    ("artcraft.waiting", "Waiting for your approval...", "Es wird auf Ihre Bestätigung im Browser gewartet..."),
    ("artcraft.openAgain", "Open Page Again", "Anmeldeseite noch einmal öffnen"),
    ("artcraft.signInTitle", "Sign In to ArtCraft", "Mit Ihrem Konto bei ArtCraft anmelden"),
];

fn last_known() -> Balance {
    let last = CalendarDate::new(2026, 12, 14).map(|date| LastBalance::new(512, DateTime { date, hour: 10, minute: 42, second: 0 }, date));
    Balance::Unknown(last)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, mira(Balance::Known(512)).map(Account::SignedIn), Installation::Shared)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_loading(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, mira(Balance::Loading).map(Account::SignedIn), Installation::Shared)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_balance_unknown(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, mira(last_known()).map(Account::SignedIn), Installation::Shared)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_from_other_app(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, mira(Balance::Known(512)).map(|account| Account::SignedIn(account.from_other_app(true))), Installation::Shared)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_long_name(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, long_name().map(|name| Account::SignedIn(SignedIn::new(name, Balance::Known(1_234_567)))), Installation::PortableFolder)
}

/// Every text about twice as long as the English, as a translation can be.
#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| page(ui, data, mira(last_known()).map(Account::SignedIn), Installation::Shared))
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_not_accepted(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, Some(Account::SignedOut(SignedOut::NotAccepted)), Installation::Shared)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_signed_out(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, Some(Account::SignedOut(SignedOut::ByChoice)), Installation::Shared)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_sign_in_ended(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, Some(Account::SignedOut(SignedOut::Ended)), Installation::ThisCopy)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_storage_locked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, AccountName::new("mira").map(Account::Locked), Installation::Shared)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_web(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, Some(Account::SignedOut(SignedOut::ByChoice)), Installation::Web)
}

#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, mira(Balance::Known(1)).map(|account| Account::SignedIn(account.from_other_app(true))))
}

#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row_balance_unknown(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, mira(last_known()).map(Account::SignedIn))
}

#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row_balance_known(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, mira(Balance::Known(512)).map(Account::SignedIn))
}

#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row_loading(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, mira(Balance::Loading).map(Account::SignedIn))
}

#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row_long_name(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, long_name().map(|name| Account::SignedIn(SignedIn::new(name, Balance::Known(1_234_567)))))
}

#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| row(ui, data, mira(Balance::Known(512)).map(|account| Account::SignedIn(account.from_other_app(true)))))
}

#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row_signed_out(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, Some(Account::SignedOut(SignedOut::Ended)))
}

#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row_storage_locked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, AccountName::new("mira").map(Account::Locked))
}

fn sign_in(stage: SignInStage) -> SignInDialog {
    SignInDialog::new(APP).stage(stage)
}

fn waiting(trouble: Option<WaitTrouble>) -> SignInStage {
    match UserCode::new("BCDF-GHJK") {
        Ok(code) => SignInStage::Waiting(Approval::new(code, Duration::from_secs(1182)).trouble(trouble)),
        Err(_) => SignInStage::Opening,
    }
}

#[story(SignInDialog, covers = [], drive = Drive::Never)]
fn sign_in_waiting(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || sign_in(waiting(None)).page_name("ArtCraft Desktop"))
}

#[story(SignInDialog, covers = [], drive = Drive::Never)]
fn sign_in_browser_did_not_open(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || sign_in(waiting(Some(WaitTrouble::BrowserDidNotOpen))).replaces(Installation::Shared))
}

#[story(SignInDialog, covers = [], drive = Drive::Never)]
fn sign_in_without_password_storage(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || sign_in(SignInStage::Stopped(SignInProblem::NoSecureStorage)))
}

#[story(SignInDialog, covers = [], drive = Drive::Never)]
fn sign_in_opening(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || sign_in(SignInStage::Opening))
}

#[story(SignInDialog, covers = [], drive = Drive::Never)]
fn sign_in_interrupted(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || sign_in(waiting(Some(WaitTrouble::Interrupted))))
}

#[story(SignInDialog, covers = [], drive = Drive::Never)]
fn sign_in_declined(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || sign_in(SignInStage::Stopped(SignInProblem::Declined)))
}

#[story(SignInDialog, covers = [], drive = Drive::Never)]
fn sign_in_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| hosted(ui, data, (), || sign_in(waiting(None))))
}

#[story(IdentityDialog, covers = [], drive = Drive::Never)]
fn is_this_you(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(name) = AccountName::new("mira") else { return StoryOutput::default() };
    hosted(ui, data, (), || IdentityDialog::new(name))
}

#[story(IdentityDialog, covers = [], drive = Drive::Never)]
fn is_this_you_long_name(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(name) = long_name() else { return StoryOutput::default() };
    hosted(ui, data, (), || IdentityDialog::new(name))
}

#[story(SignOutDialog, covers = [], drive = Drive::Never)]
fn sign_out(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || SignOutDialog::new(APP, Installation::Shared).picture_running(true))
}

#[story(SignOutDialog, covers = [], drive = Drive::Never)]
fn sign_out_unreachable(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || {
        let mut dialog = SignOutDialog::new(APP, Installation::Shared);
        dialog.unreachable();
        dialog
    })
}

#[story(SignOutDialog, covers = [], drive = Drive::Never)]
fn sign_out_working(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || SignOutDialog::new(APP, Installation::Shared).at_work())
}

#[story(SignOutDialog, covers = [], drive = Drive::Never)]
fn sign_out_remove_warning(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || SignOutDialog::new(APP, Installation::Shared).at_remove_warning())
}

#[story(SignOutDialog, covers = [], drive = Drive::Never)]
fn sign_out_not_removed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || {
        let mut dialog = SignOutDialog::new(APP, Installation::Shared);
        dialog.not_removed();
        dialog
    })
}
