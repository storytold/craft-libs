//! The Changes panel: every difference between the saved theme and the draft, each with a Revert, and the set of
//! tokens the diff touches, which the token browser marks.

use super::words::{change_words, value_color, value_text};
use craft_theme::edit::{Change, Key, Value, diff};
use craft_theme::variant::Tone;
use craft_theme::{ColorToken, Srgba, ThemeDef, ThemeId};
use craft_ui::buttons::Button;
use craft_ui::choice::Swatch;
use craft_ui::contract::{Gap, MemoProps, Pattern, Props, Scroll, Show as _, ShowContainer as _, Tracked, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::form::Field;
use craft_ui::notices::Notice;
use craft_ui::style::TypeRole;
use egui::{Context, Id, Ui};
use std::collections::HashSet;
use std::sync::Arc;

use super::editing::{ReadOnly, Refusal, refusal_help};
use super::session::SessionEdit;

/// The two themes the diff reads: the committed draft and the saved theme, both tracked, so a view or a derived value
/// keyed on it follows each of them and not a drag's live value.
#[derive(Clone, Copy, MemoProps)]
pub(crate) struct ChangesSubject<'a> {
    pub(crate) draft: &'a Tracked<Arc<ThemeDef>>,
    pub(crate) saved: &'a Tracked<Arc<ThemeDef>>,
}

/// The id the diff is derived under: one for the panel and the browser, so they share one build.
fn changes_id() -> Id {
    Id::NULL.with("craft-theme-editor.changes")
}

/// The differences between the saved theme and the draft, built once per pair of values and shared by every view that
/// asks for it.
pub(crate) fn changes(ctx: &Context, subject: &ChangesSubject<'_>) -> Arc<Vec<Change>> {
    craft_ui::runtime::derived::derived(ctx, changes_id(), subject, || diff(subject.saved, subject.draft))
}

/// The colour tokens a pin of `changes` touches, in any slot or mode.
pub(crate) fn changed_tokens(changes: &[Change]) -> HashSet<ColorToken> {
    changes
        .iter()
        .filter_map(|change| match &change.key {
            Key::Pin(_, _, token) => Some(*token),
            _ => None,
        })
        .collect()
}

/// The list of changes: the key in words, the saved and the draft value (a colour as a chip with its hex) and Revert on
/// each row, and Revert all over them. Reverts come back as session edits. A refused revert shows its first error at the
/// row of its key.
#[derive(Pattern, Props)]
pub struct Changes<'a> {
    changes: &'a [Change],
    theme: &'a ThemeId,
    /// Why the session takes no edits: the buttons show disabled, under the reason.
    #[prop]
    read_only: Option<ReadOnly>,
    /// The last refused edit: its first error shows at the row of its key.
    #[prop]
    refused: Option<&'a Refusal>,
}

impl<'a> Changes<'a> {
    /// The panel over `changes`, the differences in the session of `theme`.
    pub fn new(changes: &'a [Change], theme: &'a ThemeId) -> Self {
        Changes { changes, theme, read_only: None, refused: None }
    }

    /// Shows the panel across the room offered, scrolling. The edits the user made in this pass.
    pub fn show(self, ui: &mut Ui) -> Vec<SessionEdit> {
        let Changes { changes, theme, read_only, refused } = self;
        let mut out = Vec::new();
        let enabled = read_only.is_none();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            if let Some(why) = read_only {
                Notice::new(Tone::Info, why.notice()).show(ui);
            }
            let line = match changes.len() {
                0 => "No changes".to_owned(),
                1 => "1 change from the saved theme".to_owned(),
                n => format!("{n} changes from the saved theme"),
            };
            Text::new(line).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            if clicked(&Button::new("Revert all").enabled(enabled && !changes.is_empty()).show(ui)) {
                out.push(SessionEdit::revert_all("Revert all changes"));
            }
            for (at, change) in changes.iter().enumerate() {
                change_row(ui, at, change, enabled, refused, theme, &mut out);
            }
        });
        out
    }
}

/// One change as a field named by its key in words: `saved to draft`, Revert, and the refusal of a revert that was not
/// valid as its help line.
fn change_row(ui: &mut Ui, at: usize, change: &Change, enabled: bool, refused: Option<&Refusal>, theme: &ThemeId, out: &mut Vec<SessionEdit>) {
    let words = change_words(change);
    let mut field = Field::new(words.clone());
    if let Some(help) = refusal_help(refused, theme, |key| *key == change.key) {
        field = field.help(help);
    }
    field.show(ui, |ui, _| {
        Row::new().wrap(true).show(ui, |ui, _| {
            value(ui, (at, 0), &format!("{words}, saved"), change.saved.as_ref());
            Text::new("to").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            value(ui, (at, 1), &format!("{words}, draft"), change.draft.as_ref());
            let revert = Button::new(format!("Revert {words}")).painted("Revert").id_salt(at).enabled(enabled).show(ui);
            if clicked(&revert) {
                out.push(SessionEdit::revert(change.clone(), format!("Revert {words}")));
            }
        });
    });
}

/// A value: its colour chip when it is a colour, and its text.
fn value(ui: &mut Ui, salt: (usize, u8), name: &str, value: Option<&Value>) {
    if let Some(color) = value_color(value) {
        Swatch::new(name.to_owned(), Srgba::from(color)).id_salt(salt).show(ui);
    }
    Text::new(value_text(value)).show(ui);
}
