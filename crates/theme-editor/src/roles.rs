//! The Roles panel: every colour role as a tree of families, a swatch for each mode, the code of its source, and the
//! link that says whether it follows that source or is set by hand.

use super::chip::chip;
use super::code::Mark;
use super::editing::ReadOnly;
use super::role_menu::{RoleFacts, RoleMenu, copy as copy_role, role_rows, show_menu};
use super::selection::Selection as EditorSelection;
use super::session::{Compound, SessionEdit};
use super::subject::{ModeExplained, SuiteApp};
use super::uses::ShowUses;
use super::words::group_of;
use craft_behavior::IconId;
use craft_behavior::{DisplayOrder, ItemSource, Selection, SelectionChange};
use craft_theme::code::{SourceKind, app_code, app_sets, derived_code, moved_code, reached_code, seed_code, source_code};
use craft_theme::edit::{self, Key as PinKey, Seed, Value};
use craft_theme::edit::{ModeLink, Modes, RoleWrite, Scope, role_edit};
use craft_theme::graph::{DependencyGraph, Reached};
use craft_theme::{ColorOrigin, ColorToken, Explained, Mode, Rgba, ThemeDef};
use craft_ui::buttons::{Button, IconButton, PopupMark};
use craft_ui::contract::{
    Bind, CollectionEvent, Entry, Held, Pattern, PlainData, PopupKind, Props, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    Trigger, clicked,
};
use craft_ui::display::{AppIcon, AppIconSize};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row as Line, Stack};
use craft_ui::list::{List, ListRow, OpenSet, RowEvent, ThumbSize, TrailingFace, TrailingPart};
use craft_ui::menu::Menu;
use craft_ui::runtime::focus::FocusRequest;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::TypeRole;
use craft_ui::text::TextField;
use egui::Ui;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The link or broken link at the end of a row.
const LINK: TrailingPart = TrailingPart::new(1);

/// A row of the list: a family heading or a role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Group(&'static str),
    Role(ColorToken),
}

/// What the panel keeps between passes: the search, the filters, the grouping and which groups are open.
#[derive(Clone, Default)]
struct Session {
    query: String,
    seed: Option<Seed>,
    changed: bool,
    by_hand: bool,
    failing: bool,
    new: bool,
    /// In an app scope: only the roles the app sets itself.
    in_app: bool,
    by_seed: bool,
    open: OpenSet<Key>,
    /// Expand All or Collapse All, asked by the menu and applied when the groups are known.
    all_open: Option<bool>,
}

impl Session {
    fn filtered(&self, in_app_scope: bool) -> bool {
        !self.query.is_empty() || self.seed.is_some() || self.changed || self.by_hand || self.failing || self.new || (in_app_scope && self.in_app)
    }
}

/// An item of the filter menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
enum Pick {
    Seed(Option<Seed>),
    Changed,
    ByHand,
    Failing,
    New,
    InApp,
    ByFamily,
    BySeed,
    ExpandAll,
    CollapseAll,
}

/// A role in both modes.
struct Info<'a> {
    token: ColorToken,
    shown: &'a ColorOrigin,
    other: Option<&'a ColorOrigin>,
    /// Set by a colour: a pin that is not a reference.
    by_hand: bool,
    failing: bool,
    /// The scope's app sets the role itself.
    app_set: bool,
}

impl Info<'_> {
    fn light_dark(&self, mode: Mode) -> (Rgba, Option<Rgba>) {
        match (self.other, mode) {
            (Some(other), Mode::Light) => (self.shown.value, Some(other.value)),
            (Some(other), _) => (other.value, Some(self.shown.value)),
            (None, _) => (self.shown.value, None),
        }
    }
}

/// The Roles panel over the theme explained in the mode shown, and in the other mode when the theme has both.
///
/// - The selected row follows the bound selection (a role, or an issue's foreground). Selecting a row writes it there.
/// - [`reveal`](RolesPanel::reveal) opens a selection's family and scrolls its row into view in the pass it is given.
/// - The link at the end of a row is the toggle: on a following role it sets the role by hand at its current value in
///   each mode the edit covers; on a role set by hand it makes the role follow its source again. Each is one edit.
/// - The seed filter keeps what the seed drives, in either mode, and says how the seed reaches each role.
/// - A search that starts with `#` matches resolved colours; any other text matches role names and source codes.
#[derive(Pattern, Props)]
pub struct RolesPanel<'a> {
    modes: &'a [Arc<ModeExplained>],
    theme: &'a ThemeDef,
    saved: &'a ThemeDef,
    scope: &'a Scope,
    mode: Mode,
    link: ModeLink,
    pick: Held<'a, EditorSelection>,
    /// The row to bring into view in this pass.
    #[prop]
    reveal: Option<&'a EditorSelection>,
    /// The roles the draft changed from the saved theme: their rows carry the edited mark.
    #[prop]
    changed: Option<&'a HashSet<ColorToken>>,
    /// Set for a theme that takes no edits: the link only shows.
    #[prop]
    read_only: Option<ReadOnly>,
    /// Focuses the search field in this pass (Edit › Find…).
    #[prop]
    find: bool,
    /// In an app scope, the app: its icon marks the roles it sets.
    #[prop]
    app: Option<&'a SuiteApp>,
    /// Where the menu's Show Uses rows leave their request for the host to outline the role's places.
    #[prop]
    show_uses: Option<&'a RefCell<Vec<ShowUses>>>,
}

impl<'a> RolesPanel<'a> {
    /// A panel over the explained `modes` of the theme, `mode` the one shown, whose edits write `theme` in `scope`; the
    /// edited marks and New Since Saved compare with `saved`. `link` says which modes an edit writes.
    pub fn new(
        modes: &'a [Arc<ModeExplained>],
        theme: &'a ThemeDef,
        saved: &'a ThemeDef,
        scope: &'a Scope,
        mode: Mode,
        link: ModeLink,
        pick: Bind<'a, EditorSelection>,
    ) -> Self {
        RolesPanel {
            modes,
            theme,
            saved,
            scope,
            mode,
            link,
            pick: Held::new(pick),
            reveal: None,
            changed: None,
            read_only: None,
            find: false,
            app: None,
            show_uses: None,
        }
    }

    /// Shows the panel; the edits its links made in this pass.
    pub fn show(self, ui: &mut Ui) -> Vec<SessionEdit> {
        let RolesPanel { modes, theme, saved, scope, mode, link, mut pick, reveal, changed, read_only, find, app: suite_app, show_uses } = self;
        let shown_mode = theme.variants.mode_for(mode);
        let Some(shown_view) = modes.iter().find(|view| view.mode == shown_mode).or(modes.first()) else { return Vec::new() };
        let shown = &*shown_view.explained;
        let other_view = modes.iter().find(|view| view.mode != shown_view.mode);
        let other = other_view.map(|view| &*view.explained);
        let others: HashMap<ColorToken, &ColorOrigin> =
            other.map(|other| other.colors.iter().map(|origin| (origin.token, origin)).collect()).unwrap_or_default();
        let infos: Vec<Info<'_>> = shown
            .colors
            .iter()
            .map(|origin| {
                let token = origin.token;
                let app_set = app_sets(theme, scope, token);
                let failing = [Some(shown), other].into_iter().flatten().any(|explained| explained.pairs_of(token).any(|pair| !pair.pair.passes()));
                Info {
                    token,
                    shown: origin,
                    other: others.get(&token).copied(),
                    // In an app scope the link toggles the app's own value, so "by hand" means the app sets it.
                    by_hand: if scope.app.is_some() { app_set } else { origin.pin.is_some() && origin.reference.is_none() },
                    failing,
                    app_set,
                }
            })
            .collect();
        let graphs: Vec<&DependencyGraph> = modes.iter().map(|view| &view.graph).collect();
        let edits = RefCell::new(Vec::new());
        let infos = &infos;
        let graphs = &graphs;
        let pick = RefCell::new(&mut pick);
        Stack::new()
            .fill()
            .header(|ui, cx| {
                let selected_seed = match pick.borrow_mut().read(cx).unwrap_or_default() {
                    EditorSelection::Seed(seed) => Some(seed),
                    _ => None,
                };
                let session = cx.memory::<Session>();
                header(ui, session, selected_seed, driven(graphs, session.seed).len(), app_code(scope), find);
            })
            .show(ui, |ui, cx| {
                let now = pick.borrow_mut().read(cx).unwrap_or_default();
                let session = cx.memory::<Session>();
                let seed_driven = driven(graphs, session.seed);
                let selected = match &now {
                    EditorSelection::Seed(seed) if session.seed.is_none() => Some(*seed),
                    _ => None,
                };
                let current = now.role();
                let marked = driven(graphs, selected);
                // A picked part marks each role its style takes.
                let part_roles: Vec<ColorToken> = now.part().map(|part| crate::inspector::roles_of(ui.ctx(), part)).unwrap_or_default();
                let groups = groups(infos, session, graphs, &seed_driven, saved, theme, scope, mode, changed);
                let revealed = reveal.and_then(|row| row.role());
                if let Some(group) = revealed.and_then(|token| groups.iter().find(|(_, tokens)| tokens.contains(&token))) {
                    session.open.set(&Key::Group(group.0), true);
                }
                if let Some(all) = session.all_open.take() {
                    for (name, _) in &groups {
                        session.open.set(&Key::Group(name), all);
                    }
                }
                let rows = RoleRows::of(&groups, session.filtered(scope.app.is_some()), &session.open);
                let mut selection = current.map_or_else(Selection::default, |token| Selection::single(Key::Role(token)));
                let mut list = List::<Key>::new("Roles")
                    .select(SelectMode::Single)
                    .type_ahead(true)
                    .tree(true)
                    .empty("No role matches")
                    .selection(Bind::bound(&mut selection));
                if let Some(row) = revealed.map(Key::Role).filter(|row| rows.contains(row)) {
                    list = list.reveal(row);
                }
                let seed = session.seed;
                let marked_seed = selected;
                let by_token: HashMap<ColorToken, &Info<'_>> = infos.iter().map(|info| (info.token, info)).collect();
                let out = list.show_items(ui, &rows, &mut |key, _| match key {
                    Key::Group(name) => ListRow::new(*name).heading().depth(0).group(rows.is_open(key)),
                    Key::Role(token) => by_token.get(token).map_or_else(ListRow::spacer, |info| {
                        let edited = changed.is_some_and(|changed| changed.contains(token));
                        let how = seed.zip(seed_driven.get(token)).map(|(seed, reached)| reached_code(seed, *reached));
                        let side = marked_seed
                            .zip(marked.get(token))
                            .map(|(seed, _)| format!("driven by {}", seed_code(seed)))
                            .or_else(|| part_roles.contains(token).then(|| "used by the picked part".to_owned()));
                        role_row(info, shown, mode, RowMarks { edited, how, side }, suite_app, read_only.is_some())
                    }),
                });
                let mut picked = None;
                let mut toggled = None;
                for event in out.events {
                    match event {
                        CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                            if let Some(Key::Role(token)) = keys.last() {
                                picked = Some(*token);
                            }
                        }
                        CollectionEvent::Activate(Key::Group(name)) => {
                            let heading = Key::Group(name);
                            session.open.set(&heading, !rows.is_open(&heading));
                        }
                        CollectionEvent::Open(change) => session.open.apply(&change.key, change.open, change.all, rows.headings()),
                        CollectionEvent::Item(Key::Role(token), RowEvent::Trailing { part, .. }) if part == LINK => toggled = Some(token),
                        _ => {}
                    }
                }
                if let Some(token) = picked.filter(|token| Some(*token) != current) {
                    pick.borrow_mut().write(cx, &now, EditorSelection::Role(token), "Pick role");
                }
                let mut menu_target = None;
                let mut menu_pick = None;
                if let Some(request) = &out.menu
                    && let Key::Role(token) = request.key
                {
                    menu_target = Some(token);
                }
                if let Some((token, info)) = menu_target.and_then(|token| by_token.get(&token).map(|info| (token, info))) {
                    let facts = RoleFacts::new(app_code(scope), Some(info.by_hand), info.app_set, read_only.is_none());
                    let rows = role_rows(facts);
                    match show_menu(ui, "Role", &out.response, &rows) {
                        Some(RoleMenu::Toggle | RoleMenu::SetForApp | RoleMenu::RemoveAppValue) => toggled = Some(token),
                        Some(RoleMenu::ShowUses) => {
                            if let Some(show_uses) = show_uses {
                                show_uses.borrow_mut().push(ShowUses::Role(token));
                            }
                            menu_pick = Some(token);
                        }
                        Some(copy) => copy_role(ui.ctx(), copy, info.shown.value, &source_code(info.shown).code),
                        None => {}
                    }
                }
                if let Some(token) = menu_pick.filter(|token| Some(*token) != current) {
                    pick.borrow_mut().write(cx, &now, EditorSelection::Role(token), "Pick role");
                }
                if let (Some(token), None) = (toggled, read_only)
                    && let Some(info) = by_token.get(&token)
                {
                    edits.borrow_mut().push(toggle_edit(info, theme, scope, mode, link));
                }
            });
        edits.into_inner()
    }
}

/// The roles a seed drives in either mode, and how the seed reaches each.
fn driven(graphs: &[&DependencyGraph], seed: Option<Seed>) -> HashMap<ColorToken, Reached> {
    let mut out = HashMap::new();
    if let Some(seed) = seed {
        for graph in graphs {
            for driven in graph.driven_by(seed) {
                out.entry(driven.token).or_insert(driven.reached);
            }
        }
    }
    out
}

/// The toolbar: search, the filter menu, and the seed filter's chip.
fn header(ui: &mut Ui, session: &mut Session, selected_seed: Option<Seed>, driven_count: usize, app: Option<&str>, find: bool) {
    Line::new().show(ui, |ui, _| {
        let mut search = TextField::search("Search roles", Bind::bound(&mut session.query)).placeholder("Search roles, codes or #hex");
        if find {
            search = search.request_focus(FocusRequest::Take);
        }
        search.show(ui);
        let button = IconButton::new(IconId::new("funnel")).label("Filter").popup(PopupKind::Menu).popup_mark(PopupMark::Menu).show(ui);
        let mut entries = vec![Entry::heading("Seed"), Entry::new(Pick::Seed(None), "Any seed").checked(session.seed.is_none())];
        entries.extend(Seed::ALL.map(|seed| Entry::new(Pick::Seed(Some(seed)), seed_code(seed)).checked(session.seed == Some(seed))));
        entries.extend([Entry::separator(), Entry::heading("Show")]);
        if let Some(app) = app {
            entries.push(Entry::new(Pick::InApp, format!("Set in {app}")).checked(session.in_app));
        }
        entries.extend([
            Entry::new(Pick::Changed, "Changed").checked(session.changed),
            Entry::new(Pick::ByHand, "Overrides").checked(session.by_hand),
            Entry::new(Pick::Failing, "Failing").checked(session.failing),
            Entry::new(Pick::New, "New Since Saved").checked(session.new),
            Entry::separator(),
            Entry::heading("Group"),
            Entry::new(Pick::ByFamily, "Family").checked(!session.by_seed),
            Entry::new(Pick::BySeed, "Seed").checked(session.by_seed),
            Entry::separator(),
            Entry::new(Pick::ExpandAll, "Expand All"),
            Entry::new(Pick::CollapseAll, "Collapse All"),
        ]);
        match Menu::new("Filter roles").opened_by(&button.response, Trigger::Press).pick(ui, &entries).picked {
            Some(Pick::Seed(seed)) => session.seed = seed,
            Some(Pick::Changed) => session.changed = !session.changed,
            Some(Pick::ByHand) => session.by_hand = !session.by_hand,
            Some(Pick::Failing) => session.failing = !session.failing,
            Some(Pick::New) => session.new = !session.new,
            Some(Pick::InApp) => session.in_app = !session.in_app,
            Some(Pick::ByFamily) => session.by_seed = false,
            Some(Pick::BySeed) => session.by_seed = true,
            Some(Pick::ExpandAll) => session.all_open = Some(true),
            Some(Pick::CollapseAll) => session.all_open = Some(false),
            None => {}
        }
    });
    Line::new().show(ui, |ui, _| {
        Text::new("Role").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        Mark::Light.show(ui);
        Mark::Dark.show(ui);
        Text::new("Source").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    });
    match (session.seed, selected_seed) {
        (Some(seed), _) => {
            Line::new().show(ui, |ui, _| {
                Text::new(format!("{} · {driven_count} roles", seed_code(seed))).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                if clicked(&Button::new("Clear").id_salt("clear-seed").show(ui)) {
                    session.seed = None;
                }
            });
        }
        (None, Some(seed)) => {
            if clicked(&Button::new(format!("Filter to {}", seed_code(seed))).id_salt("filter-seed").show(ui)) {
                session.seed = Some(seed);
            }
        }
        (None, None) => {}
    }
}

/// The families and the roles they list, after the filters and the search.
#[allow(clippy::too_many_arguments)]
fn groups(
    infos: &[Info<'_>],
    session: &Session,
    graphs: &[&DependencyGraph],
    seed_driven: &HashMap<ColorToken, Reached>,
    saved: &ThemeDef,
    theme: &ThemeDef,
    scope: &Scope,
    mode: Mode,
    changed: Option<&HashSet<ColorToken>>,
) -> Vec<(&'static str, Vec<ColorToken>)> {
    let query = session.query.trim().to_lowercase();
    let by_seed: Vec<(Seed, HashMap<ColorToken, Reached>)> =
        if session.by_seed { Seed::ALL.into_iter().map(|seed| (seed, driven(graphs, Some(seed)))).collect() } else { Vec::new() };
    let mut out: Vec<(&'static str, Vec<ColorToken>)> = Vec::new();
    for info in infos {
        let token = info.token;
        let keep = (query.is_empty() || matches_query(info, &query, mode))
            && (session.seed.is_none() || seed_driven.contains_key(&token))
            && (!session.changed || changed.is_some_and(|changed| changed.contains(&token)))
            && (scope.app.is_none() || !session.in_app || info.app_set)
            && (!session.by_hand || info.by_hand)
            && (!session.failing || info.failing)
            && (!session.new || (info.by_hand && !pinned_in(saved, theme, scope, mode, token)));
        if !keep {
            continue;
        }
        let group = if session.by_seed {
            by_seed.iter().find(|(_, driven)| driven.contains_key(&token)).map_or("other", |(seed, _)| seed_code(*seed))
        } else {
            group_of(token)
        };
        match out.iter_mut().find(|(name, _)| *name == group) {
            Some((_, tokens)) => tokens.push(token),
            None => out.push((group, vec![token])),
        }
    }
    out
}

/// Whether `saved` holds a colour pin of `token` where the draft does.
fn pinned_in(saved: &ThemeDef, _theme: &ThemeDef, scope: &Scope, mode: Mode, token: ColorToken) -> bool {
    matches!(edit::read(saved, &PinKey::Pin(scope.slot(), saved.variants.mode_for(mode), token)), Some(Value::Pin(_)))
}

fn matches_query(info: &Info<'_>, query: &str, mode: Mode) -> bool {
    if let Some(digits) = query.strip_prefix('#') {
        let (light, dark) = info.light_dark(mode);
        return [Some(light), dark].into_iter().flatten().any(|color| color.to_hex().to_lowercase().trim_start_matches('#').starts_with(digits));
    }
    info.token.path().contains(query) || source_code(info.shown).code.to_lowercase().contains(query)
}

/// What a role's row says beside its source: whether the role is edited, how its seed reaches it, and the side note.
struct RowMarks {
    edited: bool,
    how: Option<String>,
    side: Option<String>,
}

/// The row of a role: its code, a swatch for each mode, the source, the link, and the marks.
fn role_row(
    info: &Info<'_>,
    shown: &Explained,
    mode: Mode,
    RowMarks { edited, how, side }: RowMarks,
    app: Option<&SuiteApp>,
    read_only: bool,
) -> ListRow<'static> {
    let (light, dark) = info.light_dark(mode);
    let mut row = ListRow::new(info.token.path()).depth(1).thumb(ThumbSize::Small, chip(light));
    if let Some(dark) = dark {
        row = row.extra_thumb(chip(dark));
    }
    if info.failing {
        row = row.trailing_icon(Mark::Issue.icon(), "Contrast issue");
    }
    if edited {
        row = row.trailing_icon(Mark::Changed.icon(), "edited");
    }
    if let Some(side) = side {
        row = row.trailing_icon(Mark::Driven.icon(), side);
    }
    if let Some(how) = how {
        row = row.trailing_named(how, "how the seed reaches this role");
    }
    if let Some(app) = app.filter(|_| info.app_set) {
        row = row.trailing_field(AppIcon::of(app.name.clone(), app.id.as_str(), app.shipped.clone()).extent(AppIconSize::Icon), |_| {});
    }
    let source = source_code(info.shown);
    let moved = moved_code(info.shown, &shown.ramps);
    row = match (&source.moved_for, moved) {
        (Some(for_role), Some(moved)) => {
            row.trailing_icon(Mark::Moved.icon(), format!("moved to read on {}", for_role.path())).trailing_named(moved, "source")
        }
        (Some(for_role), None) => {
            row.trailing_icon(Mark::Moved.icon(), format!("moved to read on {}", for_role.path())).trailing_named(source.code, "source")
        }
        (None, _) => row.trailing_named(source.code, "source"),
    };
    let (icon, tip) = if !SourceKind::follows(source.kind) {
        ("unlink", format!("Override. Make {} follow {}", info.token.path(), derived_code(info.shown)))
    } else {
        ("link", format!("Follows {}. Override {}", derived_code(info.shown), info.token.path()))
    };
    if read_only { row.trailing_icon(IconId::new(icon), tip) } else { row.trailing_part(LINK, TrailingFace::Icon(IconId::new(icon).into()), tip) }
}

/// The edit the link of `info` makes: a following role is set by hand at its current value in each mode the edit
/// covers, a role set by hand follows its source again.
fn toggle_edit(info: &Info<'_>, theme: &ThemeDef, scope: &Scope, mode: Mode, link: ModeLink) -> SessionEdit {
    let shown_mode = theme.variants.mode_for(mode);
    let modes = Modes::of(link, shown_mode);
    let token = info.token;
    if info.by_hand {
        return SessionEdit::set(role_edit(theme, scope, modes, token, RoleWrite::Follow), format!("Follow {}", derived_code(info.shown)));
    }
    let mut edits = Vec::new();
    for covered in modes.in_theme(theme) {
        let value = if covered == shown_mode { info.shown.value } else { info.other.map_or(info.shown.value, |other| other.value) };
        edits.extend(role_edit(theme, scope, Modes::One(covered), token, RoleWrite::Color(value)));
    }
    SessionEdit::set(Compound::from(edits), format!("Override {}", token.path()))
}

/// The visible rows in display order, as a collection source.
struct RoleRows {
    entries: Vec<(Key, usize, bool, String)>,
}

impl RoleRows {
    /// The rows of `groups`; a family shows its roles when it is open or a filter is on.
    fn of(groups: &[(&'static str, Vec<ColorToken>)], filtered: bool, open: &OpenSet<Key>) -> Self {
        let mut entries = Vec::new();
        for (name, tokens) in groups {
            let heading = Key::Group(name);
            let shown = filtered || open.is_open(&heading);
            entries.push((heading, 0, shown, (*name).to_owned()));
            if shown {
                entries.extend(tokens.iter().map(|token| (Key::Role(*token), 1, false, token.path().to_owned())));
            }
        }
        RoleRows { entries }
    }

    fn is_open(&self, key: &Key) -> bool {
        self.entries.iter().any(|(row, _, open, _)| row == key && *open)
    }

    fn contains(&self, key: &Key) -> bool {
        self.entries.iter().any(|(row, ..)| row == key)
    }

    fn headings(&self) -> impl Iterator<Item = &Key> {
        self.entries.iter().filter(|entry| entry.1 == 0).map(|entry| &entry.0)
    }
}

impl DisplayOrder<Key> for RoleRows {
    fn len(&self) -> usize {
        self.entries.len()
    }

    fn key(&self, at: usize) -> Key {
        self.entries[at].0
    }

    fn depth(&self, at: usize) -> usize {
        self.entries[at].1
    }

    fn has_children(&self, at: usize) -> bool {
        self.entries[at].1 == 0
    }

    fn open(&self, at: usize) -> bool {
        self.entries[at].2
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.entries[at].3.as_str()))
    }
}

impl ItemSource<Key> for RoleRows {}
