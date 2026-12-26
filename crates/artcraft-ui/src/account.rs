//! What the account screens are given: whose account it is, its balance and where its sign-in is kept; and what they
//! report.

use craft_i18n::{CalendarDate, DateStyle, DateTime, isolate};
use craft_ui::contract::Props as _;
use craft_ui::display::Text;
use craft_ui::patterns::language_packs::shown;
use craft_ui::runtime::env::Env;
use craft_ui::style::Span;

use crate::words::ArtCraftWords;

/// How much room a name takes in a sentence at most, in halves of a small letter: a name is one word, so a longer one
/// would run past the edge of a narrow panel.
const MAX_NAME: usize = 64;

/// The room `letter` takes in a name, in halves of a small letter.
const fn room(letter: char) -> usize {
    match letter {
        'W' | 'M' | 'w' | 'm' | '@' | '%' | '\u{1100}'.. => 4,
        'A'..='Z' | '\u{80}'.. => 3,
        _ => 2,
    }
}

/// An account's name ("@mira"), made from the name the server sent, without control, bidi and other format characters.
/// [`IdentityDialog`](crate::IdentityDialog) shows it whole; the other screens cut a name longer than its line with an
/// ellipsis.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AccountName(String);

impl AccountName {
    /// The name `user`, with or without its "@"; `None` when nothing of it can be shown.
    pub fn new(user: &str) -> Option<AccountName> {
        let clean = shown(user, usize::MAX);
        let name = clean.trim().trim_start_matches('@').trim_start();
        (!name.is_empty()).then(|| AccountName(format!("@{name}")))
    }

    /// The whole name with its "@".
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name with its "@" for a sentence, cut when it is too long for a line of a narrow panel.
    pub(crate) fn short(&self) -> String {
        short(&self.0)
    }
}

/// `name`, cut with an ellipsis when it is too long for a line of a narrow panel.
pub(crate) fn short(name: &str) -> String {
    let mut taken = 0;
    let fits = name.chars().take_while(|letter| {
        taken += room(*letter);
        taken <= MAX_NAME
    });
    shown(name, fits.count())
}

/// `sentence` without the period after a name that was cut: "…." reads as four dots.
pub(crate) fn one_ending(sentence: &str) -> String {
    sentence.replace("….", "…")
}

/// `text`, which is or holds an account's name, as a screen of `env` draws it. Where paragraphs run right to left it
/// keeps the direction of its own first letter: the "@" stays in front of the name, and a sentence that is not
/// translated keeps its period at its end.
pub(crate) fn in_own_direction(env: &Env, text: String) -> String {
    if env.text_direction.is_rtl() { isolate(&text) } else { text }
}

/// `text` drawn as [`in_own_direction`] gives it. Its accessible name is `text` as it is given.
pub(crate) fn text_in_own_direction(env: &Env, text: String) -> Text {
    Text::styled(vec![Span::new(in_own_direction(env, text.clone()))]).label(text)
}

/// The last balance read, and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LastBalance {
    /// The credits the account had.
    pub credits: u64,
    /// When they were read, on the person's clock.
    pub at: DateTime,
    /// Today's date on the person's clock: a reading of another day is shown with its date.
    pub today: CalendarDate,
}

impl LastBalance {
    /// `credits`, read at `at` on the person's clock, shown on the day `today`.
    pub const fn new(credits: u64, at: DateTime, today: CalendarDate) -> Self {
        LastBalance { credits, at, today }
    }
}

/// What is known of the account's credits. The screens never show 0 for a balance that is not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Balance {
    /// No reading has been made yet and one is on its way.
    Loading,
    /// The credits of the last reading.
    Known(u64),
    /// The last reading failed. Holds the reading before it, when there is one.
    Unknown(Option<LastBalance>),
}

/// The account the app is signed in to.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SignedIn {
    /// Whose account it is.
    pub name: AccountName,
    /// Its credits.
    pub balance: Balance,
    /// A reading of the balance is running. Set it from the pass after [`AccountAction::Refresh`] until the reading
    /// ends, so that its end is announced. Without it the balance known half a second after the press is announced.
    pub refreshing: bool,
    /// The sign-in was made in another Craft app and this app has just found it: the screens say so until the person
    /// dismisses the line.
    pub from_other_app: bool,
}

impl SignedIn {
    /// Signed in as `name` with `balance`.
    pub const fn new(name: AccountName, balance: Balance) -> Self {
        SignedIn { name, balance, refreshing: false, from_other_app: false }
    }

    /// Whether the app is reading the balance, for the first time or again.
    pub(crate) fn reading(&self) -> bool {
        self.refreshing || self.balance == Balance::Loading
    }

    /// Sets whether a reading of the balance is running.
    #[must_use]
    pub const fn refreshing(mut self, on: bool) -> Self {
        self.refreshing = on;
        self
    }

    /// Sets whether another Craft app made the sign-in.
    #[must_use]
    pub const fn from_other_app(mut self, on: bool) -> Self {
        self.from_other_app = on;
        self
    }
}

/// Why nobody is signed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignedOut {
    /// Nobody signed in, or the person signed out in this app: the screens show no notice.
    #[default]
    ByChoice,
    /// The sign-in stopped working, or another Craft app signed out.
    Ended,
    /// ArtCraft did not accept the saved sign-in.
    NotAccepted,
}

/// The account, as the screens are given it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Account {
    /// Nobody is signed in.
    SignedOut(SignedOut),
    /// Somebody is signed in.
    SignedIn(SignedIn),
    /// Somebody is signed in, and the computer's password storage did not let the app read the sign-in.
    Locked(AccountName),
}

impl Account {
    /// Whose sign-in this computer holds, readable or not.
    pub(crate) const fn name(&self) -> Option<&AccountName> {
        match self {
            Account::SignedIn(SignedIn { name, .. }) | Account::Locked(name) => Some(name),
            Account::SignedOut(_) => None,
        }
    }

    /// The signed-in account, when its sign-in can be read.
    pub(crate) const fn signed_in(&self) -> Option<&SignedIn> {
        match self {
            Account::SignedIn(signed_in) => Some(signed_in),
            _ => None,
        }
    }
}

/// Which copies of the Craft apps use one sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Installation {
    /// Every Craft app on this computer.
    Shared,
    /// This copy of the app only.
    ThisCopy,
    /// The apps in the same portable folder.
    PortableFolder,
    /// The web build, which has no sign-in.
    Web,
}

/// A page of ArtCraft's website. The app has the address of each and opens it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WebPage {
    /// Where credits are bought.
    BuyCredits,
    /// The website itself.
    Website,
    /// Help with the account.
    Help,
    /// Where an account is made.
    CreateAccount,
    /// What credits are and what they cost.
    AboutCredits,
    /// Where the desktop app is downloaded.
    DesktopApp,
}

/// What the person asked for on the account page or row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AccountAction {
    /// Sign in: open a [`SignInDialog`](crate::SignInDialog).
    SignIn,
    /// Sign out: open a [`SignOutDialog`](crate::SignOutDialog).
    SignOut,
    /// Sign in to another account: open a [`SignInDialog`](crate::SignInDialog) that
    /// [replaces](crate::SignInDialog::replaces) this one.
    UseAnother,
    /// Read the balance.
    Refresh,
    /// Read the sign-in from the password storage again. When it still cannot be read, call
    /// [`AccountNotices::still_locked`](crate::AccountNotices::still_locked).
    TryAgain,
    /// Open this page in the browser.
    Open(WebPage),
    /// Show the app's AI Integrations page.
    AiIntegrations,
}

/// `credits` with their unit, in the number format of `env`: "1,512 credits", "1 credit".
pub(crate) fn credits_text(env: &Env, words: &ArtCraftWords, credits: u64) -> String {
    words.credits.text(credits, &env.format().integer(credits))
}

/// The last known balance `last` as a line that says when it was read: "512 credits, last checked 10:42".
pub(crate) fn last_checked_text(env: &Env, words: &ArtCraftWords, last: LastBalance) -> String {
    let style = if last.at.date == last.today { DateStyle::TIME } else { DateStyle::DATE_TIME };
    let time = env.dates().format(last.at, style);
    words.credits_last.fill(&[("credits", &credits_text(env, words, last.credits)), ("time", &time)])
}

/// The last known balance `last` as a sentence, with its date when it was read on another day.
pub(crate) fn last_balance_text(env: &Env, words: &ArtCraftWords, last: LastBalance) -> String {
    let credits = credits_text(env, words, last.credits);
    let time = env.dates().format(last.at, DateStyle::TIME);
    if last.at.date == last.today {
        return words.balance_unknown_last.fill(&[("credits", &credits), ("time", &time)]);
    }
    let date = env.dates().format(last.at, DateStyle::DATE);
    words.balance_unknown_dated.fill(&[("credits", &credits), ("date", &date), ("time", &time)])
}
