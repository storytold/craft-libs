//! Stories of the account screens. The names, codes and balances are made up.

use std::time::Duration;

use craft_i18n::{CalendarDate, DateTime};
use craft_ui::dialog::stories::hosted;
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

fn last_known() -> Balance {
    let last = CalendarDate::new(2026, 12, 14).map(|date| LastBalance::new(512, DateTime { date, hour: 10, minute: 42, second: 0 }, date));
    Balance::Unknown(last)
}

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, mira(Balance::Known(512)).map(Account::SignedIn), Installation::Shared)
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

#[story(IdentityDialog, covers = [], drive = Drive::Never)]
fn is_this_you(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(name) = AccountName::new("mira") else { return StoryOutput::default() };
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
