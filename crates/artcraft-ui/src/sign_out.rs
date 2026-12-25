//! Sign out of ArtCraft?: the question, the wait, and what to do when ArtCraft cannot be reached.

use std::cell::Cell;

use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::display::Text;
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::frame::clock;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::Ui;

use crate::account::Installation;
use crate::look::{SideButton, body, busy, side_buttons, warning};
use crate::words::ArtCraftWords;
use crate::{ARMED_AFTER, by_person, takes_press};

/// The dialog's automation key.
const AUTOMATION: &str = "artcraftSignOut";

/// What the person asked for in a [`SignOutDialog`]; the dialog stays open until the app says how it went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignOutRequest {
    /// End the session on ArtCraft and remove the sign-in from this computer.
    #[non_exhaustive]
    SignOut {
        /// Also remove the account's descriptions and picture list from this computer.
        forget: bool,
    },
    /// Remove the sign-in from this computer only: ArtCraft cannot be reached, and the person has read what that leaves.
    #[non_exhaustive]
    RemoveHere {
        /// Also remove the account's descriptions and picture list from this computer.
        forget: bool,
    },
}

/// Where the dialog stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Question,
    /// The app is doing what the person asked.
    Working,
    Unreachable,
    /// What removing the sign-in from this computer leaves behind.
    RemoveWarning,
    /// The computer did not remove the sign-in.
    NotRemoved,
    Done,
}

/// A button of the dialog beside Cancel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    SignOut,
    WarnRemove,
    Remove,
    /// The last request once more.
    Again,
}

/// Sign out of ArtCraft?, opened in the app's [`DialogHost`](craft_ui::dialog::DialogHost).
///
/// - Take what the person chose with [`take_request`](Self::take_request) after the host runs, do it, and call
///   [`finish`](Self::finish), which closes the dialog with [`DialogResult::Ok`],
///   [`unreachable`](Self::unreachable), which offers to try again or to remove the sign-in from this computer, or
///   [`not_removed`](Self::not_removed), which says that the sign-in is still on this computer and offers to try again.
/// - Cancel and Escape finish with [`DialogResult::Cancel`]. While the app works the button says Close: closing does not
///   take the request back.
/// - Cancel has the focus, and Enter answers nothing.
/// - An automation client's injected press asks for nothing and does not change the checkbox, and automation cannot
///   confirm the dialog.
#[derive(craft_ui::contract::Pattern)]
#[pattern(dialog)]
pub struct SignOutDialog {
    app: String,
    installation: Installation,
    picture_running: bool,
    not_private: bool,
    forget: bool,
    stage: Stage,
    /// The stage whose message was announced last; `None` after a press, whose outcome is news even when it is the same.
    announced: Option<Stage>,
    request: Option<SignOutRequest>,
    /// What the person last asked for, for Try Again.
    asked: Option<SignOutRequest>,
    /// When the person last pressed a button that changed the stage, on the frame clock.
    pressed_at: Option<f64>,
    open: bool,
}

impl SignOutDialog {
    /// Asks in the app named `app`, whose sign-in `installation` shares.
    pub fn new(app: impl Into<String>, installation: Installation) -> Self {
        SignOutDialog {
            app: app.into(),
            installation,
            picture_running: false,
            not_private: false,
            forget: false,
            stage: Stage::Question,
            announced: None,
            request: None,
            asked: None,
            pressed_at: None,
            open: true,
        }
    }

    /// Sets whether a picture is still being made: the dialog says what happens to it.
    #[must_use]
    pub const fn picture_running(mut self, on: bool) -> Self {
        self.picture_running = on;
        self
    }

    /// Sets whether a picture is being made or is not private yet: the dialog says that other people may be able to see
    /// it until the person signs in again and it is made private.
    #[must_use]
    pub const fn not_private(mut self, on: bool) -> Self {
        self.not_private = on;
        self
    }

    /// Takes what the person asked for, once.
    pub fn take_request(&mut self) -> Option<SignOutRequest> {
        self.request.take()
    }

    /// ArtCraft could not be reached, so the session still stands.
    pub fn unreachable(&mut self) {
        self.stage = Stage::Unreachable;
    }

    /// The computer did not let the app remove the sign-in, so it is still saved here. Try Again asks for the same
    /// request once more: when ArtCraft has already ended the session, only the removal is left to do.
    pub fn not_removed(&mut self) {
        self.stage = Stage::NotRemoved;
    }

    /// The request is done: the dialog closes in its next pass.
    pub fn finish(&mut self) {
        self.stage = Stage::Done;
    }

    /// The dialog while the app signs out, for a story.
    #[cfg(feature = "suite")]
    pub(crate) fn at_work(mut self) -> Self {
        self.stage = Stage::Working;
        self
    }

    /// The dialog that says what removing the sign-in leaves, for a story.
    #[cfg(feature = "suite")]
    pub(crate) fn at_remove_warning(mut self) -> Self {
        self.stage = Stage::RemoveWarning;
        self
    }

    /// Which apps the person signs out of, and what stays.
    fn question(&self, words: &ArtCraftWords) -> String {
        let which = match self.installation {
            Installation::ThisCopy => words.sign_out_copy.fill(&[("app", &self.app)]),
            Installation::PortableFolder => words.sign_out_folder.as_str().to_owned(),
            Installation::Shared | Installation::Web => words.sign_out_shared.as_str().to_owned(),
        };
        format!("{which} {}", words.stays.as_str())
    }

    /// The buttons of the stage beside Cancel, which keeps the focus and Enter from them.
    fn answers(&self, words: &ArtCraftWords) -> Vec<(Press, Label, DialogRole)> {
        match self.stage {
            Stage::Question => vec![(Press::SignOut, words.sign_out.clone(), DialogRole::Accept)],
            Stage::Unreachable => {
                vec![(Press::SignOut, words.try_again.clone(), DialogRole::Accept), (Press::WarnRemove, words.remove_here.clone(), DialogRole::Other)]
            }
            Stage::RemoveWarning => vec![(Press::Remove, words.remove_sign_in.clone(), DialogRole::Destructive)],
            Stage::NotRemoved => vec![(Press::Again, words.try_again.clone(), DialogRole::Accept)],
            Stage::Working | Stage::Done => Vec::new(),
        }
    }

    /// Does what the person pressed.
    fn pressed(&mut self, press: Press) {
        let forget = self.forget;
        let request = match press {
            Press::WarnRemove => {
                self.stage = Stage::RemoveWarning;
                return;
            }
            Press::SignOut => SignOutRequest::SignOut { forget },
            Press::Remove => SignOutRequest::RemoveHere { forget },
            Press::Again => self.asked.unwrap_or(SignOutRequest::SignOut { forget }),
        };
        self.request = Some(request);
        self.asked = Some(request);
        self.stage = Stage::Working;
        self.announced = None;
    }
}

impl StackDialog for SignOutDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("artcraft-sign-out")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        if self.stage == Stage::Done {
            return Some(DialogResult::Ok(()));
        }
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let common = env.words::<CommonWords>();
        let message = match self.stage {
            Stage::Unreachable => Some(&words.sign_out_unreachable),
            Stage::RemoveWarning => Some(&words.remove_warning),
            Stage::NotRemoved => Some(&words.not_removed),
            Stage::Working => Some(&words.signing_out),
            Stage::Question | Stage::Done => None,
        };
        if let Some(message) = message.filter(|_| self.announced != Some(self.stage)) {
            announce(&ctx, message.as_str(), Politeness::Polite);
        }
        self.announced = Some(self.stage);

        // Removing the sign-in from this computer alone is the second choice: it stands apart, at the footer's start edge.
        let (side, answers): (Vec<_>, Vec<_>) = self.answers(&words).into_iter().partition(|(press, ..)| *press == Press::WarnRemove);
        let side_faces: Vec<SideButton> = side
            .iter()
            .map(|(press, label, _)| SideButton { label: label.clone(), key: format!("{AUTOMATION}.{}", key(*press)), tooltip: None })
            .collect();
        let side_pressed = Cell::new(None);
        let mut buttons: Vec<FooterButton> = answers
            .iter()
            .map(|(press, label, role)| {
                let button = FooterButton::new(label.clone(), *role).stays_open(true).key(key(*press));
                // Another Remove button led here: a double click must not answer the warning too.
                if *press == Press::Remove { button.armed_after(ARMED_AFTER) } else { button }
            })
            .collect();
        // Close stands where the pressed button stood, and so may the Cancel of an answer that comes at once. A `Cancel`
        // button always closes: `takes_press` answers for these, which an `Alternate` button of the same look allows.
        let leave = match self.stage {
            Stage::Working => FooterButton::new(common.close.clone(), DialogRole::Alternate).stays_open(true),
            Stage::Unreachable | Stage::NotRemoved => FooterButton::new(common.cancel.clone(), DialogRole::Alternate).stays_open(true),
            Stage::Question | Stage::RemoveWarning | Stage::Done => FooterButton::new(common.cancel.clone(), DialogRole::Cancel),
        };
        buttons.push(leave.focus_without_enter().key("cancel"));

        let question = self.question(&words);
        let (stage, picture_running, not_private) = (self.stage, self.picture_running, self.not_private);
        let forget = &mut self.forget;
        // Each stage opens as a dialog of its own, so its Cancel takes the focus and the control that opened the first
        // one gets it back.
        let title = if stage == Stage::Working { &words.signing_out_title } else { &words.sign_out_title };
        let mut dialog = Dialog::prompt(title.clone())
            .id_salt(match stage {
                Stage::Question => "question",
                Stage::Unreachable => "unreachable",
                Stage::RemoveWarning => "remove",
                Stage::NotRemoved => "notRemoved",
                Stage::Working | Stage::Done => "working",
            })
            .automation_key(AUTOMATION)
            .buttons(buttons)
            .initial_focus(Initial::Default)
            .opened(Bind::bound(&mut self.open));
        if !side_faces.is_empty() {
            dialog = dialog.footer(|ui, _| side_buttons(ui, &side_faces, &side_pressed));
        }
        let mut content = |ui: &mut Ui| match (stage, message) {
            (Stage::Question, _) => {
                Text::new(question.clone()).show(ui);
                if picture_running {
                    Text::new(words.still_making.clone()).show(ui);
                }
                if not_private {
                    Text::new(words.left_visible.clone()).show(ui);
                }
                let mut ticked = *forget;
                Checkbox::new(Bind::bound(&mut ticked)).label(words.forget.clone()).tooltip(words.forget_tip.clone()).show(ui);
                if by_person(&ctx) {
                    *forget = ticked;
                }
            }
            (Stage::Working, Some(message)) => busy(ui, message.clone()),
            (_, Some(message)) => warning(ui, message.clone()),
            (_, None) => {}
        };
        let shown = dialog.show(ui, |ui, _| body(ui, &mut content)).output;
        let leaves = shown.picked == Some(answers.len()) && takes_press(&ctx, self.pressed_at);
        if shown.closed.is_some() || leaves {
            return Some(DialogResult::Cancel);
        }
        let pressed = side_pressed.get().and_then(|at: usize| side.get(at)).or_else(|| shown.picked.and_then(|at| answers.get(at)));
        if let Some((press, ..)) = pressed.filter(|_| by_person(&ctx)) {
            self.pressed(*press);
            self.pressed_at = Some(clock(&ctx));
        }
        None
    }
}

/// The part of an answer's button in the dialog's automation key.
const fn key(press: Press) -> &'static str {
    match press {
        Press::SignOut => "signOut",
        Press::WarnRemove => "removeHere",
        Press::Remove => "remove",
        Press::Again => "tryAgain",
    }
}
