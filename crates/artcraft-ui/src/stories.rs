//! Stories of the account screens. The names, codes and balances are made up.

use std::time::Duration;

use craft_i18n::{CalendarDate, DateTime};
use craft_ui::dialog::stories::hosted;
use craft_ui::runtime::env::{WordRows, WordSet as _, WordsOverride, with_env};
use craft_ui::runtime::words::CommonWords;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use crate::{
    Account, AccountName, AccountNotices, AccountPage, AccountRow, Approval, ArtCraftWords, Balance, IdentityDialog, Installation, LastBalance,
    SignInDialog, SignInProblem, SignInStage, SignOutDialog, SignedIn, SignedOut, UserCode, WaitTrouble,
};

pub(crate) const APP: &str = "Sample App";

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

pub(crate) fn mira(balance: Balance) -> Option<SignedIn> {
    AccountName::new("mira").map(|name| SignedIn::new(name, balance))
}

/// A name longer than a narrow panel, with no place to break.
pub(crate) fn long_name() -> Option<AccountName> {
    AccountName::new("mirabellawatercolorandinkstudio-of-the-northern-lakes")
}

/// A name of wide letters.
fn wide_name() -> Option<AccountName> {
    AccountName::new(&"W".repeat(31))
}

/// Shows `body` in German, which runs longer than English. The texts are written for these stories.
pub(crate) fn in_long_words<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let words = || ArtCraftWords::WORDS.iter().chain(CommonWords::WORDS);
    let rows = LONG_WORDS.iter().filter_map(|(id, long)| Some((*words().find(|word| word.id == *id)?, *long)));
    let rows = rows.fold(WordRows::new(), |rows, (word, long)| rows.row(word, long));
    with_env(ui, |overrides| overrides.words = Some(WordsOverride::Overlay(rows)), body)
}

/// The German text of each word the stories in German show, by the word's id.
const LONG_WORDS: &[(&str, &str)] = &[
    ("common.cancel", "Abbrechen"),
    ("common.close", "Schließen"),
    ("artcraft.credits", "{n} Credits"),
    ("artcraft.creditsLoading", "Ihr Guthaben wird geprüft..."),
    ("artcraft.creditsUnknown", "Guthaben nicht verfügbar"),
    ("artcraft.refresh", "Aktualisieren"),
    ("artcraft.refreshTip", "Es kann einige Minuten dauern, bis neue Credits erscheinen."),
    ("artcraft.buy", "Credits auf der Website kaufen"),
    ("artcraft.buyTip", "{app} verwendet {name}. Credits, die Sie in einem anderen Konto kaufen, erscheinen hier nicht."),
    (
        "artcraft.checkWebsite",
        "Prüfen Sie vor dem Kauf, ob Sie auf der Website als {name} angemeldet sind. Die Credits erhält das dort angemeldete Konto.",
    ),
    ("artcraft.signedInAs", "Angemeldet als {name}"),
    ("artcraft.signOutOpen", "Abmelden..."),
    ("artcraft.website", "ArtCraft-Website öffnen"),
    ("artcraft.onWebsite", "Tarife, Zahlungen und Kontoeinstellungen finden Sie auf der Website."),
    ("artcraft.help", "Hilfe erhalten"),
    ("artcraft.createAccount", "Konto erstellen"),
    ("artcraft.opensBrowser", "Öffnet eine Seite in Ihrem Browser."),
    ("artcraft.invite", "Melden Sie sich an, um Ihr ArtCraft-Konto und Ihr Guthaben zu verwenden."),
    ("artcraft.signIn", "Mit dem Browser anmelden"),
    ("artcraft.pageNote", "Änderungen auf dieser Seite gelten sofort. Mit Abbrechen werden sie nicht zurückgenommen."),
    ("artcraft.agentsBefore", "Damit KI-Agenten dieses Fenster verwenden können, siehe "),
    ("artcraft.agentsLink", "KI-Integrationen"),
    ("artcraft.shared", "Diese Anmeldung gilt für alle Craft-Apps auf diesem Computer."),
    ("artcraft.signedOut", "Sie wurden bei ArtCraft abgemeldet."),
    ("artcraft.balanceUnknown", "Ihr Guthaben ist im Moment nicht verfügbar."),
    ("artcraft.balanceUnknownLast", "Ihr Guthaben ist im Moment nicht verfügbar. Der letzte bekannte Stand war {credits} um {time}."),
    ("artcraft.otherApp", "Sie haben sich in einer anderen Craft-App angemeldet."),
    ("artcraft.useAnother", "Anderes Konto verwenden..."),
    ("artcraft.tryAgain", "Erneut versuchen"),
    ("artcraft.signInTitle", "Bei ArtCraft anmelden"),
    ("artcraft.approve", "Bestätigen Sie die Anmeldung in Ihrem Browser."),
    ("artcraft.checkCode", "Prüfen Sie, ob auf der Seite dieser Code steht:"),
    ("artcraft.waiting", "Warten auf Ihre Bestätigung..."),
    ("artcraft.timeLeft", "noch {time}"),
    ("artcraft.openAgain", "Seite erneut öffnen"),
    ("artcraft.identityTitle", "Sind Sie das?"),
    ("artcraft.browserSignedIn", "Der Browser hat sich angemeldet als"),
    ("artcraft.approvedAs", "Der Browser hat sich als {name} angemeldet."),
    ("artcraft.notYou", "Wenn Sie dieses Konto nicht kennen, wählen Sie Nicht ich. Es wurde noch nichts gespeichert."),
    ("artcraft.notMe", "Nicht ich"),
    ("artcraft.continue", "Fortfahren"),
    ("artcraft.signOutTitle", "Bei ArtCraft abmelden?"),
    ("artcraft.signOutUnreachable", "ArtCraft war nicht erreichbar. Versuchen Sie es erneut, wenn Sie online sind, um sich vollständig abzumelden."),
    ("artcraft.removeHere", "Von diesem Computer entfernen"),
    ("artcraft.generateInvite", "Erstellen Sie ein Bild aus einer Beschreibung."),
    ("artcraft.generateInviteMore", "Sie benötigen ein ArtCraft-Konto. Jedes Bild kostet Credits, und Sie sehen den Preis vorher."),
    ("artcraft.aboutCredits", "Informationen zu Credits"),
    ("artcraft.placedAsImages", "Bilder werden als Bilder platziert. Mit dem Bildnachzeichner wandeln Sie sie in Pfade um."),
    ("artcraft.checkWebsiteShort", "Prüfen Sie, ob Sie auf der Website als {name} angemeldet sind."),
    ("artcraft.describe", "Beschreiben Sie das gewünschte Bild"),
    ("artcraft.model", "Bildmodell"),
    ("artcraft.shape", "Seitenverhältnis"),
    ("artcraft.size", "Auflösung"),
    ("artcraft.square", "Quadratisch"),
    ("artcraft.generate", "Bild erstellen"),
    ("artcraft.generateFor", "Bild für {credits} erstellen"),
    ("artcraft.priceLeft", "{credits}. Danach haben Sie noch {left} Credits."),
    ("artcraft.priceChecking", "Der Preis wird geprüft..."),
    ("artcraft.priceUnavailable", "Der Preis ist im Moment nicht verfügbar, daher wurde nichts gesendet."),
    ("artcraft.needMore", "Sie benötigen noch {n} weitere Credits."),
    ("artcraft.notEnough", "Dieses Bild kostet {credits}, und Ihr Guthaben beträgt {balance}. Sie benötigen {more} weitere."),
    ("artcraft.smallerSize", "Eine kleinere Auflösung kostet möglicherweise weniger."),
    ("artcraft.oneAtATime", "Ein Bild wird gerade erstellt. Sie können ein weiteres beginnen, sobald es fertig ist."),
    ("artcraft.making", "Ihr Bild wird erstellt..."),
    ("artcraft.chargedAtStart", "Beim Start wurden {n} Credits abgebucht."),
    ("artcraft.inBackground", "Im Hintergrund fortsetzen"),
    ("artcraft.stopWaiting", "Nicht länger warten"),
    ("artcraft.place", "Platzieren"),
    ("artcraft.failedOther", "Dieses Bild konnte nicht erstellt werden."),
    ("artcraft.failedOtherMore", "Versuchen Sie es erneut, oder wählen Sie ein anderes Modell."),
    ("artcraft.wasCharged", "Für dieses Bild wurden beim Start {credits} abgebucht. Rückerstattungen bearbeitet das ArtCraft-Team."),
    ("artcraft.recent", "Zuletzt erstellte Bilder"),
    ("artcraft.openFolder", "Ordner öffnen"),
    ("artcraft.openLibrary", "Bibliothek auf der Website öffnen"),
    ("artcraft.stateReady", "Fertig"),
    ("artcraft.stateNotDownloaded", "Konnte nicht heruntergeladen werden"),
    ("artcraft.sendTitle", "An ArtCraft senden?"),
    ("artcraft.sendWhat", "{app} sendet Ihre Beschreibung an ArtCraft. ArtCraft gibt sie an das Unternehmen weiter, das das Modell betreibt."),
    ("artcraft.sendKeeps", "ArtCraft speichert Ihre Beschreibung und das fertige Bild in Ihrem Konto."),
    ("artcraft.sendFor", "Für {credits} senden"),
    ("artcraft.sendTerm", "Wie lange diese Erlaubnis gilt"),
    ("artcraft.termThisTime", "Nur dieses Mal"),
];

pub(crate) fn last_known() -> Balance {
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

#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_wide_name(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, wide_name().map(|name| Account::SignedIn(SignedIn::new(name, Balance::Known(512)))), Installation::Shared)
}

/// A balance that is known, read once more.
#[story(AccountPage, covers = [], drive = Drive::Never)]
fn account_page_refreshing(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    page(ui, data, mira(Balance::Known(512)).map(|account| Account::SignedIn(account.refreshing(true))), Installation::Shared)
}

/// Every text in a language that runs longer than English.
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
fn account_row_wide_name(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, wide_name().map(|name| Account::SignedIn(SignedIn::new(name, Balance::Known(512)))))
}

/// A balance that was not known, read once more.
#[story(AccountRow, covers = [], drive = Drive::Never)]
fn account_row_refreshing(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data, mira(last_known()).map(|account| Account::SignedIn(account.refreshing(true))))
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
fn sign_in_waiting_without_code(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || sign_in(SignInStage::Waiting(Approval::without_code(Duration::from_secs(1182)))))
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
fn sign_out_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| {
        hosted(ui, data, (), || {
            let mut dialog = SignOutDialog::new(APP, Installation::Shared);
            dialog.unreachable();
            dialog
        })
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
