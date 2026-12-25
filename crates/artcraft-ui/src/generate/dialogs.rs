//! The questions around making a picture: sending the description, stopping the wait, a new try, and quitting.

use craft_behavior::EditPolicy;
use craft_ui::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{FocusRequest, Initial, is_focused};
use craft_ui::runtime::overlay::open_popups;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::TypeRole;
use craft_ui::text::DetailText;
use egui::{Rect, Ui};

use crate::account::{WebPage, credits_text};
use crate::look::body;
use crate::page::browser_link;
use crate::words::ArtCraftWords;
use crate::{ARMED_AFTER, by_person};

/// How long the permission to send lasts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Term {
    /// For this picture.
    #[default]
    ThisTime,
    /// For one hour.
    OneHour,
    /// For one day.
    OneDay,
    /// Until the person turns it off on the account page.
    UntilTurnedOff,
}

/// The answer to a [`SendDialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendRequest {
    /// Send nothing.
    Cancel,
    /// Send the description, and keep the permission for `term`.
    #[non_exhaustive]
    Send {
        /// How long the permission lasts.
        term: Term,
    },
}

/// The answer to a [`StopWaitingDialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopWaitingRequest {
    /// Go on waiting.
    Keep,
    /// Let the picture finish by itself.
    Stop,
}

/// What the person asked for in a [`NewTryDialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NewTryRequest {
    /// Allow no new try.
    Cancel,
    /// Open the website's help. The dialog stays open.
    Help,
    /// Allow a new try.
    Allow,
}

/// The answer to a [`QuitDialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum QuitRequest {
    /// Stay in the app.
    Cancel,
    /// Quit. Do not wait for the picture.
    Quit,
}

/// The button that stays with what is: it has the focus, and Enter anywhere else presses nothing.
fn stay(label: Label) -> FooterButton {
    FooterButton::new(label, DialogRole::Cancel).focus_without_enter().key("cancel")
}

/// The button that goes ahead. It takes no press until the dialog has stood for half a second, and stays open so that
/// the dialog can drop an injected one.
fn go(label: impl Into<Label>, key: &'static str) -> FooterButton {
    FooterButton::new(label, DialogRole::Alternative).stays_open(true).armed_after(ARMED_AFTER).key(key)
}

/// What a dialog's pass ended with.
struct Pressed {
    /// The index of the button.
    button: Option<usize>,
    /// The dialog is closed without an answer.
    closed: bool,
}

/// A dialog of `texts` with `buttons`. `key` names it for automation, which cannot confirm it.
fn ask(ui: &mut Ui, key: &'static str, title: Label, texts: &[Label], buttons: Vec<FooterButton>, open: &mut bool) -> Pressed {
    ask_with(ui, key, title, texts, |_| (), buttons, open)
}

/// [`ask`] with `more` under the texts.
fn ask_with(
    ui: &mut Ui,
    key: &'static str,
    title: Label,
    texts: &[Label],
    mut more: impl FnMut(&mut Ui),
    buttons: Vec<FooterButton>,
    open: &mut bool,
) -> Pressed {
    let shown = Dialog::prompt(title)
        .automation_key(key)
        .buttons(buttons)
        .initial_focus(Initial::Default)
        .opened(Bind::bound(open))
        .show(ui, |ui, _| {
            body(ui, |ui| {
                for text in texts {
                    Text::new(text.clone()).show(ui);
                }
                more(ui);
            });
        })
        .output;
    Pressed { button: shown.picked, closed: shown.closed.is_some() }
}

/// Send to ArtCraft?, opened in the app's [`DialogHost`](craft_ui::dialog::DialogHost) after
/// [`GenerateAction::Generate`](crate::GenerateAction::Generate) when the person has not allowed sending yet. It says who
/// gets the description, what is kept and what the picture costs, and asks how long the permission lasts.
///
/// - The dialog finishes with [`DialogResult::Ok`] of the answer; Cancel, Escape and the close button answer
///   [`SendRequest::Cancel`].
/// - The text has the focus. No button is the default, and Send takes no press until the dialog has stood for half a
///   second.
/// - An automation client's injected press sends nothing and does not change the permission, and automation cannot
///   confirm the dialog. Injected input closes the open list of permissions.
#[derive(craft_ui::contract::Pattern)]
#[pattern(dialog)]
pub struct SendDialog {
    app: String,
    credits: u64,
    term: Term,
    /// Which list of permissions shows. A new, closed one takes its place after automation changed the choice or did
    /// something while the list was open: the person's Enter would pick what automation pointed at.
    list: u32,
    /// The new list takes the focus, because the old one had it.
    refocus: bool,
    open: bool,
}

impl SendDialog {
    /// Asks in the app named `app` for a picture that costs `credits`.
    pub fn new(app: impl Into<String>, credits: u64) -> Self {
        SendDialog { app: app.into(), credits, term: Term::default(), list: 0, refocus: false, open: true }
    }

    /// Sets the permission that is chosen first, [`Term::ThisTime`] otherwise.
    #[must_use]
    pub const fn term(mut self, term: Term) -> Self {
        self.term = term;
        self
    }
}

impl StackDialog for SendDialog {
    type Result = SendRequest;

    fn id(&self) -> DialogId {
        dialog_id("artcraft-send")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<SendRequest>> {
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let what = words.send_what.fill(&[("app", &self.app)]);
        let send = words.send_for.fill(&[("credits", &credits_text(&env, &words, self.credits))]);
        let terms = [
            Entry::new(Term::ThisTime, words.term_this_time.clone()),
            Entry::new(Term::OneHour, words.term_hour.clone()),
            Entry::new(Term::OneDay, words.term_day.clone()),
            Entry::new(Term::UntilTurnedOff, words.term_always.clone()),
        ];
        let buttons = vec![FooterButton::new(env.words::<CommonWords>().cancel.clone(), DialogRole::Cancel).key("cancel"), go(send, "send")];
        let take_focus = std::mem::take(&mut self.refocus);
        let (term, list, next_list, refocus) = (&mut self.term, self.list, &mut self.list, &mut self.refocus);
        let shown = Dialog::prompt(words.send_title.clone())
            .automation_key("artcraftSend")
            .buttons(buttons)
            .initial_focus(Initial::Default)
            .opened(Bind::bound(&mut self.open))
            .show(ui, |ui, _| {
                body(ui, |ui| {
                    DetailText::new(what.clone(), words.send_keeps.clone()).wraps().default_stop().show(ui);
                    Text::new(words.send_keeps.clone()).show(ui);
                    Stack::new().fill_width().gap(Gap::Tight).id_salt("term").show(ui, |ui, _| {
                        Text::new(words.send_term.clone()).show(ui);
                        let mut chosen = *term;
                        // Looking through the list chooses nothing, and neither does scrolling over it.
                        let value = Bind::bound(&mut chosen).policy(EditPolicy::OnCommit);
                        let mut select = Select::new(words.send_term.clone(), value, &terms).no_wheel_picking().sizing(Sizing::FillWidth);
                        select = select.id_salt(list);
                        if take_focus {
                            select = select.request_focus(FocusRequest::Take);
                        }
                        let out = select.show(ui);
                        // Another popup can stay open under the dialog, such as the one of a collapsed dock.
                        let own = |from: Rect| from.center().distance(out.response.rect.center()) < 1.0;
                        let opened = open_popups(&ctx).iter().any(|(_, from, _)| own(*from));
                        if by_person(&ctx) {
                            *term = chosen;
                        } else if out.value().is_some() || opened {
                            *next_list = list.wrapping_add(1);
                            *refocus = opened || is_focused(&ctx, out.response.id);
                        }
                    });
                });
            })
            .output;
        if shown.closed.is_some() {
            return Some(DialogResult::Ok(SendRequest::Cancel));
        }
        (shown.picked == Some(1) && by_person(&ctx)).then_some(DialogResult::Ok(SendRequest::Send { term: self.term }))
    }
}

/// Stop waiting?, opened after [`GenerateAction::StopWaiting`](crate::GenerateAction::StopWaiting).
///
/// - The dialog finishes with [`DialogResult::Ok`] of the answer; Keep Waiting, Escape and the close button answer
///   [`StopWaitingRequest::Keep`].
/// - Keep Waiting has the focus. Stop Waiting takes no press until the dialog has stood for half a second, nor one an
///   automation client injected.
#[derive(craft_ui::contract::Pattern)]
#[pattern(dialog)]
pub struct StopWaitingDialog {
    open: bool,
}

impl StopWaitingDialog {
    /// Asks whether to stop waiting.
    pub const fn new() -> Self {
        StopWaitingDialog { open: true }
    }
}

impl Default for StopWaitingDialog {
    fn default() -> Self {
        StopWaitingDialog::new()
    }
}

impl StackDialog for StopWaitingDialog {
    type Result = StopWaitingRequest;

    fn id(&self) -> DialogId {
        dialog_id("artcraft-stop-waiting")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<StopWaitingRequest>> {
        let words = Env::of(ui).words::<ArtCraftWords>();
        let buttons = vec![stay(words.keep_waiting.clone()), go(words.stop_waiting.clone(), "stop")];
        let text = std::slice::from_ref(&words.stop_text);
        let pressed = ask(ui, "artcraftStopWaiting", words.stop_title.clone(), text, buttons, &mut self.open);
        if pressed.closed {
            return Some(DialogResult::Ok(StopWaitingRequest::Keep));
        }
        (pressed.button == Some(1) && by_person(ui.ctx())).then_some(DialogResult::Ok(StopWaitingRequest::Stop))
    }
}

/// Allow a new try?, opened after [`GenerateAction::NoneOfThese`](crate::GenerateAction::NoneOfThese): the first try may
/// have been charged, and its picture may be in the account's library.
///
/// - The dialog finishes with [`DialogResult::Ok`] of the answer; Cancel, Escape and the close button answer
///   [`NewTryRequest::Cancel`]. Get Help leaves it open: take that press with [`take_request`](Self::take_request)
///   after the host runs.
/// - Cancel has the focus. Allow a New Try takes no press until the dialog has stood for half a second, nor one an
///   automation client injected.
#[derive(craft_ui::contract::Pattern)]
#[pattern(dialog)]
pub struct NewTryDialog {
    help: bool,
    open: bool,
}

impl NewTryDialog {
    /// Asks whether to allow a new try.
    pub const fn new() -> Self {
        NewTryDialog { help: false, open: true }
    }

    /// Takes a press of Get Help, once.
    pub fn take_request(&mut self) -> Option<NewTryRequest> {
        std::mem::take(&mut self.help).then_some(NewTryRequest::Help)
    }
}

impl Default for NewTryDialog {
    fn default() -> Self {
        NewTryDialog::new()
    }
}

impl StackDialog for NewTryDialog {
    type Result = NewTryRequest;

    fn id(&self) -> DialogId {
        dialog_id("artcraft-new-try")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<NewTryRequest>> {
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let mut help = false;
        let link = |ui: &mut Ui| help |= browser_link(ui, WebPage::Help, words.help.clone(), TypeRole::Body, &words.opens_browser);
        let buttons = vec![stay(env.words::<CommonWords>().cancel.clone()), go(words.new_try_allow.clone(), "allow")];
        let texts = [words.new_try_text.clone(), words.if_started.clone()];
        let pressed = ask_with(ui, "artcraftNewTry", words.new_try_title.clone(), &texts, link, buttons, &mut self.open);
        if pressed.closed {
            return Some(DialogResult::Ok(NewTryRequest::Cancel));
        }
        if !by_person(ui.ctx()) {
            return None;
        }
        self.help |= help;
        (pressed.button == Some(1)).then_some(DialogResult::Ok(NewTryRequest::Allow))
    }
}

/// Quit the app?, opened when the person quits while a picture is being made or a finished one is not private yet: it
/// says who can see the picture until the app opens again and makes it private.
///
/// - The dialog finishes with [`DialogResult::Ok`] of the answer; Cancel, Escape and the close button answer
///   [`QuitRequest::Cancel`].
/// - Cancel has the focus. Quit takes no press until the dialog has stood for half a second, nor one an automation
///   client injected.
#[derive(craft_ui::contract::Pattern)]
#[pattern(dialog)]
pub struct QuitDialog {
    app: String,
    making: bool,
    not_private: u32,
    open: bool,
}

impl QuitDialog {
    /// Asks in the app named `app`. With `making` a picture is being made; `not_private` finished pictures are not private
    /// yet. Open the dialog when either is set.
    pub fn new(app: impl Into<String>, making: bool, not_private: u32) -> Self {
        QuitDialog { app: app.into(), making, not_private, open: true }
    }
}

impl StackDialog for QuitDialog {
    type Result = QuitRequest;

    fn id(&self) -> DialogId {
        dialog_id("artcraft-quit")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<QuitRequest>> {
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let app = [("app", self.app.as_str())];
        let mut texts: Vec<Label> = Vec::new();
        if self.making {
            texts.push(words.quit_making.fill(&app).into());
        }
        match self.not_private {
            0 => {}
            1 => texts.push(words.quit_not_private_one.fill(&app).into()),
            many => {
                let number = env.format().integer(u64::from(many));
                texts.push(words.quit_not_private_many.fill(&[("n", &number), ("app", &self.app)]).into());
            }
        }
        let buttons = vec![stay(env.words::<CommonWords>().cancel.clone()), go(words.quit.clone(), "quit")];
        let pressed = ask(ui, "artcraftQuit", words.quit_title.fill(&app).into(), &texts, buttons, &mut self.open);
        if pressed.closed {
            return Some(DialogResult::Ok(QuitRequest::Cancel));
        }
        (pressed.button == Some(1) && by_person(ui.ctx())).then_some(DialogResult::Ok(QuitRequest::Quit))
    }
}
