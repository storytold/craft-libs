//! The question before a plug-in is installed.

use craft_ui::dialog::{DialogId, DialogResult, DialogStack, Prompt, StackDialog, dialog_id};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::Ui;

use crate::shown::{MAX_SHOWN, display_text};

/// The dialog's automation key.
const AUTOMATION: &str = "pluginInstall";

/// How long, in seconds, the question stays on screen in the focused window before its OK takes a click, Enter or Space.
const ARMED_AFTER: f64 = 0.5;

/// A text of an [`InstallPrompt`]: the app's own words, with texts from the plug-in's manifest filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptText(String);

impl PromptText {
    /// The app's own words, in the interface language.
    pub fn words(words: impl Into<String>) -> Self {
        PromptText(words.into())
    }

    /// `words` with each `{name}` in it replaced by the manifest's text of that name, as [`display_text`] writes it in at
    /// most [`MAX_SHOWN`] characters. A manifest's text is never read as a placeholder.
    pub fn filled(words: &str, given: &[(&str, &str)]) -> Self {
        let shown: Vec<(&str, String)> = given.iter().map(|(name, text)| (*name, display_text(text, MAX_SHOWN))).collect();
        let shown: Vec<(&str, &str)> = shown.iter().map(|(name, text)| (*name, text.as_str())).collect();
        PromptText(craft_i18n::fmt(words, &shown))
    }

    /// Replaces `{name}` in `words` with the manifest's texts, separated by commas.
    /// Each text is shown in full with hidden characters escaped. The app limits their length when it reads the manifest.
    pub fn listed(words: &str, name: &str, given: &[&str]) -> Self {
        let shown: Vec<String> = given.iter().map(|text| display_text(text, usize::MAX)).collect();
        PromptText(craft_i18n::fmt(words, &[(name, &shown.join(", "))]))
    }
}

/// The question before a plug-in is installed, opened in the app's [`DialogHost`](craft_ui::dialog::DialogHost): what is
/// installed, what it may do, OK and Cancel.
///
/// - OK finishes with [`DialogResult::Ok`], Cancel and Escape with [`DialogResult::Cancel`]. The answer is for all the
///   permissions together.
/// - OK takes a press once the question was on screen in the focused window for half a second. Enter does not answer OK
///   unless OK has the focus.
/// - Only the person answers OK. An automation client's injected press leaves the question open
///   ([`take_refused`](Self::take_refused)), automation cannot confirm the dialog, and with
///   [`asked_by_automation`](Self::asked_by_automation) OK is disabled.
/// - The app installs the file the question showed: keep its hash with the question.
#[derive(craft_ui::contract::Pattern)]
#[pattern(dialog)]
pub struct InstallPrompt {
    id: DialogId,
    title: String,
    question: String,
    paragraphs: Vec<String>,
    automation: Option<String>,
    refused: bool,
}

impl InstallPrompt {
    /// Asks `question` under `title`, the app's name for the command. `asked` tells this question from the others, such as
    /// a count the app keeps: the OK of a question that takes another's place then waits again.
    pub fn new(asked: impl egui::AsIdSalt, title: impl Into<String>, question: PromptText) -> Self {
        InstallPrompt {
            id: dialog_id((AUTOMATION, asked)),
            title: title.into(),
            question: question.0,
            paragraphs: Vec::new(),
            automation: None,
            refused: false,
        }
    }

    /// Adds a paragraph with a line for each of `lines`: the plug-in's id, version and file hash.
    #[must_use]
    pub fn paragraph(mut self, lines: impl IntoIterator<Item = PromptText>) -> Self {
        self.push(lines.into_iter().map(|line| line.0).collect());
        self
    }

    /// Adds a paragraph with a bullet for each of `permissions`: what the plug-in may do, in plain words.
    #[must_use]
    pub fn permissions(mut self, permissions: impl IntoIterator<Item = PromptText>) -> Self {
        self.push(permissions.into_iter().map(|line| format!("• {}", line.0)).collect());
        self
    }

    /// An automation client asked for the install: OK stays disabled, and `note` says how the person installs the plug-in.
    #[must_use]
    pub fn asked_by_automation(mut self, note: impl Into<String>) -> Self {
        self.automation = Some(note.into());
        self
    }

    /// Whether an automation client pressed OK since the last call. The question is still open.
    pub fn take_refused(&mut self) -> bool {
        std::mem::take(&mut self.refused)
    }

    fn push(&mut self, lines: Vec<String>) {
        if !lines.is_empty() {
            self.paragraphs.push(lines.join("\n"));
        }
    }
}

impl StackDialog for InstallPrompt {
    type Result = ();

    fn id(&self) -> DialogId {
        self.id
    }

    fn key(&self) -> Option<&str> {
        Some(AUTOMATION)
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let words = Env::of(ui).words::<CommonWords>();
        let mut prompt = Prompt::new(self.title.clone(), self.question.clone()).automation_key(AUTOMATION);
        for paragraph in self.paragraphs.iter().chain(&self.automation) {
            prompt = prompt.paragraph(paragraph.clone());
        }
        let injected = WindowHost::of(ui.ctx()).injected_pass();
        // `Other` and not `Accept`: Enter gives an accepting answer whatever has the focus.
        let ok = FooterButton::new(words.ok.clone(), DialogRole::Other).enabled(self.automation.is_none());
        let shown =
            prompt.answers([ok.armed_after(ARMED_AFTER).stays_open(injected), FooterButton::new(words.cancel.clone(), DialogRole::Cancel)]).show(ui);
        match shown.picked {
            Some(0) if injected => {
                self.refused = true;
                None
            }
            Some(0) => Some(DialogResult::Ok(())),
            Some(_) => Some(DialogResult::Cancel),
            None => None,
        }
    }
}
