//! The members of a status `Bar` beside `StatusReadout`: the status message and a background task's progress.

use crate::buttons::{IconButton, Link};
use crate::contract::{Outcome as _, Props as _, Show as _, TooltipSpec};
use crate::display::{Divider, Elide, Progress, Shade, Text};
use crate::primitives::Wrap;
use crate::runtime::commands::CommandRef;
use crate::runtime::env::{Env, Label};
use crate::style::TypeRole;
use crate::text::SelectableText;
use craft_behavior::IconId;
use craft_theme::variant::Tone;
use egui::{Response, Ui};
use std::time::Duration;

craft_ui::words! {
    /// The words of a status bar's task progress.
    struct StatusWords {
        /// The time a task still needs: `{time}` is `1:29:55` or `0:01`.
        time_left: template "bars.statusTimeLeft" = "{time} left";
    }
}

/// The longest time left whose clock the time-left text reserves room for, in seconds: `99:59:59`.
const LONGEST_LEFT: u64 = 100 * 3600 - 1;

/// How a status bar's message reads app-wide. An app sets it once at its root (`RootEnv::values`); the message reads
/// it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum StatusMessageLook {
    /// In the body type, a neutral message in the faint ink.
    #[default]
    Body,
    /// FilmCraft's: in the caption type, a neutral message in the muted ink, quieter than the panels over the bar; a
    /// message that is no link can be selected and copied.
    Caption,
}

impl StatusMessageLook {
    /// The type the message reads in.
    fn role(self) -> TypeRole {
        match self {
            Self::Body => TypeRole::Body,
            Self::Caption => TypeRole::Caption,
        }
    }

    /// The shade a neutral message reads in.
    fn shade(self) -> Shade {
        match self {
            Self::Body => Shade::Faint,
            Self::Caption => Shade::Muted,
        }
    }
}

/// A message for the status bar and its tone. A component with something to say in the status bar reports this in
/// its output; the host keeps the newest one and shows it as the last member of its status bar's body.
#[derive(Clone, Debug, PartialEq, crate::contract::Pattern, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct StatusMessage {
    /// The message.
    pub text: Label,
    /// The tone it reads in; `Neutral` reads in the ink of the app's [`StatusMessageLook`] (faint by default).
    pub tone: Tone,
    /// The command a click on the message runs; the message then shows as a link.
    pub command: Option<CommandRef>,
    /// The tooltip the message shows.
    pub tooltip: Option<Label>,
    /// The automation key of the message's text or link.
    pub automation_key: Option<std::sync::Arc<str>>,
}

impl StatusMessage {
    /// A neutral message of `text`.
    pub fn new(text: impl Into<Label>) -> Self {
        StatusMessage { text: text.into(), tone: Tone::Neutral, command: None, tooltip: None, automation_key: None }
    }

    /// Keys the message's text, or its link, under `key`.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Sets the tone the message reads in.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Makes the message a link that runs `command` on a click, Enter or Space.
    #[must_use]
    pub fn command(mut self, command: impl Into<CommandRef>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// Sets the tooltip the message shows.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<Label>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Shows the message after a rule (none when it starts the bar): in the type and ink of the app's
    /// [`StatusMessageLook`], or in the colour of its tone, on one line that ends in an ellipsis when it does not fit and
    /// then shows whole in a tooltip. With the `Caption` look, a message that is no link can be selected and copied whole,
    /// so a path or an error reaches another app. The status bar's live region announces it. An empty message shows nothing, its rule
    /// included.
    pub fn show(&self, ui: &mut Ui) -> Option<Response> {
        if self.text.as_str().is_empty() {
            return None;
        }
        Divider::vertical().show(ui);
        let look = Env::of(ui).get::<StatusMessageLook>();
        if let Some(command) = &self.command {
            // The underline keeps colour from being the only cue that the message is a link.
            let mut link = Link::new(self.text.clone()).role(look.role()).wrap(Wrap::Elide).command(command.clone());
            if self.tone != Tone::Neutral {
                link = link.tone(self.tone);
            }
            if let Some(tooltip) = &self.tooltip {
                link = link.tooltip(TooltipSpec::new(tooltip.clone()));
            }
            if let Some(key) = &self.automation_key {
                link = link.automation_key(key.to_string());
            }
            return Some(link.show(ui).response().clone());
        }
        if look == StatusMessageLook::Body {
            let text = Text::new(self.text.clone()).role(look.role()).elide(Elide::End);
            let text = if self.tone == Tone::Neutral { text.shade(look.shade()) } else { text.tone(self.tone) };
            let text = match &self.tooltip {
                Some(tooltip) => text.tooltip(TooltipSpec::new(tooltip.clone())),
                None => text,
            };
            let text = match &self.automation_key {
                Some(key) => text.automation_key(key.to_string()),
                None => text,
            };
            return Some(text.show(ui));
        }
        let shown = Env::of(ui).view().resolve(&self.text);
        // The message names its node: it is the only label the text has.
        let text = SelectableText::new(self.text.clone(), shown.as_str()).role(look.role()).elide(Elide::End);
        let text = if self.tone == Tone::Neutral { text.shade(look.shade()) } else { text.tone(self.tone) };
        let text = match &self.tooltip {
            Some(tooltip) => text.tooltip(TooltipSpec::new(tooltip.clone())),
            None => text,
        };
        let text = match &self.automation_key {
            Some(key) => text.automation_key(key.to_string()),
            None => text,
        };
        Some(text.show(ui))
    }
}

/// How a [`StatusProgress`] arranges its words around its bar. An app sets it once at its root (`RootEnv::values`);
/// the default is `Bar`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum StatusProgressLayout {
    /// The name, then the bar, then the percentage and the time left after it.
    #[default]
    Bar,
    /// The name, the percentage and the time left as one caption before the bar ("Exporting… 40%"): FilmCraft's job
    /// status.
    Caption,
}

/// What a task's progress reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct StatusProgressOutput {
    /// The progress bar's response.
    pub response: Response,
    /// The cancel button was clicked this pass.
    pub cancelled: bool,
}

/// A background task's progress, for a status bar's trailing group: the task's name, a progress bar that moves a
/// segment while the extent is unknown, the percentage, the time left when the task estimates it, and an optional
/// cancel button. The progress bar is named by the task and reports the fraction as its value.
#[derive(crate::contract::Pattern, crate::contract::MemoProps)]
pub struct StatusProgress {
    label: Label,
    fraction: Option<f32>,
    /// The task estimates the time it needs: the time-left text keeps its room, shown or not.
    estimates: bool,
    /// The time left, `None` while the task has no estimate yet.
    left: Option<Duration>,
    cancel: Option<Label>,
    refused: Option<Label>,
    automation_key: Option<std::sync::Arc<str>>,
}

impl StatusProgress {
    /// A task named `label`, `fraction` done between 0 and 1, or `None` while it has reported nothing.
    pub fn new(label: impl Into<Label>, fraction: Option<f32>) -> Self {
        StatusProgress { label: label.into(), fraction, estimates: false, left: None, cancel: None, refused: None, automation_key: None }
    }

    /// Keys the task's parts under `key`: the progress bar `<key>.progress` and the cancel button `<key>.cancel`.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Adds a cancel button named `label`.
    #[must_use]
    pub fn cancel(mut self, label: impl Into<Label>) -> Self {
        self.cancel = Some(label.into());
        self
    }

    /// Shows the cancel button disabled, with `reason` as the tooltip that says why the task cannot be cancelled.
    #[must_use]
    pub fn cancel_refused(mut self, reason: impl Into<Label>) -> Self {
        self.refused = Some(reason.into());
        self
    }

    /// The time left, shown after the percentage; `None` while the task has no estimate. The percentage and the time
    /// keep the room of the widest percentage and the longest time a task shows, so the start stays put while the
    /// digits change.
    #[must_use]
    pub fn remaining(mut self, left: Option<Duration>) -> Self {
        self.estimates = true;
        self.left = left;
        self
    }

    /// Shows the name and the bar, the percentage, the time left and the cancel button, in reading order; under
    /// [`StatusProgressLayout::Caption`] the name, the percentage and the time read as one caption before the bar.
    pub fn show(self, ui: &mut Ui) -> StatusProgressOutput {
        let env = Env::of(ui);
        let layout = env.get::<StatusProgressLayout>();
        let fraction = self.fraction;
        let percent = |fraction: f32| env.format().percent(f64::from(Progress::clamped(fraction)), 0);
        let words = env.words::<StatusWords>();
        let clock = |seconds: u64| words.time_left.fill(&[("time", env.format().clock(Duration::from_secs(seconds)).as_str())]);
        // A part second still to go reads as a whole one: the clock never shows 0:00 for a task that runs.
        let seconds = self.left.map(|left| left.as_secs().saturating_add(u64::from(left.subsec_nanos() > 0)));
        // The room is the longest clock's (`99:59:59`), not the widest of the shown unit, so a time that drops from
        // hours to minutes keeps the start where it was.
        let (time, time_room) = if self.estimates {
            (seconds.map(clock).unwrap_or_default(), clock(seconds.map_or(LONGEST_LEFT, |seconds| seconds.max(LONGEST_LEFT))))
        } else {
            (String::new(), String::new())
        };
        if layout == StatusProgressLayout::Caption {
            // One caption, its room the widest it says (100 % and the longest time), so the bar stays put.
            let name = self.label.resolved(&env.words);
            let join = |percent: Option<String>, time: &str| {
                [name.as_str(), percent.as_deref().unwrap_or_default(), time]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let shown = join(fraction.map(percent), &time);
            let room = join(fraction.map(|_| percent(1.0)), &time_room);
            Text::new(shown).shade(Shade::Muted).sample(room).show(ui);
        } else {
            Text::new(self.label.clone()).shade(Shade::Muted).show(ui);
        }
        let bar = match fraction {
            Some(fraction) => Progress::new(fraction),
            None => Progress::indeterminate(),
        };
        let key = self.automation_key;
        let part = |part: &str| key.as_ref().map(|key| format!("{key}.{part}"));
        let bar = bar.label(self.label);
        let bar = match part("progress") {
            Some(key) => bar.automation_key(key),
            None => bar,
        };
        let response = bar.show(ui);
        if layout == StatusProgressLayout::Bar {
            if let Some(fraction) = fraction {
                let text = Text::new(percent(fraction)).role(TypeRole::Mono).shade(Shade::Muted);
                let text = if self.estimates { text.sample(percent(1.0)) } else { text };
                text.show(ui);
            }
            if self.estimates {
                Text::new(time).role(TypeRole::Mono).shade(Shade::Muted).sample(time_room).show(ui);
            }
        }
        let (cancel, refused) = (self.cancel, self.refused);
        let cancelled = cancel.is_some_and(|label| {
            let button = IconButton::new(IconId::new("close")).label(label.clone());
            // A disabled button with a reason stays focusable, so the reason is reachable without a pointer.
            let button = match refused {
                Some(reason) => button.tooltip(TooltipSpec::new(label).disabled_text(reason)).enabled(false),
                None => button,
            };
            let button = match part("cancel") {
                Some(key) => button.automation_key(key),
                None => button,
            };
            crate::contract::clicked(&button.show(ui))
        });
        StatusProgressOutput { response, cancelled }
    }
}
