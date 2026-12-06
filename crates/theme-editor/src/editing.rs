//! What every editing panel shares: the layer its edits go to, the edits it sends the session, the refusal of an
//! edit the session could not take, and why a session takes no edits.

use crate::document::ThemeCommands;
use crate::session::{SessionEdit, ThemeSource};
use craft_behavior::{EditEvent, EditEvents};
use craft_color_ui::ui::PickedColor;
use craft_theme::edit::{Edit, Key, PinSlot};
use craft_theme::format::FormatErrors;
use craft_theme::variant::Tone;
use craft_theme::{AppId, Appearance, Contrast, Mode, Rgba, ThemeDef};
use craft_ui::contract::{Pattern, PlainData, Show as _};
use craft_ui::display::{Shade, Text};
use craft_ui::form::Help;
use craft_ui::notices::{Notice, NoticeAction};
use craft_ui::style::TypeRole;
use egui::Ui;

/// An edit a session refused ([`ThemeSession::refused`](crate::ThemeSession::refused)): the value it would have
/// written, and why the result is not a valid theme. The panel showing that value shows the first error at its field.
#[derive(Clone, Debug, PartialEq, PlainData)]
#[non_exhaustive]
pub struct Refusal {
    /// The value the edit would have written.
    pub key: Key,
    /// What [`ThemeDef::validate`] reports for the result.
    pub errors: FormatErrors,
}

/// The help line of a field showing the values `shows` accepts: the first error of `refused` when it is about one of
/// them.
pub(crate) fn refusal_help(refused: Option<&Refusal>, shows: impl Fn(&Key) -> bool) -> Option<Help> {
    let refused = refused.filter(|refused| shows(&refused.key))?;
    let first = refused.errors.0.first()?;
    Some(Help::Status(Tone::Bad, first.message().into()))
}

/// Why a session takes no edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum ReadOnly {
    /// A built-in theme: it is duplicated before it is edited.
    Builtin,
    /// A library theme whose file has not arrived yet.
    Unloaded,
}

impl ReadOnly {
    /// Why a session from `source` takes no edits; `None` for an editable one.
    pub fn of(source: &ThemeSource) -> Option<ReadOnly> {
        match source {
            ThemeSource::Builtin => Some(ReadOnly::Builtin),
            ThemeSource::Unloaded => Some(ReadOnly::Unloaded),
            ThemeSource::Library { .. } | ThemeSource::File { .. } => None,
        }
    }

    /// The notice a panel shows above its read-only fields.
    pub fn notice(self) -> &'static str {
        match self {
            ReadOnly::Builtin => "Built-in themes are read-only. Duplicate it to edit.",
            ReadOnly::Unloaded => "Loading the theme file…",
        }
    }
}

/// The layer the panels' edits write: the mode shown, which a one-mode theme fixes, and the pin map of the contrast
/// and app shown.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub struct EditLayer {
    /// The mode edits write: the theme's variant for the appearance's mode.
    pub mode: Mode,
    /// The pin map edits write.
    pub slot: PinSlot,
}

impl EditLayer {
    /// The layer of `theme` shown in `appearance` with the pins of `app`: High contrast writes the high-contrast pins.
    pub fn of(theme: &ThemeDef, appearance: Appearance, app: Option<&AppId>) -> EditLayer {
        EditLayer {
            mode: theme.variants.mode_for(appearance.mode),
            slot: PinSlot { app: app.cloned(), high_contrast: appearance.contrast == Contrast::High },
        }
    }

    /// The layer in words: "Dark, High contrast, photocraft".
    pub fn words(&self) -> String {
        let mut words = if self.mode == Mode::Light { "Light" } else { "Dark" }.to_owned();
        if self.slot.high_contrast {
            words.push_str(", High contrast");
        }
        if let Some(app) = &self.slot.app {
            words.push_str(", ");
            words.push_str(app.as_str());
        }
        words
    }
}

/// The session edits of a control's `events`: a gesture's steps under `label`, each value made an edit by `edit`. A
/// value `edit` makes nothing of (a cleared number) sends nothing. A commit sends its value as the gesture's last
/// proposal first, since the events fold the last update into the commit.
pub(crate) fn session_edits<T>(events: &EditEvents<T>, label: &str, edit: impl Fn(&T) -> Option<Edit>) -> Vec<SessionEdit> {
    let mut out = Vec::new();
    for event in events.iter() {
        match event {
            EditEvent::Begin { id, .. } => out.push(SessionEdit::begin(*id, label)),
            EditEvent::Update { id, value, .. } => out.extend(edit(value).map(|edit| SessionEdit::update(*id, edit))),
            EditEvent::Commit { id, after, .. } => {
                out.extend(edit(after).map(|edit| SessionEdit::update(*id, edit)));
                out.push(SessionEdit::commit(*id));
            }
            EditEvent::Cancel { id, reason, .. } => out.push(SessionEdit::cancel(*id, *reason)),
            EditEvent::Set { after, .. } => out.extend(edit(after).map(|edit| SessionEdit::set(edit, label))),
            _ => {}
        }
    }
    out
}

/// The colour a colour popover over a theme colour binds, held in the popover's container memory: the picker's own
/// colour while its 8-bit sRGB is the theme's, so the model values it edits stay with it and a running gesture sees
/// its proposal echoed back (the theme keeps 8 bits a channel), else the theme's colour.
#[derive(Clone, Default)]
pub(crate) struct HeldColor(Option<PickedColor>);

impl HeldColor {
    /// The binding's place for the theme colour `shown`.
    pub(crate) fn of(&mut self, shown: Rgba) -> &mut PickedColor {
        let held = self.0.get_or_insert_with(|| PickedColor::rgb(shown.into()));
        if Rgba::from(held.color) != shown {
            *held = PickedColor::rgb(shown.into());
        }
        held
    }
}

/// The session edits of a colour control's `events`, each colour made an edit by `edit`.
pub(crate) fn color_edits(events: &EditEvents<PickedColor>, label: &str, edit: impl Fn(Rgba) -> Edit) -> Vec<SessionEdit> {
    session_edits(events, label, |picked| Some(edit(Rgba::from(picked.color))))
}

/// The head of an editing panel: the layer its edits go to and, for a session that takes none, why; a built-in theme's
/// notice offers Duplicate.
#[derive(Pattern)]
pub(crate) struct LayerHeader<'a> {
    layer: &'a EditLayer,
    read_only: Option<ReadOnly>,
}

impl<'a> LayerHeader<'a> {
    /// The head over `layer`, read-only for `read_only`.
    pub(crate) fn new(layer: &'a EditLayer, read_only: Option<ReadOnly>) -> Self {
        LayerHeader { layer, read_only }
    }

    /// Shows the layer line and the read-only notice.
    pub(crate) fn show(self, ui: &mut Ui) {
        let LayerHeader { layer, read_only } = self;
        Text::new(format!("Edits apply to {}", layer.words())).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        read_only_notice(ui, read_only);
    }
}

/// Why a session takes no edits, as a notice; a built-in theme's offers Duplicate. Nothing for an editable session.
pub(crate) fn read_only_notice(ui: &mut Ui, read_only: Option<ReadOnly>) {
    match read_only {
        Some(ReadOnly::Builtin) => {
            Notice::new(Tone::Info, ReadOnly::Builtin.notice()).action(NoticeAction::command(ThemeCommands::Duplicate)).show(ui);
        }
        Some(read_only) => {
            Notice::new(Tone::Info, read_only.notice()).show(ui);
        }
        None => {}
    }
}
