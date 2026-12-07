//! The Inspector: the editor's one selection shown as a view of its kind, with ◀ ▶ through the selection history. This
//! file is the shell; each kind of selection has its own view (`role`), and a kind without one shows its code alone until
//! its view is written.

mod role;

use crate::editing::{ReadOnly, Refusal};
use crate::scope::{ModeLink, Scope};
use crate::selection::{Selected, Selection};
use crate::session::SessionEdit;
use crate::subject::{ThemeSubject, explained};
use crate::words::{layer_words, value_words};
use craft_behavior::{IconId, keyed};
use craft_theme::graph::DependencyGraph;
use craft_theme::{Appearance, ColorToken, Explained, Mode, Rgba, SizeOrigin, ThemeDef, Variants, explain_sized, where_it_shows};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Gap, Pattern, Props, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow};
use craft_ui::runtime::derived::derived;
use craft_ui::sections::Section;
use craft_ui::style::TypeRole;
use egui::{Context, Id, Ui};
use std::collections::BTreeSet;
use std::sync::Arc;

/// One mode of the shown theme explained, with the dependency graph of its roles.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ModeExplained {
    /// The mode.
    pub mode: Mode,
    /// The theme explained in that mode, in the shown contrast and scope.
    pub explained: Arc<Explained>,
    /// Which role reads which in that mode.
    pub graph: DependencyGraph,
}

/// The modes the theme has, each explained: the shown mode's explanation is the other panels' shared one, the other
/// mode's is derived from the subject and kept while it does not change.
pub fn mode_views(ctx: &Context, subject: &ThemeSubject<'_>) -> Vec<Arc<ModeExplained>> {
    let modes: &[Mode] = match subject.theme().variants {
        Variants::Both => &[Mode::Light, Mode::Dark],
        Variants::LightOnly => &[Mode::Light],
        Variants::DarkOnly => &[Mode::Dark],
    };
    let shown = subject.theme().variants.mode_for(subject.appearance.mode);
    modes
        .iter()
        .map(|&mode| {
            if mode == shown {
                // The panels' shared explanation; the view runs only when its inputs change, so its graph needs no cache.
                let explained = explained(ctx, subject);
                return Arc::new(ModeExplained { mode, graph: DependencyGraph::from_explained(&explained), explained });
            }
            let id = Id::NULL.with("craft-theme-editor.inspector.other-mode");
            derived(ctx, id, subject, || {
                let appearance = Appearance { mode, ..subject.appearance };
                let explained = Arc::new(explain_sized(subject.theme, appearance, subject.app, subject.sizes));
                ModeExplained { mode, graph: DependencyGraph::from_explained(&explained), explained }
            })
        })
        .collect()
}

/// The roles a role may not take as its source: itself and every role that follows it, in any of `graphs`. A source from
/// this set would close a loop.
pub fn blocked_sources<'a>(graphs: impl IntoIterator<Item = &'a DependencyGraph>, token: ColorToken) -> BTreeSet<ColorToken> {
    let mut blocked = BTreeSet::from([token]);
    for graph in graphs {
        blocked.extend(graph.followers(token).into_iter().map(|follower| follower.token));
    }
    blocked
}

/// Where the Inspector's edits go and what they are compared with.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Editing<'a> {
    /// The draft, or the live value while a gesture runs.
    pub theme: &'a ThemeDef,
    /// The saved theme: what ↺ restores.
    pub saved: &'a ThemeDef,
    /// The pin map the edits write.
    pub scope: &'a Scope,
    /// Whether an edit writes every mode (☀☾ linked) or the one it is made in.
    pub link: ModeLink,
    /// Set for a theme that cannot be edited.
    pub read_only: Option<ReadOnly>,
    /// The refusal of the last edit, when it is this theme's.
    pub refused: Option<&'a Refusal>,
}

impl<'a> Editing<'a> {
    /// Edits go to `theme` in `scope`; ↺ restores from `saved`.
    pub fn new(theme: &'a ThemeDef, saved: &'a ThemeDef, scope: &'a Scope, link: ModeLink) -> Self {
        Editing { theme, saved, scope, link, read_only: None, refused: None }
    }

    /// The theme takes no edits, for `reason`.
    #[must_use]
    pub fn read_only(mut self, reason: Option<ReadOnly>) -> Self {
        self.read_only = reason;
        self
    }

    /// The last edit was refused.
    #[must_use]
    pub fn refused(mut self, refusal: Option<&'a Refusal>) -> Self {
        self.refused = refusal;
        self
    }
}

/// What the Inspector asks of its host in one pass.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct InspectorOutput {
    /// The edits its controls made, in order.
    pub edits: Vec<SessionEdit>,
    /// ◀ or ▶ was pressed.
    pub step: Option<Step>,
    /// A code the user followed: the selection to make.
    pub select: Option<Selection>,
    /// The ☀☾ link was toggled to this.
    pub link: Option<ModeLink>,
}

/// A step through the selection history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// To the selection before.
    Back,
    /// To the selection after.
    Forward,
}

/// The view of the selection, with ◀ ▶ over its history.
#[derive(Pattern, Props)]
pub struct Inspector<'a> {
    selected: &'a Selected,
    modes: &'a [Arc<ModeExplained>],
    /// What the controls need; without it the views are read-only.
    editing: Option<Editing<'a>>,
}

impl<'a> Inspector<'a> {
    /// The Inspector of `selected` over the explained `modes` of the theme.
    pub fn new(selected: &'a Selected, modes: &'a [Arc<ModeExplained>]) -> Self {
        Inspector { selected, modes, editing: None }
    }

    /// Shows the controls of the views over `editing`.
    #[must_use]
    pub fn editing(mut self, editing: Editing<'a>) -> Self {
        self.editing = Some(editing);
        self
    }

    /// Shows the Inspector across the room offered, scrolling.
    pub fn show(self, ui: &mut Ui) -> InspectorOutput {
        let Inspector { selected, modes, editing } = self;
        let mut out = InspectorOutput::default();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            let selection = selected.get();
            head(ui, selected, modes, editing.as_ref(), &mut out);
            match selection {
                Selection::Role(_) | Selection::Issue(_) => {
                    if let Some(token) = selection.role() {
                        role::role_view(ui, token, modes, editing.as_ref(), selected, &mut out);
                    }
                }
                Selection::Size(path) => size_view(ui, modes, path),
                // The views below come with their tasks: seeds, shape fields, icons and picked parts. Until then a kind
                // shows its code in the head alone.
                Selection::None | Selection::Seed(_) | Selection::Shape(_) | Selection::Icon(_) | Selection::AppIcon(..) => {}
            }
        });
        out
    }
}

/// The code the head shows for `selection`.
fn title(selection: &Selection) -> String {
    match selection {
        Selection::None => "—".to_owned(),
        Selection::Seed(seed) => crate::code::seed_code(*seed).to_owned(),
        Selection::Role(token) => token.path().to_owned(),
        Selection::Issue(pair) => pair.fg.path().to_owned(),
        Selection::Shape(key) => format!("{key:?}").to_lowercase(),
        Selection::Size(path) | Selection::Icon(path) => path.clone(),
        Selection::AppIcon(app, _) => app.as_str().to_owned(),
    }
}

/// ◀ ▶, the selection's code, ● when it has changed, and ⓘ with where it shows.
fn head(ui: &mut Ui, selected: &Selected, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let selection = selected.get();
    Row::new().gap(Gap::Tight).show(ui, |ui, _| {
        if clicked(&IconButton::new(IconId::new("chevron_left")).label("Back").tooltip("Back").enabled(selected.can_back()).show(ui)) {
            out.step = Some(Step::Back);
        }
        if clicked(&IconButton::new(IconId::new("chevron_right")).label("Forward").tooltip("Forward").enabled(selected.can_forward()).show(ui)) {
            out.step = Some(Step::Forward);
        }
        Text::new(title(selection)).role(TypeRole::Heading).show(ui);
        if let Some(token) = selection.role() {
            if editing.is_some_and(|editing| role::changed(editing, modes, token)) {
                Text::new("●").shade(Shade::Muted).tooltip("Changed").show(ui);
            }
            let _ = IconButton::new(IconId::new("info")).label("Where it shows").tooltip(where_it_shows(token)).show(ui);
        }
    });
}

/// The facts of a size: its value, where it is set and its range.
fn size_view(ui: &mut Ui, modes: &[Arc<ModeExplained>], path: &str) {
    let Some(origin) = modes.first().and_then(|mode| mode.explained.sizes.iter().find(|origin| origin.path == path)) else { return };
    Section::fixed("Value").show(ui, |ui, _| size_facts(ui, origin));
}

fn size_facts(ui: &mut Ui, origin: &SizeOrigin) {
    let rows = [
        ("value", value_words(origin.value)),
        ("set by", layer_words(origin.layer).to_owned()),
        ("range", format!("{}–{}", origin.range.0, origin.range.1)),
    ];
    let source = keyed(&rows, |row| row.0);
    List::<&str>::new("Size facts").select(SelectMode::None).natural_height(true).sizing(Sizing::Content).show_items(ui, &source, &mut |key, _| {
        match rows.iter().find(|row| row.0 == *key) {
            Some((name, value)) => ListRow::new(*name).trailing(value.clone()),
            None => ListRow::spacer(),
        }
    });
}

/// The colour of `color` as a `Srgba`, for swatches.
pub(crate) fn srgba(color: Rgba) -> craft_theme::Srgba {
    craft_theme::Srgba::from(color)
}
