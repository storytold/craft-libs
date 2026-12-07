//! The Inspector: the editor's one selection shown as a view of its kind, with ◀ ▶ through the selection history. This
//! file is the shell; each kind of selection has its own view (`role`), and a kind without one shows its code alone until
//! its view is written.

mod app_icon;
mod icon;
mod part;
mod role;
pub(crate) mod seed;
mod shape;
mod used_by;

pub use part::{Resolved, resolve, roles_of};

use crate::app_icons::{AppIconRefusal, AppIconsAction};
use crate::editing::{ReadOnly, Refusal};
use crate::icons::{IconRefusal, IconsAction};
use crate::scope::{ModeLink, Scope};
use crate::selection::{Selected, Selection};
use crate::session::SessionEdit;
use crate::subject::{ModeExplained, SuiteApp};
use crate::words::{layer_words, value_words};
use craft_behavior::{IconId, keyed};
use craft_theme::app_icons::AppIconSetDef;
use craft_theme::graph::DependencyGraph;
use craft_theme::icon_pack::IconPackDef;
use craft_theme::{ColorToken, Explained, Mode, Rgba, SizeOrigin, ThemeDef, where_it_shows};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Gap, Pattern, Props, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow};
use craft_ui::sections::Section;
use craft_ui::style::{AppIconSets, IconPacks, TypeRole};
use egui::Ui;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The roles a role may not take as its source: itself and every role that follows it, in any of `graphs`. A source from
/// this set would close a loop.
pub fn blocked_sources<'a>(graphs: impl IntoIterator<Item = &'a DependencyGraph>, token: ColorToken) -> BTreeSet<ColorToken> {
    let mut blocked = BTreeSet::from([token]);
    for graph in graphs {
        blocked.extend(graph.followers(token).into_iter().map(|follower| follower.token));
    }
    blocked
}

/// The draft before the latest undo step, explained in the shown mode: what a seed's Edit list compares with.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Before<'a> {
    /// The draft an undo would return to.
    pub theme: &'a ThemeDef,
    /// The mode `explained` is of.
    pub mode: Mode,
    /// `theme` explained in `mode`, in the shown contrast and scope.
    pub explained: &'a Explained,
}

/// What the icon views read: the pack and the app-icon set drafts with their saved versions, what the draft draws
/// from, the apps and the last refusals.
#[non_exhaustive]
pub struct IconsContext<'a> {
    /// The theme draft, in whose scope the icons are drawn.
    pub theme: Arc<ThemeDef>,
    /// The pack draft and its saved version.
    pub pack: Option<&'a IconPackDef>,
    /// The saved version of the pack.
    pub pack_saved: Option<&'a IconPackDef>,
    /// The packs the draft draws from.
    pub packs: Arc<IconPacks>,
    /// The app-icon set draft and its saved version.
    pub set: Option<&'a AppIconSetDef>,
    /// The saved version of the set.
    pub set_saved: Option<&'a AppIconSetDef>,
    /// The sets the draft draws from.
    pub sets: Arc<AppIconSets>,
    /// The apps the views list.
    pub apps: Vec<SuiteApp>,
    /// The last refusal of a pack edit or an icon file.
    pub icon_refusal: Option<&'a IconRefusal>,
    /// The last refusal of an app-icon edit or file.
    pub app_icon_refusal: Option<&'a AppIconRefusal>,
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
    /// The draft before the latest undo step, for the seed view's Edit list.
    pub before: Option<Before<'a>>,
    /// In an app scope: the app and the theme's own values under its.
    pub app: Option<AppScope<'a>>,
    /// What the icon views read; without it they show nothing.
    pub icons: Option<&'a IconsContext<'a>>,
    /// What the Used by section shows, from the preview's traced regions.
    pub uses: Option<&'a crate::uses::UsedBy>,
    /// Whether the preview outlines the selection's places now: the Show Uses toggle shows it.
    pub highlighting: bool,
    /// The density the shape fields fall back to.
    pub size: craft_theme::Size,
    /// The theme the draft is based on, which the shape view shows the value of.
    pub base: Option<&'a ThemeDef>,
}

/// An app scope as the Inspector shows it: the app whose values the columns edit, and the modes explained without the
/// app's pins, which the columns show read-only under the app's.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct AppScope<'a> {
    /// The app.
    pub app: &'a SuiteApp,
    /// The theme's values, as every other app shows them.
    pub themed: &'a [Arc<ModeExplained>],
}

impl<'a> Editing<'a> {
    /// Edits go to `theme` in `scope`; ↺ restores from `saved`.
    pub fn new(theme: &'a ThemeDef, saved: &'a ThemeDef, scope: &'a Scope, link: ModeLink) -> Self {
        Editing {
            theme,
            saved,
            scope,
            link,
            read_only: None,
            refused: None,
            before: None,
            app: None,
            icons: None,
            uses: None,
            highlighting: false,
            size: craft_theme::Size::default(),
            base: None,
        }
    }

    /// The theme takes no edits, for `reason`.
    #[must_use]
    pub fn read_only(mut self, reason: Option<ReadOnly>) -> Self {
        self.read_only = reason;
        self
    }

    /// The draft before the latest undo step.
    #[must_use]
    pub fn before(mut self, before: Option<Before<'a>>) -> Self {
        self.before = before;
        self
    }

    /// The scope is `app`'s: its columns show the theme's values under the app's.
    #[must_use]
    pub fn app(mut self, app: Option<AppScope<'a>>) -> Self {
        self.app = app;
        self
    }

    /// The icon views read `icons`.
    #[must_use]
    pub fn icons(mut self, icons: &'a IconsContext<'a>) -> Self {
        self.icons = Some(icons);
        self
    }

    /// The Used by section shows `uses`.
    #[must_use]
    pub fn uses(mut self, uses: &'a crate::uses::UsedBy) -> Self {
        self.uses = Some(uses);
        self
    }

    /// The preview outlines the selection's places now when `highlighting`.
    #[must_use]
    pub fn highlighting(mut self, highlighting: bool) -> Self {
        self.highlighting = highlighting;
        self
    }

    /// The density preset the shape fields fall back to.
    #[must_use]
    pub fn size(mut self, size: craft_theme::Size) -> Self {
        self.size = size;
        self
    }

    /// The theme the draft is based on.
    #[must_use]
    pub fn base(mut self, base: Option<&'a ThemeDef>) -> Self {
        self.base = base;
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
    /// The Show Uses toggle or a Used by row asked the preview to outline places, or to stop.
    pub show_uses: Option<crate::uses::ShowUses>,
    /// The ☀☾ link was toggled to this.
    pub link: Option<ModeLink>,
    /// The link of a theme value was followed: the scope becomes all apps.
    pub scope_all: bool,
    /// The file work the icon view asked for, in order.
    pub icons: Vec<IconsAction>,
    /// The file work the app icon view asked for, in order.
    pub app_icons: Vec<AppIconsAction>,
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
                Selection::Seed(seed) => seed::seed_view(ui, *seed, modes, editing.as_ref(), &mut out),
                Selection::Size(path) => size_view(ui, modes, path),
                Selection::Icon(name) => icon::icon_view(ui, name, editing.as_ref(), &mut out),
                Selection::AppIcon(app, slot) => app_icon::app_icon_view(ui, app, *slot, editing.as_ref(), &mut out),
                Selection::Part(picked) => part::part_view(ui, picked, editing.as_ref(), &mut out),
                Selection::Shape(key) => shape::shape_view(ui, *key, modes, editing.as_ref(), &mut out),
                Selection::None => {}
            }
        });
        out
    }
}

/// The code the head shows for `selection`.
fn title(ctx: &egui::Context, selection: &Selection) -> String {
    match selection {
        Selection::Part(part) => part::component_of(ctx, part).unwrap_or("part").to_owned(),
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
        Text::new(title(ui.ctx(), selection)).role(TypeRole::Heading).show(ui);
        let changed = match selection {
            Selection::Seed(seed) => editing.is_some_and(|editing| seed::changed(editing, modes, *seed)),
            _ => selection.role().is_some_and(|token| editing.is_some_and(|editing| role::changed(editing, modes, token))),
        };
        if changed {
            crate::code::Mark::Changed.show(ui);
        }
        if let Some(token) = selection.role() {
            let _ = IconButton::new(IconId::new("info")).label("Where it shows").tooltip(where_it_shows(token)).show(ui);
        }
        if matches!(selection, Selection::Role(_) | Selection::Issue(_) | Selection::Seed(_)) {
            show_uses_toggle(ui, editing, out);
        }
    });
}

/// Show Uses: outlines the selection's places in the preview, or stops.
fn show_uses_toggle(ui: &mut Ui, editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    use crate::uses::ShowUses;
    let on = editing.is_some_and(|editing| editing.highlighting);
    let tooltip = if on { "Stop outlining the places in the preview" } else { "Outline the places in the preview" };
    if clicked(&IconButton::new(IconId::new("eye")).label("Show Uses").tooltip(tooltip).selected(on).enabled(editing.is_some()).show(ui)) {
        out.show_uses = Some(if on { ShowUses::Off } else { ShowUses::Selection });
    }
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
