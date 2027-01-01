//! What every app shows of Language packs (the spelling and hyphenation data the font store installs): text from the
//! pack index made safe to show, a pack's size, the person's consent to downloading, and [`MissingPackBar`], the
//! bar that offers the pack for a language a document needs.
//!
//! The app keeps its policy: which languages a document asks for, what a language is called, where the bar sits,
//! what its message says, and the font store itself. This module only decides and draws what is the same in every
//! app.
//!
//! **Consent.** Turning on the font store's downloading is the person's decision. Their own click on a button that
//! installs or fetches the list is that consent ([`consent`]); a click an automation client injected never is, and
//! once downloading is on an agent may install.
//!
//! The bar and the consent together, as an app's frame shows them (`store`, `start_install`, `start_fetch` and
//! `hide_for` are the app's own):
//!
//! ```ignore
//! let bar = MissingPackBar::new(message, offer).state(state).error(error);
//! let response = bar.show(ui);
//! if response.dismissed {
//!     hide_for(document, language);
//! }
//! if response.clicked {
//!     // The click's own pass says whether it was the person's: only theirs may turn downloading on.
//!     let decided = consent(store.downloads_on(), response.injected, || store.enable_downloads());
//!     if decided.is_on() {
//!         if offer == BarOffer::Get {
//!             start_fetch(language);
//!         } else {
//!             start_install(pack);
//!         }
//!     } else if let Some(why) = decided.message(&Env::of(ui).words::<LanguagePackWords>()) {
//!         show_error(why);
//!     }
//! }
//! ```

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::{Politeness, Props as _, Show as _, ShowContainer as _};
use crate::display::{Progress, Text};
use crate::layout_components::Stack;
use crate::notices::{Notice, NoticeAction};
use crate::runtime::env::Env;
use crate::runtime::windows::WindowHost;
use craft_i18n::FileSize;
use craft_theme::variant::Tone;
use egui::Ui;

craft_ui::words! {
    /// The words of Language packs. `{size}` is a pack's size ("1.9 MB"), `{error}` a failure as [`shown_error`]
    /// gives it.
    pub struct LanguagePackWords {
        /// The bar's action when the list has the pack.
        install: template "languagePacks.installSize" = "Install ({size})";
        /// The bar's action before the list is known: it fetches the list, then installs the pack.
        get: "languagePacks.get" = "Get Language Pack";
        /// Under the bar while a pack installs. `{percent}` is "40%".
        installing: template "languagePacks.installing" = "Installing… {percent}";
        /// Under the bar while the list is fetched.
        fetching: "languagePacks.fetching" = "Getting the list of languages…";
        /// An injected click asked to turn on downloading.
        refused: "languagePacks.refused" = "Only you can turn on downloading: click the button yourself. Agents can install once it is on.";
        enable_failed: template "languagePacks.enableFailed" = "Couldn't turn on downloading: {error}";
        install_failed: template "languagePacks.installFailed" = "Couldn't install: {error}";
        list_failed: template "languagePacks.listFailed" = "Couldn't get the list of languages: {error}";
    }
}

/// Most characters of a failure [`shown_error`] keeps: the font store's errors can quote the index's address or a
/// server's answer.
pub const MAX_ERROR: usize = 500;

/// Text from the pack index (a name, a licence's title) as shown: without control, bidi and other format characters,
/// since the index isn't ours to trust, and at most `max` characters, the last of a cut one an ellipsis.
pub fn shown(text: &str, max: usize) -> String {
    shown_keeping(text, max, false)
}

/// [`shown`] keeping line breaks and tabs, at any length: a licence's text.
pub fn shown_lines(text: &str) -> String {
    shown_keeping(text, usize::MAX, true)
}

/// A failure from the app's engine or the font store as shown: [`shown`], at most [`MAX_ERROR`] characters.
pub fn shown_error(error: &str) -> String {
    shown(error, MAX_ERROR)
}

fn shown_keeping(text: &str, max: usize, lines: bool) -> String {
    // Every format character (Unicode category Cf: bidi controls, joiners, the Arabic number signs, the hieroglyph and
    // shorthand format controls, tag characters an index could hide words in), and the line and paragraph separators
    // (U+2028/9), which break lines even where `lines` is off.
    let hidden = |c: char| {
        (c.is_control() && !(lines && matches!(c, '\n' | '\t')))
            || matches!(
                c,
                '\u{00AD}'
                    | '\u{0600}'..='\u{0605}'
                    | '\u{061C}'
                    | '\u{06DD}'
                    | '\u{070F}'
                    | '\u{0890}'..='\u{0891}'
                    | '\u{08E2}'
                    | '\u{180E}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202E}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{FEFF}'
                    | '\u{FFF9}'..='\u{FFFB}'
                    | '\u{110BD}'
                    | '\u{110CD}'
                    | '\u{13430}'..='\u{1343F}'
                    | '\u{1BCA0}'..='\u{1BCA3}'
                    | '\u{1D173}'..='\u{1D17A}'
                    | '\u{E0000}'..='\u{E007F}'
            )
    };
    let clean: String = text.chars().filter(|c| !hidden(*c)).collect();
    if max == 0 {
        return String::new();
    }
    if clean.chars().count() <= max {
        return clean;
    }
    let mut cut: String = clean.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// A pack's size as people read it, in steps of 1000 with one decimal (`1.9 MB`, `640 KB`), in the language and
/// digits of `ui`'s scope: the size the download page and the index give.
pub fn size_text(ui: &Ui, bytes: u64) -> String {
    Env::of(ui).units().file_size_as(bytes, FileSize::DECIMAL.decimals(1))
}

/// Whether the running pass carries injected input (an automation client's), by the framework's own signal. A
/// click read in that pass is not the person's: ask this in the pass the click came in.
pub fn injected(ctx: &egui::Context) -> bool {
    WindowHost::of(ctx).injected_pass()
}

/// What [`consent`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Consent {
    /// Downloading is on: go ahead.
    On,
    /// An injected click asked to turn it on; it stays off.
    Refused,
    /// The person's click asked, and the font store couldn't turn it on: its error, unshown.
    Failed(String),
}

impl Consent {
    /// Downloading is on.
    pub fn is_on(&self) -> bool {
        matches!(self, Consent::On)
    }

    /// What to tell the person when downloading stays off, in `words`.
    pub fn message(&self, words: &LanguagePackWords) -> Option<String> {
        match self {
            Consent::On => None,
            Consent::Refused => Some(words.refused.as_str().to_string()),
            Consent::Failed(error) => Some(words.enable_failed.fill(&[("error", &shown_error(error))])),
        }
    }
}

/// The decision for a click on a button that installs a pack or fetches the list: on when downloading is on;
/// otherwise the person's own click (`injected` false) turns it on with `enable`, and an injected click never does
/// (`enable` isn't called).
pub fn consent(downloads_on: bool, injected: bool, enable: impl FnOnce() -> Result<(), String>) -> Consent {
    if downloads_on {
        return Consent::On;
    }
    if injected {
        return Consent::Refused;
    }
    match enable() {
        Ok(()) => Consent::On,
        Err(error) => Consent::Failed(error),
    }
}

/// What [`MissingPackBar`] offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BarOffer {
    /// The list has the pack: Install, with its size in bytes. [`BarOffer::install`] makes one.
    #[non_exhaustive]
    Install {
        /// The pack's download size in bytes.
        size: u64,
    },
    /// No list yet: Get Language Pack, which the app answers by fetching the list and then installing the pack.
    Get,
}

impl BarOffer {
    /// The offer to install a listed pack of `size` bytes.
    pub const fn install(size: u64) -> Self {
        BarOffer::Install { size }
    }
}

/// What the work behind [`MissingPackBar`] is doing; while it runs, the bar has no action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum BarState {
    /// Nothing running: the bar offers its action.
    #[default]
    Idle,
    /// The list is being fetched.
    Fetching,
    /// The pack is installing: bytes done of the total. [`BarState::installing`] makes one.
    #[non_exhaustive]
    Installing {
        /// Bytes done.
        done: u64,
        /// Bytes in all.
        total: u64,
    },
}

impl BarState {
    /// The pack is installing, `done` bytes of `total`.
    pub const fn installing(done: u64, total: u64) -> Self {
        BarState::Installing { done, total }
    }
}

/// What a [`MissingPackBar`] reported this pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct BarResponse {
    /// Its action was clicked: install the pack, or (for [`BarOffer::Get`]) fetch the list for it.
    pub clicked: bool,
    /// The click came in an injected pass ([`injected`]): pass it to [`consent`].
    pub injected: bool,
    /// Its close button was clicked: the app hides it for that language in that document.
    pub dismissed: bool,
}

/// The bar that offers the Language pack a document needs: an info notice (a bad one while `error` is set) with the
/// app's `message`, Install (and the size) or Get Language Pack, a close button, and, while the work runs, its
/// progress. It is a polite live region, so its message is announced wherever focus is.
#[must_use = "show the bar with `show`"]
#[derive(crate::contract::Pattern)]
pub struct MissingPackBar {
    message: String,
    offer: BarOffer,
    state: BarState,
    error: Option<String>,
}

impl MissingPackBar {
    /// A bar saying `message` (the app's: "Konkani spelling and hyphenation need a Language pack.") and offering
    /// `offer`.
    pub fn new(message: impl Into<String>, offer: BarOffer) -> Self {
        MissingPackBar { message: message.into(), offer, state: BarState::Idle, error: None }
    }

    /// What the work behind it is doing.
    pub fn state(mut self, state: BarState) -> Self {
        self.state = state;
        self
    }

    /// The last failure, shown under the message (already in words, from [`shown_error`]).
    pub fn error(mut self, error: Option<String>) -> Self {
        self.error = error;
        self
    }

    /// Draws the bar in `ui` and reports what was clicked.
    pub fn show(self, ui: &mut Ui) -> BarResponse {
        let words = Env::of(ui).words::<LanguagePackWords>();
        let action = match (self.state, self.offer) {
            (BarState::Idle, BarOffer::Install { size }) => Some(words.install.fill(&[("size", &size_text(ui, size))])),
            (BarState::Idle, BarOffer::Get) => Some(words.get.as_str().to_string()),
            _ => None,
        };
        let injected = injected(ui.ctx());
        let mut response = BarResponse::default();
        // The body can run twice in a pass (measuring, then drawing): the notice is built in it each time.
        Stack::new().show(ui, |ui, _| {
            let tone = if self.error.is_some() { Tone::Bad } else { Tone::Info };
            let mut notice = Notice::new(tone, self.message.clone()).dismiss().announce(Politeness::Polite);
            if let Some(label) = &action {
                notice = notice.action(NoticeAction::new(label.clone()));
            }
            if let Some(error) = &self.error {
                notice = notice.lines([error.clone()]);
            }
            let out = notice.show(ui);
            response.clicked |= out.action == Some(0);
            response.dismissed |= out.dismissed;
            match self.state {
                BarState::Installing { done, total } => {
                    let total = total.max(1);
                    let fraction = done.min(total) as f64 / total as f64;
                    let whole = u128::from(done.min(total)) * 100 / u128::from(total);
                    let percent = Env::of(ui).units().percent(whole as f64);
                    let installing = words.installing.fill(&[("percent", &percent)]);
                    Progress::new(fraction as f32).label(installing.clone()).show(ui);
                    Text::new(installing).show(ui);
                }
                BarState::Fetching => {
                    Text::new(words.fetching.clone()).show(ui);
                }
                BarState::Idle => {}
            }
        });
        response.injected = injected && response.clicked;
        response
    }
}
