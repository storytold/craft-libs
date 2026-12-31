//! The Sign In to ArtCraft dialog: the code to compare with the browser page, the time left, and what went wrong.

use std::cell::Cell;
use std::fmt;
use std::time::Duration;

use craft_ui::contract::{Bind, Gap, Props as _, RowAlign, Show as _, ShowContainer as _};
use craft_ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{FocusRequest, Initial};
use craft_ui::runtime::frame::{clock, request_repaint, request_repaint_after};
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{Span, TypeRole};
use craft_ui::text::DetailText;
use egui::{Context, Ui};

use crate::account::Installation;
use crate::look::{SideButton, body, busy, centered_plate, side_buttons, warning};
use crate::words::ArtCraftWords;
use crate::{by_person, takes_press};

/// The dialog's automation key.
const AUTOMATION: &str = "artcraftSignIn";

/// How many letters a code has.
const CODE_LETTERS: usize = 8;

/// The seconds left when the time is announced.
const LAST_MINUTE: f64 = 60.0;

/// How many passes after a change of the waiting request the code takes a focus that nothing holds: the focus leaves a
/// button that is gone in a pass or two.
const REFOCUS_PASSES: u8 = 3;

/// The code the browser page shows for this sign-in: 8 letters. Its `Debug` output hides the letters.
#[derive(Clone, PartialEq, Eq)]
pub struct UserCode(String);

/// The text is not a code: a code is 8 letters from A to Z, with hyphens and spaces ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidCode;

impl fmt::Display for InvalidCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the sign-in code is not 8 letters")
    }
}

impl std::error::Error for InvalidCode {}

impl UserCode {
    /// The code `text` spells, in either case and with or without its hyphen.
    pub fn new(text: &str) -> Result<UserCode, InvalidCode> {
        let letters: String = text.chars().filter(|c| !matches!(c, '-' | ' ')).map(|c| c.to_ascii_uppercase()).collect();
        let valid = letters.len() == CODE_LETTERS && letters.chars().all(|c| c.is_ascii_uppercase());
        valid.then_some(UserCode(letters)).ok_or(InvalidCode)
    }

    /// The code in two groups, as the page shows it: "BCDF-GHJK".
    fn grouped(&self) -> String {
        let (first, last) = self.0.split_at(CODE_LETTERS / 2);
        format!("{first}-{last}")
    }

    /// The code letter by letter, for a screen reader: "B, C, D, F, G, H, J, K".
    fn spelled(&self) -> String {
        self.0.chars().map(String::from).collect::<Vec<_>>().join(", ")
    }
}

impl fmt::Debug for UserCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UserCode(hidden)")
    }
}

/// What stands in the way while the app waits for the approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WaitTrouble {
    /// The browser did not open: the dialog offers Copy Link and Try Again.
    BrowserDidNotOpen,
    /// The connection was lost and the app is trying again.
    Interrupted,
}

/// A sign-in request that waits for the person's approval in the browser.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Approval {
    /// The code the page shows, when there is one to compare.
    pub code: Option<UserCode>,
    /// How long the request still lasts. The dialog counts down by itself from the pass that first shows it: for a
    /// request that arrived while the window was not drawn, give the stage again with the time left then.
    pub left: Duration,
    /// What stands in the way.
    pub trouble: Option<WaitTrouble>,
}

impl Approval {
    /// A request with `code` that lasts `left` longer.
    pub const fn new(code: UserCode, left: Duration) -> Self {
        Approval { code: Some(code), left, trouble: None }
    }

    /// A request that lasts `left` longer and has no code to compare: the browser comes back to the app by itself.
    pub const fn without_code(left: Duration) -> Self {
        Approval { code: None, left, trouble: None }
    }

    /// Sets what stands in the way.
    #[must_use]
    pub const fn trouble(mut self, trouble: Option<WaitTrouble>) -> Self {
        self.trouble = trouble;
        self
    }
}

/// Why a sign-in stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignInProblem {
    /// The person declined it in the browser.
    Declined,
    /// The request ran out.
    Expired,
    /// ArtCraft could not be reached.
    Unreachable,
    /// ArtCraft answered with an error.
    NotResponding,
    /// Too many attempts came from this network.
    TooManyAttempts,
    /// The computer has no secure place for the sign-in: the dialog also offers Get Help.
    NoSecureStorage,
    /// The approval arrived as the person canceled, and its session could not be ended.
    NotEndedAfterCancel,
    /// The sign-in could not be saved.
    NotSaved,
    /// ArtCraft sent an address the app does not open.
    UnknownAddress,
    /// Another account replaced this one, and ArtCraft could not be told that the old one signed out.
    OldAccountNotEnded,
}

/// Where a sign-in stands.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignInStage {
    /// The app is asking for a code and opening the browser.
    Opening,
    /// The person approves in the browser.
    Waiting(Approval),
    /// The sign-in stopped.
    Stopped(SignInProblem),
}

/// What the person asked for in a [`SignInDialog`]; the dialog stays open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignInRequest {
    /// Open the approval page again.
    OpenPageAgain,
    /// Copy the approval link to the clipboard.
    CopyLink,
    /// Do again what stopped: start a new sign-in, or for [`SignInProblem::NotEndedAfterCancel`] and
    /// [`SignInProblem::OldAccountNotEnded`] end the session that is left.
    TryAgain,
    /// Open ArtCraft's help page.
    Help,
}

/// Sign In to ArtCraft, opened in the app's [`DialogHost`](craft_ui::dialog::DialogHost).
///
/// - While waiting it shows the code the browser page must show, and counts down the time left. The code has the focus
///   and a name that spells it. For an [`Approval::without_code`] the line that says what to do has the focus. The time
///   is announced once at one minute, and the dialog stops by itself with [`SignInProblem::Expired`] when it runs out.
/// - The app moves the dialog along with [`set_stage`](Self::set_stage) and takes the person's requests with
///   [`take_request`](Self::take_request) after the host runs. When the approval arrives, the app closes the dialog and
///   opens an [`IdentityDialog`](crate::IdentityDialog).
/// - Cancel, Close and Escape finish with [`DialogResult::Cancel`]; the dialog has no other result.
/// - A request an automation client's injected press makes is dropped, and automation cannot confirm the dialog.
#[derive(craft_ui::contract::Pattern)]
#[pattern(dialog)]
pub struct SignInDialog {
    app: String,
    stage: SignInStage,
    replaces: Option<Installation>,
    page_name: Option<String>,
    /// When the request runs out, on the frame clock; set in the first pass that shows it.
    ends: Option<f64>,
    /// The seconds left in the last pass that showed this request.
    last_left: Option<f64>,
    said_minute: bool,
    /// The stage's message has been announced.
    said_stage: bool,
    /// The person asked to try again and the app has not moved the dialog since.
    trying: bool,
    /// When the person last asked for something, on the frame clock.
    pressed_at: Option<f64>,
    /// The request has a new code, which takes the focus.
    new_code: bool,
    /// The passes left in which the code takes a focus that nothing holds: the pressed button may be gone.
    refocus: u8,
    request: Option<SignInRequest>,
    open: bool,
}

impl SignInDialog {
    /// The dialog in the app named `app`, opening the browser.
    pub fn new(app: impl Into<String>) -> Self {
        SignInDialog {
            app: app.into(),
            stage: SignInStage::Opening,
            replaces: None,
            page_name: None,
            ends: None,
            last_left: None,
            said_minute: false,
            said_stage: false,
            trying: false,
            pressed_at: None,
            new_code: false,
            refocus: 0,
            request: None,
            open: true,
        }
    }

    /// The new account takes the place of the one signed in: the dialog says which apps of `installation` use it.
    #[must_use]
    pub const fn replaces(mut self, installation: Installation) -> Self {
        self.replaces = Some(installation);
        self
    }

    /// The name the browser page gives the app, when it is not the app's own: the dialog says so under the code.
    #[must_use]
    pub fn page_name(mut self, name: impl Into<String>) -> Self {
        self.page_name = Some(name.into());
        self
    }

    /// Opens the dialog at `stage`.
    #[must_use]
    pub fn stage(mut self, stage: SignInStage) -> Self {
        self.set_stage(stage);
        self
    }

    /// Moves the dialog to `stage`. The same request given again takes its new time left. A request without a code
    /// counts as a new one when it has over a second more left than the one before.
    pub fn set_stage(&mut self, stage: SignInStage) {
        let (same_request, same_time, news) = match (&self.stage, &stage) {
            (SignInStage::Waiting(old), SignInStage::Waiting(new)) => {
                let longer = new.left > old.left.saturating_add(Duration::from_secs(1));
                let same = old.code == new.code && (new.code.is_some() || !longer);
                self.new_code |= !same;
                (same, same && old.left == new.left, !same || old.trouble != new.trouble)
            }
            (old, new) => (false, false, old != new),
        };
        if !same_request {
            self.said_minute = false;
            self.last_left = None;
        }
        if news {
            self.refocus = REFOCUS_PASSES;
        }
        // What the person tried again is news even when it ends the same way, once.
        let tried = std::mem::take(&mut self.trying);
        if news || tried {
            self.said_stage = false;
        }
        // The time `current` gave runs on, also while the window was not drawn.
        if !same_time {
            self.ends = None;
        }
        self.stage = stage;
    }

    /// Where the sign-in stands: a waiting request with the time it still had in the last pass, and
    /// [`SignInProblem::Expired`] once the dialog has counted down to the end.
    pub const fn current(&self) -> &SignInStage {
        &self.stage
    }

    /// Takes what the person asked for, once.
    pub fn take_request(&mut self) -> Option<SignInRequest> {
        self.request.take()
    }

    /// Counts down a waiting request: the whole seconds left, and what the running pass announces. Stops the dialog
    /// when no time is left.
    fn count_down(&mut self, ctx: &Context, words: &ArtCraftWords) -> Option<Duration> {
        let SignInStage::Waiting(approval) = &mut self.stage else { return None };
        let now = clock(ctx);
        let ends = *self.ends.get_or_insert(now + approval.left.as_secs_f64());
        let left = ends - now;
        if left <= 0.0 {
            self.set_stage(SignInStage::Stopped(SignInProblem::Expired));
            return None;
        }
        // An app that changes only the trouble gives back what `current` told it.
        approval.left = Duration::try_from_secs_f64(left).unwrap_or(approval.left);
        // Only the pass that crosses the minute says so: a request first shown with less left does not have a minute.
        let crossed = self.last_left.replace(left).is_some_and(|last| last > LAST_MINUTE) && left <= LAST_MINUTE;
        if crossed && !std::mem::replace(&mut self.said_minute, true) {
            announce(ctx, words.one_minute.as_str(), Politeness::Polite);
        }
        let whole = left.ceil();
        request_repaint_after(ctx, left - (whole - 1.0));
        Some(Duration::from_secs(whole as u64))
    }

    /// The focus the code asks for in the running pass.
    fn code_focus(&mut self, ctx: &Context) -> Option<FocusRequest> {
        let waiting = matches!(self.stage, SignInStage::Waiting(_));
        if std::mem::take(&mut self.new_code) && waiting {
            return Some(FocusRequest::Take);
        }
        self.refocus = self.refocus.checked_sub(1)?;
        request_repaint(ctx);
        waiting.then_some(FocusRequest::WhenNone)
    }

    /// The message of a stage that needs one.
    fn message(&self, words: &ArtCraftWords) -> Option<String> {
        let app = [("app", self.app.as_str())];
        let problem = match &self.stage {
            SignInStage::Opening => return None,
            SignInStage::Waiting(approval) => {
                return approval.trouble.map(|trouble| match trouble {
                    WaitTrouble::BrowserDidNotOpen => words.browser_closed.as_str().to_owned(),
                    WaitTrouble::Interrupted => words.interrupted.as_str().to_owned(),
                });
            }
            SignInStage::Stopped(problem) => *problem,
        };
        Some(match problem {
            SignInProblem::Declined => words.declined.as_str().to_owned(),
            SignInProblem::Expired => words.expired.as_str().to_owned(),
            SignInProblem::Unreachable => words.unreachable.fill(&app),
            SignInProblem::NotResponding => words.not_responding.as_str().to_owned(),
            SignInProblem::TooManyAttempts => words.too_many.as_str().to_owned(),
            SignInProblem::NoSecureStorage => words.no_storage.fill(&app),
            SignInProblem::NotEndedAfterCancel => words.not_ended.as_str().to_owned(),
            SignInProblem::NotSaved => words.not_saved.as_str().to_owned(),
            SignInProblem::UnknownAddress => words.unknown_address.fill(&app),
            SignInProblem::OldAccountNotEnded => words.old_not_ended.as_str().to_owned(),
        })
    }

    /// The requests the stage offers beside Cancel or Close, with their words, the main one first.
    fn offers(&self, words: &ArtCraftWords) -> Vec<(SignInRequest, Label)> {
        let try_again = (SignInRequest::TryAgain, words.try_again.clone());
        match &self.stage {
            SignInStage::Opening => Vec::new(),
            SignInStage::Waiting(approval) => match approval.trouble {
                None => vec![(SignInRequest::OpenPageAgain, words.open_again.clone())],
                Some(WaitTrouble::BrowserDidNotOpen) => vec![(SignInRequest::CopyLink, words.copy_link.clone()), try_again],
                Some(WaitTrouble::Interrupted) => Vec::new(),
            },
            SignInStage::Stopped(SignInProblem::NoSecureStorage) => vec![try_again, (SignInRequest::Help, words.help.clone())],
            SignInStage::Stopped(_) => vec![try_again],
        }
    }

    /// Which apps use the new account.
    fn replaced(&self, words: &ArtCraftWords) -> Option<String> {
        Some(match self.replaces? {
            Installation::ThisCopy => words.new_for_copy.fill(&[("app", &self.app)]),
            Installation::PortableFolder => words.new_for_folder.as_str().to_owned(),
            Installation::Shared | Installation::Web => words.new_for_all.as_str().to_owned(),
        })
    }
}

impl StackDialog for SignInDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("artcraft-sign-in")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let common = env.words::<CommonWords>();
        let left = self.count_down(&ctx, &words);
        let message = self.message(&words);
        if let Some(message) = message.as_ref().filter(|_| !self.said_stage) {
            announce(&ctx, message.clone(), Politeness::Polite);
        }
        self.said_stage = true;

        let stopped = matches!(self.stage, SignInStage::Stopped(_));
        // The step that goes on is the dialog's main button: Try Again of a stopped sign-in, and Copy Link when the
        // browser did not open. The others stand at the footer's start edge.
        let goes_on = |request: SignInRequest| match request {
            SignInRequest::TryAgain => stopped,
            SignInRequest::CopyLink => true,
            SignInRequest::OpenPageAgain | SignInRequest::Help => false,
        };
        let (main, side): (Vec<_>, Vec<_>) = self.offers(&words).into_iter().partition(|(request, _)| goes_on(*request));
        let side_faces: Vec<SideButton> = side
            .iter()
            .map(|(request, label)| SideButton {
                label: label.clone(),
                key: format!("{AUTOMATION}.{}", key(*request)),
                tooltip: matches!(request, SignInRequest::OpenPageAgain | SignInRequest::Help).then(|| words.opens_browser.clone()),
            })
            .collect();
        let side_pressed = Cell::new(None);
        let leave = if stopped { common.close.clone() } else { common.cancel.clone() };
        // Cancel or Close may stand where Try Again or Copy Link stood, also when the stage changes between the presses of
        // a double click. A `Cancel` button always closes: `takes_press` answers for this one, which an `Alternate` button
        // of the same look allows.
        // First, so it keeps the focus when the main button comes or goes: the roles place the buttons.
        let mut buttons = vec![FooterButton::new(leave, DialogRole::Alternate).stays_open(true).key("cancel")];
        buttons.extend(main.iter().map(|(request, label)| FooterButton::new(label.clone(), DialogRole::Accept).stays_open(true).key(key(*request))));

        // Each stage opens as a dialog of its own, so its first control takes the focus and the control that opened
        // the first one gets it back.
        let stage = match &self.stage {
            SignInStage::Opening => "opening",
            SignInStage::Waiting(_) => "waiting",
            SignInStage::Stopped(_) => "stopped",
        };
        let replaced = self.replaced(&words).filter(|_| !stopped);
        let page_name = self.page_name.as_ref().map(|page| words.page_name.fill(&[("page", page)]));
        let code_focus = self.code_focus(&ctx);
        let current = &self.stage;
        let content = |ui: &mut Ui| {
            if let Some(message) = &message {
                warning(ui, message.clone());
            }
            match current {
                SignInStage::Opening => {
                    busy(ui, words.opening.clone());
                    notes(ui, [&replaced, &None]);
                }
                SignInStage::Waiting(approval) => {
                    let show_stop = |ui: &mut Ui, mut stop: DetailText| {
                        if let Some(request) = code_focus {
                            stop = stop.request_focus(request);
                        }
                        stop.default_stop().show(ui);
                    };
                    Stack::new().fill_width().gap(Gap::Stack).id_salt("code").show(ui, |ui, _| {
                        if let Some(code) = &approval.code {
                            Stack::new().fill_width().gap(Gap::None).id_salt("steps").show(ui, |ui, _| {
                                // The card of a browser that did not open says what to do in place of this line.
                                if approval.trouble != Some(WaitTrouble::BrowserDidNotOpen) {
                                    Text::new(words.approve.clone()).show(ui);
                                }
                                Text::new(words.check_code.clone()).show(ui);
                            });
                            centered_plate(ui, |ui| {
                                let code = DetailText::new(code.grouped(), words.check_code.clone()).spoken(code.spelled()).role(TypeRole::Display);
                                show_stop(ui, code);
                            });
                        } else {
                            // Without a code this line is what the focus lands on.
                            show_stop(ui, DetailText::new(words.approve.clone(), words.waiting.clone()).wraps());
                        }
                        notes(ui, [&page_name, &replaced]);
                    });
                    Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween).id_salt("wait").show(ui, |ui, _| {
                        busy(ui, words.waiting.clone());
                        if let Some(left) = left {
                            let time = Span::new(words.time_left.fill(&[("time", &env.format().clock(left))])).tabular();
                            Text::styled(vec![time]).shade(Shade::Muted).show(ui);
                        }
                    });
                }
                SignInStage::Stopped(_) => {}
            }
        };
        // The footer has its start edge in every state of the wait, so a button that stays keeps the focus.
        let shown = Dialog::prompt(words.sign_in_title.clone())
            .id_salt(stage)
            .automation_key(AUTOMATION)
            .buttons(buttons)
            .initial_focus(Initial::Default)
            .opened(Bind::bound(&mut self.open))
            .footer(|ui, _| side_buttons(ui, &side_faces, &side_pressed))
            .show(ui, |ui, _| body(ui, content))
            .output;
        // A press changes which button stands where, so the second half of a double click counts for none of them.
        let taken = takes_press(&ctx, self.pressed_at);
        let leaves = shown.picked == Some(0) && taken;
        if shown.closed.is_some() || leaves {
            return Some(DialogResult::Cancel);
        }
        let asked = side_pressed.get().and_then(|at: usize| side.get(at)).or_else(|| shown.picked.and_then(|at| main.get(at.checked_sub(1)?)));
        if let Some((request, _)) = asked.filter(|_| taken && by_person(&ctx)) {
            self.request = Some(*request);
            self.trying = *request == SignInRequest::TryAgain;
            self.pressed_at = Some(clock(&ctx));
        }
        None
    }
}

/// The supporting lines there are of `lines`.
fn notes(ui: &mut Ui, lines: [&Option<String>; 2]) {
    for line in lines.into_iter().flatten() {
        Text::new(line.clone()).shade(Shade::Muted).show(ui);
    }
}

/// The part of a request's button in the dialog's automation key.
const fn key(request: SignInRequest) -> &'static str {
    match request {
        SignInRequest::OpenPageAgain => "openAgain",
        SignInRequest::CopyLink => "copyLink",
        SignInRequest::TryAgain => "tryAgain",
        SignInRequest::Help => "help",
    }
}
