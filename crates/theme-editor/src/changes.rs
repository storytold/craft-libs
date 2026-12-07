//! The Changes panel: every difference between the saved theme and the draft, and between the saved version of each
//! companion the theme names (its icon pack and app-icon set) and its draft, each with a Revert, and the set of tokens
//! the diff touches, which the token browser marks.

use super::words::{change_code, value_color, value_text};
use craft_behavior::IconId;
use craft_theme::app_icons::{self, AppIconSetDef, AppIconsChange, Drawing};
use craft_theme::edit::{Change, Key, ShapeField, Value, diff};
use craft_theme::icon_pack::{self, IconPackDef, PackChange};
use craft_theme::variant::Tone;
use craft_theme::{ColorToken, Srgba, ThemeDef};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Segmented;
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, Entry, Gap, MemoProps, Pattern, PlainData, Props, Scroll, Show as _, ShowContainer as _, Tracked, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::Menu;
use craft_ui::notices::Notice;
use craft_ui::style::TypeRole;
use egui::{Context, Id, Ui};
use std::collections::HashSet;
use std::sync::Arc;

use super::editing::{ReadOnly, Refusal, refusal_help};
use super::selection::{Selection, ShapeKey};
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

/// The companions' drafts and saved versions, all tracked.
#[derive(Clone, Copy, MemoProps)]
pub(crate) struct CompanionChangesSubject<'a> {
    pub(crate) pack: &'a Tracked<Option<Arc<IconPackDef>>>,
    pub(crate) pack_saved: &'a Tracked<Option<Arc<IconPackDef>>>,
    pub(crate) icons: &'a Tracked<Option<Arc<AppIconSetDef>>>,
    pub(crate) icons_saved: &'a Tracked<Option<Arc<AppIconSetDef>>>,
}

/// One difference in a companion: what changed, the saved value and the draft value in words, and the edit that
/// reverts it.
#[derive(Clone, Debug)]
pub struct CompanionRow {
    group: &'static str,
    words: String,
    saved: String,
    draft: String,
    revert: SessionEdit,
}

/// The differences between each companion's saved version and its draft, pack first, built once per set of values.
pub(crate) fn companion_changes(ctx: &Context, subject: &CompanionChangesSubject<'_>) -> Arc<Vec<CompanionRow>> {
    craft_ui::runtime::derived::derived(ctx, Id::NULL.with("craft-theme-editor.companion-changes"), subject, || {
        let mut rows = Vec::new();
        if let (Some(saved), Some(draft)) = (&**subject.pack_saved, &**subject.pack) {
            rows.extend(icon_pack::diff(saved, draft).iter().map(pack_row));
        }
        if let (Some(saved), Some(draft)) = (&**subject.icons_saved, &**subject.icons) {
            rows.extend(app_icons::diff(saved, draft).iter().map(app_icons_row));
        }
        rows
    })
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

/// What the Changes panel compares the draft with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::PlainData)]
#[non_exhaustive]
pub enum Since {
    /// The saved theme.
    #[default]
    Saved,
    /// The theme the draft is based on.
    Base,
}

/// The draft and the theme it is based on, both tracked.
#[derive(Clone, Copy, MemoProps)]
pub(crate) struct BaseSubject<'a> {
    pub(crate) draft: &'a Tracked<Arc<ThemeDef>>,
    pub(crate) base: &'a Tracked<Option<Arc<ThemeDef>>>,
}

/// The differences between the base and the draft, as reverting them would undo: a copy has its own name, author and
/// description, which are not changes since the base.
pub(crate) fn base_diff(base: &ThemeDef, draft: &ThemeDef) -> Vec<Change> {
    let mut changes = diff(base, draft);
    changes.retain(|change| !matches!(change.key, Key::Name | Key::Author | Key::Description));
    changes
}

/// The differences between the base and the draft, built once per pair of values; empty without a base.
pub(crate) fn base_changes(ctx: &Context, subject: &BaseSubject<'_>) -> Arc<Vec<Change>> {
    craft_ui::runtime::derived::derived(ctx, Id::NULL.with("craft-theme-editor.base-changes"), subject, || {
        subject.base.as_ref().map(|base| base_diff(base, subject.draft)).unwrap_or_default()
    })
}

/// What the Changes panel sent in one pass.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct ChangesOutput {
    /// The reverts, in order.
    pub edits: Vec<SessionEdit>,
    /// The comparison the user picked.
    pub since: Option<Since>,
    /// The selection a row's Show in Inspector asked for.
    pub select: Option<Selection>,
}

/// The list of changes grouped as Seeds, Roles, Shape, Apps, Icons and App icons: each as its code with the old and the
/// new value (a colour as a chip with its hex) and ↺ to revert it, and Revert all over them. Reverts come back as
/// session edits. A refused revert shows its first error at the row of its key.
#[derive(Pattern, Props)]
pub struct Changes<'a> {
    changes: &'a [Change],
    since: Since,
    base_name: Option<&'a str>,
    /// The differences in the companions the theme names.
    #[prop]
    companion_changes: &'a [CompanionRow],
    /// Why the session takes no edits: the buttons show disabled, under the reason.
    #[prop]
    read_only: Option<ReadOnly>,
    /// The last refused edit: its first error shows at the row of its key.
    #[prop]
    refused: Option<&'a Refusal>,
}

impl<'a> Changes<'a> {
    /// The panel over `changes`, the differences in a session, against `since`.
    pub fn new(changes: &'a [Change], since: Since) -> Self {
        Changes { changes, since, base_name: None, companion_changes: &[], read_only: None, refused: None }
    }

    /// The name of the theme the draft is based on, when it has a base to compare with.
    #[must_use]
    pub fn base_name(mut self, name: Option<&'a str>) -> Self {
        self.base_name = name;
        self
    }

    /// Shows the panel across the room offered, scrolling.
    pub fn show(self, ui: &mut Ui) -> ChangesOutput {
        let Changes { changes, since, base_name, companion_changes, read_only, refused } = self;
        let mut out = ChangesOutput::default();
        let enabled = read_only.is_none();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            if let Some(why) = read_only {
                Notice::new(Tone::Info, why.notice()).show(ui);
            }
            let mut picked = since;
            let base_label = base_name.map_or_else(|| "Since base".to_owned(), |name| format!("Since {name}"));
            let base_entry = Entry::new(Since::Base, base_label)
                .icon(IconId::new(crate::code::Mark::Base.icon_name()))
                .description("The differences between this draft and the theme it was copied from");
            let entries = [
                Entry::new(Since::Saved, "Since last save").icon(IconId::new("save")).description("The edits made since the theme was last saved"),
                if base_name.is_some() { base_entry } else { base_entry.disabled_reason("This theme isn't based on another theme") },
            ];
            Segmented::new("Since", Bind::bound(&mut picked), &entries).show(ui);
            if picked != since {
                out.since = Some(picked);
            }
            let count = changes.len() + companion_changes.len();
            if since == Since::Saved && clicked(&Button::new("Revert all").enabled(enabled && count > 0).show(ui)) {
                out.edits.push(SessionEdit::revert_all("Revert all changes"));
            }
            if since == Since::Base && clicked(&Button::new("Revert all").enabled(enabled && !changes.is_empty()).show(ui)) {
                out.edits.push(SessionEdit::revert_changes(changes.to_vec(), "Revert all changes since base"));
            }
            let summary = match (since, base_name) {
                (Since::Base, Some(name)) => match changes.len() {
                    0 => format!("No differences from {name}"),
                    1 => format!("1 difference from {name}"),
                    n => format!("{n} differences from {name}"),
                },
                _ => match count {
                    0 => "No changes since you last saved".to_owned(),
                    1 => "1 change since you last saved".to_owned(),
                    n => format!("{n} changes since you last saved"),
                },
            };
            Text::new(summary).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            for group in GROUPS {
                let rows: Vec<(usize, &Change)> = changes.iter().enumerate().filter(|(_, change)| group_of_change(&change.key) == *group).collect();
                let companions: Vec<(usize, &CompanionRow)> = companion_changes.iter().enumerate().filter(|(_, row)| row.group == *group).collect();
                if rows.is_empty() && companions.is_empty() {
                    continue;
                }
                Text::new(*group).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                for (at, change) in rows {
                    change_row(ui, at, change, enabled, refused, &mut out);
                }
                for (at, row) in companions {
                    companion_row(ui, changes.len() + at, row, enabled, &mut out.edits);
                }
            }
        });
        out
    }
}

/// The groups of the panel, in order.
const GROUPS: &[&str] = &["Theme", "Seeds", "Roles", "Shape", "Apps", "Icons", "App icons"];

/// The group a change is listed under.
fn group_of_change(key: &Key) -> &'static str {
    match key {
        Key::Name | Key::Author | Key::Description | Key::Variants | Key::ContrastIntent => "Theme",
        Key::Seed(_) | Key::ModeSeed(..) => "Seeds",
        Key::Pin(slot, ..) if slot.app.is_some() => "Apps",
        Key::Pin(..) => "Roles",
        Key::Shape(_) => "Shape",
        Key::AppSection(_) | Key::AppControls(_) | Key::AppShape(..) => "Apps",
        Key::IconPack => "Icons",
        Key::AppIcons => "App icons",
    }
}

/// One change as a field named by its code: `old -> new`, ↺, and the refusal of a revert that was not valid as its help
/// line.
fn change_row(ui: &mut Ui, at: usize, change: &Change, enabled: bool, refused: Option<&Refusal>, out: &mut ChangesOutput) {
    let coded = change_code(change);
    let code = coded.words();
    let mut field = Field::new(code.clone());
    if let Some(help) = refusal_help(refused, |key| *key == change.key) {
        field = field.help(help);
    }
    let shown = field.show(ui, |ui, _| {
        Row::new().wrap(true).show(ui, |ui, _| {
            coded.show(ui);
            value(ui, (at, 0), &format!("{code}, old"), change.saved.as_ref());
            Text::new("\u{2192}").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            value(ui, (at, 1), &format!("{code}, new"), change.draft.as_ref());
            let revert = IconButton::new(IconId::new("undo")).label(format!("Revert {code}")).tooltip("Revert").id_salt(at).enabled(enabled).show(ui);
            if clicked(&revert) {
                out.edits.push(SessionEdit::revert(change.clone(), format!("Revert {code}")));
            }
        });
    });
    let target = selection_of(&change.key);
    let rows =
        [Entry::new(ChangeMenu::Revert, "Revert").enabled(enabled), Entry::new(ChangeMenu::Show, "Show in Inspector").enabled(target.is_some())];
    match Menu::context("Change", &shown.output).pick(ui, &rows).picked {
        Some(ChangeMenu::Revert) => out.edits.push(SessionEdit::revert(change.clone(), format!("Revert {code}"))),
        Some(ChangeMenu::Show) => out.select = target,
        None => {}
    }
}

/// A row of a change's context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
enum ChangeMenu {
    Revert,
    Show,
}

/// What the Inspector shows for the key of a change: its seed, role or shape field; none for the keys it has no view of.
fn selection_of(key: &Key) -> Option<Selection> {
    match key {
        Key::Seed(seed) | Key::ModeSeed(_, seed) => Some(Selection::Seed(*seed)),
        Key::Pin(_, _, token) => Some(Selection::Role(*token)),
        Key::Shape(field) | Key::AppShape(_, field) => Some(Selection::Shape(match field {
            ShapeField::ButtonRadius => ShapeKey::Buttons,
            ShapeField::Edge => ShapeKey::Edge,
            ShapeField::Knob => ShapeKey::Knob,
            ShapeField::Wells => ShapeKey::Wells,
            _ => ShapeKey::Controls,
        })),
        _ => None,
    }
}

/// One difference in a companion: `old -> new` and ↺.
fn companion_row(ui: &mut Ui, at: usize, row: &CompanionRow, enabled: bool, out: &mut Vec<SessionEdit>) {
    let CompanionRow { words, saved, draft, revert, .. } = row;
    Field::new(words.clone()).show(ui, |ui, _| {
        Row::new().wrap(true).show(ui, |ui, _| {
            Text::new(saved.clone()).show(ui);
            Text::new("\u{2192}").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            Text::new(draft.clone()).show(ui);
            let button =
                IconButton::new(IconId::new("undo")).label(format!("Revert {words}")).tooltip("Revert").id_salt(at).enabled(enabled).show(ui);
            if clicked(&button) {
                out.push(revert.clone());
            }
        });
    });
}

/// A pack difference as a row.
fn pack_row(change: &PackChange) -> CompanionRow {
    let width = |width: &Option<f32>| width.map_or_else(|| "as drawn".to_owned(), |width| format!("{width}"));
    let drawing = |svg: &Option<Arc<str>>| if svg.is_some() { "pack drawing" } else { "fallback" }.to_owned();
    let (words, saved, draft) = match change {
        PackChange::StrokeWidth { saved, draft } => ("Icon stroke width".to_owned(), width(saved), width(draft)),
        PackChange::Icon { name, saved, draft } => {
            let draft = if saved.is_some() && draft.is_some() { "new drawing".to_owned() } else { drawing(draft) };
            (format!("Icon {name}"), drawing(saved), draft)
        }
        _ => ("Icon pack".to_owned(), String::new(), String::new()),
    };
    let revert = SessionEdit::pack(change.revert(), format!("Revert {words}"));
    CompanionRow { group: "Icons", words, saved, draft, revert }
}

/// An app-icon set difference as a row.
fn app_icons_row(change: &AppIconsChange) -> CompanionRow {
    let drawing = |drawing: &Drawing| match drawing {
        Drawing::Svg(_) => "SVG drawing".to_owned(),
        Drawing::Png(png) => format!("PNG, {} px", png.width()),
    };
    let (words, saved, draft) = match change {
        AppIconsChange::App { app, saved, draft } => {
            let entry = |icon: &Option<app_icons::AppIcon>| icon.as_ref().map_or_else(|| "shipped icon".to_owned(), |icon| drawing(&icon.master));
            (format!("App icon of {}", app.as_str()), entry(saved), entry(draft))
        }
        AppIconsChange::Master { app, saved, draft } => (format!("App icon of {}", app.as_str()), drawing(saved), drawing(draft)),
        AppIconsChange::Small { app, size, saved, draft } => {
            let small = |small: &Option<Drawing>| small.as_ref().map_or_else(|| "master".to_owned(), drawing);
            (format!("App icon of {} at {} px", app.as_str(), size.px()), small(saved), small(draft))
        }
        _ => ("App icons".to_owned(), String::new(), String::new()),
    };
    let revert = SessionEdit::app_icons(change.revert(), format!("Revert {words}"));
    CompanionRow { group: "App icons", words, saved, draft, revert }
}

/// A value: its colour chip when it is a colour, and its text.
fn value(ui: &mut Ui, salt: (usize, u8), name: &str, value: Option<&Value>) {
    if let Some(color) = value_color(value) {
        Swatch::new(name.to_owned(), Srgba::from(color)).id_salt(salt).show(ui);
    }
    Text::new(value_text(value)).show(ui);
}
