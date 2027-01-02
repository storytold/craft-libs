//! `Alert` (24.4): a notice with one OK answer, a configuration of `Prompt`.

use super::host::{DialogResult, StackDialog};
use super::prompt::{Prompt, Reply, buttons};
use super::stack::{DialogId, DialogStack, dialog_id};
use crate::contract::{Bind, NoValue, Outcome};
use crate::display::IconExtent;
use crate::runtime::env::{Env, Label, WordTemplate};
use crate::runtime::overlay::CloseReason;
use crate::runtime::words::CommonWords;
use crate::sections::DialogRole;
use craft_behavior::IconId;
use craft_theme::variant::Tone;
use egui::{Context, Response, Ui};
use serde_json::{Value, json};

/// What an alert reports: its response and how it closed in this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct AlertOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the alert closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
}

impl Outcome for AlertOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A modal notice with one OK button. By default, OK, Enter, Escape and the close action dismiss it.
///
/// The node has the alert-dialog role and the message as its description. The open state is the `opened` binding,
/// else the alert's own, which starts open.
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct Alert<'a> {
    title: Label,
    message: Label,
    /// The label of the OK button; "OK" in the language of the scope without it.
    #[prop(into)]
    ok_label: Option<Label>,
    /// A decorative catalog icon beside the message.
    #[prop]
    icon: Option<IconId>,
    /// The colour of the message icon. Defaults to the accent tone.
    #[prop]
    icon_tone: Tone,
    /// The message icon's side: the icon side of the scope's control size by default, or `IconExtent::Message` for a
    /// large warning beside the message.
    #[prop]
    icon_size: IconExtent,
    /// Enter and Escape dismiss the alert only when fresh and unmodified; a held key or a modified one leaves it
    /// open. A click on OK and Space on the focused OK button answer as usual. Off by default.
    #[prop]
    plain_dismissal_keys: bool,
    tone: Option<(Tone, Label)>,
    details: Option<(Label, Label)>,
    /// Whether Escape dismisses the alert. On by default.
    #[prop]
    close_on_escape: bool,
    /// Whether the alert offers a title-bar close button when the app's look allows it. On by default.
    #[prop]
    show_close_button: bool,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
}

impl<'a> Alert<'a> {
    /// An alert titled `title` with `message` and one OK button.
    pub fn new(title: impl Into<Label>, message: impl Into<Label>) -> Self {
        Alert {
            title: title.into(),
            message: message.into(),
            ok_label: None,
            icon: None,
            icon_tone: Tone::Accent,
            icon_size: IconExtent::Control,
            plain_dismissal_keys: false,
            tone: None,
            details: None,
            close_on_escape: true,
            show_close_button: true,
            open: None,
        }
    }

    /// A line under the message in the colour of `tone`, with the tone's icon.
    #[must_use]
    pub fn tone(mut self, tone: Tone, text: impl Into<Label>) -> Self {
        self.tone = Some((tone, text.into()));
        self
    }

    /// A collapsible section under the message; `label` names its header ("Details").
    #[must_use]
    pub fn details(mut self, label: impl Into<Label>, text: impl Into<Label>) -> Self {
        self.details = Some((label.into(), text.into()));
        self
    }

    /// The alert that reports a typed value clamped to its range, worded by the text family's range sentences: the
    /// whole-number one when `alert.whole`, the value one when it has a unit, else the number one.
    /// The ends are written at the field's own decimals and carry its unit: a unit label through the `range_end`
    /// sentence, a unit kind through the scope's unit template.
    pub fn range(title: impl Into<Label>, alert: &crate::text::RangeAlert, env: &Env) -> Alert<'static> {
        let words = env.words::<crate::text::TextWords>();
        let sentences = [&words.range_integer, &words.range_value, &words.range_number];
        Alert::new(title, range_sentence(alert, env, sentences))
    }

    /// The alert that reports an emptied field given its previous value back ("Invalid numeric entry. ... Previous
    /// value inserted."), worded and written as [`Alert::range`] words its range.
    pub fn invalid_entry(title: impl Into<Label>, alert: &crate::text::RangeAlert, env: &Env) -> Alert<'static> {
        let words = env.words::<crate::text::TextWords>();
        let sentences = [&words.invalid_integer, &words.invalid_value, &words.invalid_number];
        Alert::new(title, range_sentence(alert, env, sentences))
    }

    /// The alert that reports an invalid entry the field replaced with the closest value it takes, as a typed fraction
    /// cut to its whole number ("Invalid numeric entry. ... Closest value inserted."), worded and written as
    /// [`Alert::range`] words its range.
    pub fn invalid_closest(title: impl Into<Label>, alert: &crate::text::RangeAlert, env: &Env) -> Alert<'static> {
        let words = env.words::<crate::text::TextWords>();
        let sentences = [&words.invalid_closest_integer, &words.invalid_closest_value, &words.invalid_closest_number];
        Alert::new(title, range_sentence(alert, env, sentences))
    }

    /// The alert that reports an entry a strict field refused, the field keeping the number in front of the fault
    /// ("Invalid numeric entry. A number between ... is required. Restored last valid value."), its range worded and
    /// written as [`Alert::range`] writes it.
    pub fn restored(title: impl Into<Label>, alert: &crate::text::RangeAlert, env: &Env) -> Alert<'static> {
        let words = env.words::<crate::text::TextWords>();
        Alert::new(title, range_sentence(alert, env, [&words.restored_number; 3]))
    }

    /// Shows the alert.
    pub fn show(self, ui: &mut Ui) -> AlertOutput {
        let (content, open) = self.split();
        let mut prompt = content.prompt(&Env::of(ui));
        if let Some(open) = open {
            prompt = prompt.opened(open);
        }
        let shown = prompt.show(ui);
        AlertOutput { response: shown.response, closed: shown.closed }
    }

    /// What the alert shows, and its open state.
    fn split(self) -> (AlertContent, Option<Bind<'a, bool>>) {
        let Alert {
            title,
            message,
            ok_label,
            icon,
            icon_tone,
            icon_size,
            plain_dismissal_keys,
            tone,
            details,
            close_on_escape,
            show_close_button,
            open,
        } = self;
        (
            AlertContent {
                title,
                message,
                ok_label,
                icon,
                icon_tone,
                icon_size,
                plain_dismissal_keys,
                tone,
                details,
                close_on_escape,
                show_close_button,
            },
            open,
        )
    }
}

/// `alert`'s range in the sentence of `sentences` (whole number, value with a unit, number) that fits it.
fn range_sentence(alert: &crate::text::RangeAlert, env: &Env, sentences: [&WordTemplate; 3]) -> String {
    let words = env.words::<crate::text::TextWords>();
    let units = env.units();
    let unit = alert.unit.as_ref().map(|unit| env.view().resolve(unit));
    let end = |n: f64| match (&unit, alert.unit_kind) {
        (Some(unit), _) => {
            let number = units.number(n, alert.decimals.clone());
            words.range_end.fill(&[("n", number.as_str()), ("unit", unit.as_str())])
        }
        (None, Some(kind)) => units.text(kind, n, alert.decimals.clone()),
        (None, None) => units.number(n, alert.decimals.clone()),
    };
    let (low, high) = (end(*alert.range.start()), end(*alert.range.end()));
    let [whole, value, number] = sentences;
    let sentence = if alert.whole {
        whole
    } else if unit.is_some() || alert.unit_kind.is_some() {
        value
    } else {
        number
    };
    sentence.fill(&[("low", low.as_str()), ("high", high.as_str())])
}

/// What an alert shows, without its open state.
struct AlertContent {
    title: Label,
    message: Label,
    ok_label: Option<Label>,
    icon: Option<IconId>,
    icon_tone: Tone,
    icon_size: IconExtent,
    plain_dismissal_keys: bool,
    tone: Option<(Tone, Label)>,
    details: Option<(Label, Label)>,
    close_on_escape: bool,
    show_close_button: bool,
}

impl AlertContent {
    /// The prompt the alert shows.
    fn prompt<'p>(&self, env: &Env) -> Prompt<'p> {
        let ok = self.ok_label.clone().unwrap_or_else(|| env.words::<CommonWords>().ok.clone());
        let mut prompt = Prompt::new(self.title.clone(), self.message.clone())
            .alert()
            .close_on_escape(self.close_on_escape)
            .show_close_button(self.show_close_button)
            .answers(
                buttons(env, vec![Reply::plain(ok, DialogRole::Accept)])
                    .into_iter()
                    .map(|button| button.plain_dismissal_keys(self.plain_dismissal_keys)),
            );
        if let Some(icon) = &self.icon {
            prompt = prompt.icon(icon.clone()).icon_tone(self.icon_tone).icon_size(self.icon_size);
        }
        if let Some((tone, text)) = &self.tone {
            prompt = prompt.tone(*tone, text.clone());
        }
        if let Some((label, text)) = &self.details {
            prompt = prompt.details(label.clone(), text.clone());
        }
        prompt
    }
}

/// An [`Alert`] on the [`DialogHost`](super::DialogHost): it answers `Ok(())` when it closes, however it closed. One
/// alert is open at a time: a second one opened replaces the first.
///
/// ```ignore
/// host.open(HostedAlert::new(Alert::new("Could not open", "The file is damaged.")));
/// ```
pub struct HostedAlert {
    content: AlertContent,
    open: bool,
    #[cfg(feature = "testing")]
    facts: crate::testing::StoryOutput,
}

impl HostedAlert {
    /// `alert` on the host; its own `opened` binding is not used.
    pub fn new(alert: Alert<'_>) -> Self {
        HostedAlert {
            content: alert.split().0,
            open: true,
            #[cfg(feature = "testing")]
            facts: crate::testing::StoryOutput::default(),
        }
    }
}

/// The key of a hosted alert.
const ALERT_KEY: &str = "alert";

impl StackDialog for HostedAlert {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(ALERT_KEY)
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = self.content.prompt(&Env::of(ui)).opened(Bind::bound(&mut self.open)).show(ui);
        #[cfg(feature = "testing")]
        {
            self.facts = crate::contract::Outcome::story_facts(&shown);
        }
        shown.closed.map(|_| DialogResult::Ok(()))
    }

    /// An alert's one answer is OK, so a programmatic OK always closes it.
    fn confirm(&mut self, _: &Context) -> Option<()> {
        Some(())
    }

    /// `message`: the text the alert tells.
    fn json_fields(&self) -> Option<Value> {
        Some(json!({ "message": self.content.message.as_str() }))
    }

    fn key(&self) -> Option<&str> {
        Some(ALERT_KEY)
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.facts.clone()
    }
}
