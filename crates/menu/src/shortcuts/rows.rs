//! The table's model: areas (Show), filters, search, group headers, sorting and the cached list of
//! lines the table draws.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeSet, HashMap, HashSet};

use craft_i18n::{Collator, Folder};
use craft_keymap::chord::{Button, Key as KeyName, Mods, Platform, PressKind, Trigger};
use craft_keymap::command::CommandRef;
use craft_keymap::keymap::{Binding, CommandDef, CommandKind, ConflictKind, Keymap, Overrides};

use crate::shortcuts::words::{Say, around_chord};
use crate::shortcuts::{Area, Layout, Options};

/// One entry of the Show menu.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AreaId {
    All,
    /// The application scope's commands ([`Options::scope_areas`]).
    Application,
    /// A top menu, `paths[0][0]`.
    Menu(String),
    Tools,
    /// A panel scope, by name.
    Panel(String),
    /// Commands with no path that are not tools.
    Other,
    /// An app area from [`Options::areas`], by id.
    App(&'static str),
    /// [`Options::fixed`].
    Fixed,
}

impl AreaId {
    /// The area's tail under the Show select's key: a panel scope by its name, the other kinds under their own word,
    /// so no two areas share one.
    pub(crate) fn key_tail(&self) -> String {
        match self {
            AreaId::All => "all".into(),
            AreaId::Application => "Application".into(),
            AreaId::Menu(menu) => format!("menu.{menu}"),
            AreaId::Tools => "tools".into(),
            AreaId::Panel(panel) => panel.clone(),
            AreaId::Other => "other".into(),
            AreaId::App(id) => format!("app.{id}"),
            AreaId::Fixed => "fixed".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AreaEntry {
    pub id: AreaId,
    pub label: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Filter {
    #[default]
    All,
    WithShortcut,
    /// An overrides entry exists for the command.
    Changed,
    /// The command is in a [`ConflictKind::Clash`].
    Conflicts,
}

impl Filter {
    pub(crate) const ALL: [Filter; 4] = [Filter::All, Filter::WithShortcut, Filter::Changed, Filter::Conflicts];

    pub(crate) fn label(self, text: &Say) -> String {
        let words = text.words();
        match self {
            Filter::All => &words.all,
            Filter::WithShortcut => &words.with_shortcut,
            Filter::Changed => &words.changed,
            Filter::Conflicts => &words.conflicts,
        }
        .as_str()
        .to_owned()
    }
}

/// The column the rows are sorted by, with [`Options::sortable_columns`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortBy {
    Command,
    Shortcut,
}

/// The order a column header gave the rows: one flat list with no group headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowSort {
    pub by: SortBy,
    pub descending: bool,
}

impl RowSort {
    /// Every order with its name in the dialog's `sort` field; the menus' order, which is no sort, is "menu".
    const NAMES: [(Option<RowSort>, &'static str); 5] = [
        (None, "menu"),
        (Some(RowSort { by: SortBy::Command, descending: false }), "command"),
        (Some(RowSort { by: SortBy::Command, descending: true }), "commandDescending"),
        (Some(RowSort { by: SortBy::Shortcut, descending: false }), "shortcut"),
        (Some(RowSort { by: SortBy::Shortcut, descending: true }), "shortcutDescending"),
    ];

    /// The name of `sort` in the dialog's `sort` field.
    pub(crate) fn name(sort: Option<RowSort>) -> &'static str {
        Self::NAMES.iter().find(|(named, _)| *named == sort).map_or("menu", |(_, name)| name)
    }

    /// The order `name` stands for in the dialog's `sort` field; `None` for a name it does not know.
    pub(crate) fn named(name: &str) -> Option<Option<RowSort>> {
        Self::NAMES.iter().find(|(_, named)| *named == name).map(|(sort, _)| *sort)
    }
}

/// A binding as a row shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chip {
    pub binding: Binding,
    /// Trigger text, plus ` (Scope)` for a scope other than the command's home scope (display order).
    pub text: String,
    /// Not one of the command's defaults.
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    /// Position in the catalog.
    pub index: usize,
    pub command: CommandRef,
    /// [`CommandRef::key`], for automation ids and the overrides.
    pub key: String,
    /// The translated label.
    pub label: String,
    /// The command's optional glyph name.
    pub icon: Option<String>,
    /// The area-specific display rank, independent of catalog order.
    pub order: Option<usize>,
    /// Translated path parts between the group header and the label, shown dim before it.
    pub prefix: Vec<String>,
    /// The Menu column's text ([`Options::sortable_columns`]): the menus over the command, which `prefix` then leaves
    /// out, else the group it is listed under. `None` without the column.
    pub menu: Option<String>,
    /// The shortcut column's bindings: single and double presses.
    pub chips: Vec<Chip>,
    /// The Hold column's bindings; empty while the keymap leaves holds out.
    pub hold_chips: Vec<Chip>,
    /// The Mouse column's bindings ([`ClickCells::Column`](super::ClickCells::Column)); empty without the column, where
    /// clicks are among `chips`.
    pub click_chips: Vec<Chip>,
    /// A pointer gesture ([`CommandKind::Gesture`]): only its Mouse cell records.
    pub gesture: bool,
    /// Override texts that do not parse, as written.
    pub unparsed: Vec<String>,
    /// An overrides entry exists.
    pub changed: bool,
    /// A tool sharing a key with another tool of its group.
    pub cycles: bool,
    /// In a clash.
    pub conflict: bool,
    /// The row's depth in an entry listed as a tree ([`Area::tree`]): 0 at the top level, one more per menu above it.
    pub depth: usize,
    /// With [`Area::key_rows`], the one chip of [`Row::chips`] this line shows; `None` shows them all. A line showing
    /// a chip after the first has an empty command cell.
    pub shown: Option<usize>,
}

impl Row {
    /// The command has `cap` bindings ([`Options::binding_cap`](super::Options::binding_cap)), holds and clicks
    /// counted: no column takes another.
    pub(crate) fn full(&self, cap: usize) -> bool {
        self.chips.len() + self.hold_chips.len() + self.click_chips.len() >= cap
    }

    /// A line below the command's own row, showing one of its later shortcuts ([`Area::key_rows`]).
    pub(crate) fn continued(&self) -> bool {
        self.shown.is_some_and(|n| n > 0)
    }

    /// The last of the command's lines, which holds its add button.
    pub(crate) fn last(&self) -> bool {
        self.shown.is_none_or(|n| n + 1 >= self.chips.len())
    }
}

/// A read-only row from [`Options::fixed`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FixedLine {
    pub label: String,
    pub keys: String,
    /// The Menu column's text ([`Options::sortable_columns`]): the row's group. `None` without the column.
    pub menu: Option<String>,
    /// The label of a catalog command now bound to the row's chord: drawn struck through.
    pub now_used_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Line {
    /// A group header, or in a tree ([`Area::tree`]) a menu: `key` names it in the dialog's open and closed groups,
    /// `depth` is its level in the tree (`None` for a flat group).
    Header {
        name: String,
        key: String,
        depth: Option<usize>,
        starts_closed: bool,
        collapsed: bool,
    },
    Row(Box<Row>),
    Fixed(FixedLine),
}

/// The lines for one query, area, filter and set of overrides.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Built {
    /// Changes on a rebuild, even when a binding edit leaves the same rows in the same order.
    pub revision: u64,
    pub lines: Vec<Line>,
    /// Command and fixed rows shown (headers not counted); 0 shows "No matching commands".
    pub matches: usize,
    /// Clash pairs in the whole keymap.
    pub clashes: usize,
    /// Shadow pairs in the whole keymap, shown as an information line.
    pub shadows: usize,
    /// The area shown is an app's own entry that lists no catalog entry at all, whatever the query and filter: its
    /// empty table says the category has no commands yet rather than that the search found nothing.
    pub category_empty: bool,
}

impl Built {
    /// The line index of a command's row.
    pub(crate) fn position(&self, command: &CommandRef) -> Option<usize> {
        self.lines.iter().position(|l| matches!(l, Line::Row(r) if r.command == *command))
    }

    /// The line index of a command's line that shows its chip `chip`: with [`Area::key_rows`] each later chip has a
    /// line of its own, else the command's row.
    pub(crate) fn position_at(&self, command: &CommandRef, chip: usize) -> Option<usize> {
        self.lines.iter().position(|l| matches!(l, Line::Row(r) if r.command == *command && r.shown == Some(chip))).or_else(|| self.position(command))
    }
}

/// What the lines were built from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct View<'a> {
    pub query: &'a str,
    /// Match Case: the query must be in a command's name with the exact case.
    pub match_case: bool,
    pub area: &'a AreaId,
    pub filter: Filter,
    pub collapsed: &'a BTreeSet<String>,
    /// The menus of a tree ([`Area::tree`]) opened while no search is typed; they start closed.
    pub opened: &'a BTreeSet<String>,
    /// The order a column header gave the rows; `None` lists them by menu, or as the area orders them.
    pub sort: Option<RowSort>,
}

#[derive(Clone, Debug, PartialEq)]
struct Key {
    query: String,
    match_case: bool,
    folder: Folder,
    area: AreaId,
    filter: Filter,
    collapsed: BTreeSet<String>,
    opened: BTreeSet<String>,
    overrides: Overrides,
    platform: Platform,
    /// The keymap's holds: the switch changes the bindings without changing the overrides.
    holds: bool,
    /// Each area's presentation, by id.
    presentation: Vec<Presentation>,
    /// The dialog's layout: a tree and the shortcut lines are the table's only.
    layout: Layout,
    sort: Option<RowSort>,
    /// The table has the Menu column ([`Options::sorts_columns`]).
    menus: bool,
}

/// How an area lists its rows, for [`Key::presentation`]: function addresses tell one order or rank function from
/// another.
#[derive(Clone, Debug, PartialEq)]
struct Presentation {
    id: &'static str,
    icons: bool,
    order: Option<usize>,
    tree: bool,
    tree_order: &'static [&'static str],
    tree_rank: Option<usize>,
    key_rows: bool,
}

/// The areas' presentation settings, for [`Key::presentation`].
fn presentation(options: &Options) -> Vec<Presentation> {
    options
        .areas
        .iter()
        .map(|a| Presentation {
            id: a.id,
            icons: a.show_icons,
            order: a.order.map(|f| f as usize),
            tree: a.tree,
            tree_order: a.tree_order,
            tree_rank: a.tree_rank.map(|f| f as usize),
            key_rows: a.key_rows,
        })
        .collect()
}

/// The built lines, rebuilt only when the view, the keymap's overrides or its holds, or an area's presentation change.
#[derive(Clone, Debug, Default)]
pub(crate) struct RowCache {
    key: Option<Key>,
    built: Built,
}

impl RowCache {
    pub(crate) fn get(&mut self, keymap: &Keymap, options: &Options, text: &Say, view: &View) -> &Built {
        let fresh = self.key.as_ref().is_some_and(|k| {
            k.query == view.query
                && k.match_case == view.match_case
                && k.folder == text.folder()
                && k.area == *view.area
                && k.filter == view.filter
                && k.collapsed == *view.collapsed
                && k.opened == *view.opened
                && k.platform == keymap.platform()
                && k.overrides == *keymap.overrides()
                && k.holds == keymap.holds()
                && k.presentation == presentation(options)
                && k.layout == options.layout
                && k.sort == view.sort
                && k.menus == options.sorts_columns()
        });
        if !fresh {
            let revision = self.built.revision.wrapping_add(1);
            self.built = build(keymap, options, text, view);
            self.built.revision = revision;
            self.key = Some(Key {
                query: view.query.to_string(),
                match_case: view.match_case,
                folder: text.folder(),
                area: view.area.clone(),
                filter: view.filter,
                collapsed: view.collapsed.clone(),
                opened: view.opened.clone(),
                overrides: keymap.overrides().clone(),
                platform: keymap.platform(),
                holds: keymap.holds(),
                presentation: presentation(options),
                layout: options.layout,
                sort: view.sort,
                menus: options.sorts_columns(),
            });
        }
        &self.built
    }
}

fn top_menu(b: &CommandDef) -> Option<&str> {
    b.paths.first().and_then(|p| p.first()).map(String::as_str)
}

fn is_tool(b: &CommandDef) -> bool {
    matches!(b.kind, CommandKind::Tool { .. })
}

/// The catalog entries the table lists ([`Options::visible`]).
fn listed<'k>(keymap: &'k Keymap, options: &Options) -> impl Iterator<Item = &'k CommandDef> + Clone {
    let visible = options.visible;
    keymap.catalog().iter().filter(move |b| visible.is_none_or(|f| f(b)))
}

/// The Show entries, in catalog order, leaving out areas with no rows; with [`Options::keep_empty_areas`], an app's
/// own entry stays in its declared order even when it lists nothing. With [`Options::own_areas`], only the app's own
/// entries and Fixed Keys; with [`Options::scope_areas`], Application and each declared panel scope in place of the
/// built-in areas.
pub(crate) fn areas(keymap: &Keymap, options: &Options, text: &Say) -> Vec<AreaEntry> {
    let mut out = if options.own_areas {
        Vec::new()
    } else if options.scope_areas {
        scope_areas(keymap, text)
    } else {
        built_in_areas(keymap, options, text)
    };
    let catalog = listed(keymap, options);
    for a in options.areas.iter().filter(|a| options.keep_empty_areas || catalog.clone().any(a.rows)) {
        out.push(AreaEntry { id: AreaId::App(a.id), label: text.segment(a.label).into_owned() });
    }
    if !options.fixed.is_empty() {
        out.push(AreaEntry { id: AreaId::Fixed, label: text.words().fixed_keys.as_str().to_owned() });
    }
    out
}

/// The app's own entry `area` names, when it names one.
pub(crate) fn app_area<'o>(options: &'o Options, area: &AreaId) -> Option<&'o Area> {
    match area {
        AreaId::App(id) => options.areas.iter().find(|a| a.id == *id),
        _ => None,
    }
}

/// The area that shows `b`'s row: All Commands when Show lists it, else the first listed area that holds the row.
pub(crate) fn area_of(areas: &[AreaEntry], b: &CommandDef, options: &Options) -> AreaId {
    if areas.iter().any(|area| area.id == AreaId::All) {
        return AreaId::All;
    }
    areas.iter().find(|area| in_area(&area.id, b, options)).map_or(AreaId::All, |area| area.id.clone())
}

/// All Commands, each menu, Tools, each panel and Other, leaving out areas with no rows.
fn built_in_areas(keymap: &Keymap, options: &Options, text: &Say) -> Vec<AreaEntry> {
    let catalog = listed(keymap, options);
    let mut out = vec![AreaEntry { id: AreaId::All, label: text.words().all_commands.as_str().to_owned() }];
    let mut menus: Vec<&str> = Vec::new();
    for m in catalog.clone().filter_map(top_menu) {
        if !menus.contains(&m) {
            menus.push(m);
        }
    }
    for m in menus {
        let label = text.words().menu_menu.fill(&[("menu", &text.segment(m))]);
        out.push(AreaEntry { id: AreaId::Menu(m.to_string()), label });
    }
    if catalog.clone().any(is_tool) {
        out.push(AreaEntry { id: AreaId::Tools, label: text.words().tools.as_str().to_owned() });
    }
    let mut panels: Vec<&str> = keymap.scopes().panels().iter().map(String::as_str).collect();
    for b in catalog.clone().filter(|b| !b.scope.is_app()) {
        if !panels.contains(&b.scope.as_str()) {
            panels.push(b.scope.as_str());
        }
    }
    for p in panels.into_iter().filter(|p| catalog.clone().any(|b| b.scope.as_str() == *p)) {
        out.push(AreaEntry { id: AreaId::Panel(p.to_string()), label: panel_label(text, keymap.scopes(), p) });
    }
    if catalog.clone().any(|b| top_menu(b).is_none() && !is_tool(b)) {
        out.push(AreaEntry { id: AreaId::Other, label: text.words().other.as_str().to_owned() });
    }
    out
}

/// Application, then each panel scope the keymap declares, in its order, whether it has rows yet or not.
fn scope_areas(keymap: &Keymap, text: &Say) -> Vec<AreaEntry> {
    let mut out = vec![AreaEntry { id: AreaId::Application, label: text.words().application.as_str().to_owned() }];
    out.extend(
        keymap
            .scopes()
            .panels()
            .iter()
            .map(|panel| AreaEntry { id: AreaId::Panel(panel.to_string()), label: panel_label(text, keymap.scopes(), panel) }),
    );
    out
}

fn panel_label(text: &Say, scopes: &craft_keymap::Scopes, panel: &str) -> String {
    text.words().panel_panel.fill(&[("panel", &text.panel_name(scopes, panel))])
}

fn in_area(area: &AreaId, b: &CommandDef, options: &Options) -> bool {
    match area {
        AreaId::All => true,
        // Scope areas pick the context, as production's Commands list did: each lists every command, whose shortcut
        // cells name the scope of each binding outside the command's own.
        AreaId::Application | AreaId::Panel(_) if options.scope_areas => true,
        AreaId::Application => b.scope.is_app(),
        AreaId::Menu(m) => top_menu(b) == Some(m.as_str()),
        AreaId::Tools => is_tool(b),
        AreaId::Panel(p) => b.scope.as_str() == p,
        AreaId::Other => top_menu(b).is_none() && !is_tool(b),
        AreaId::App(id) => options.areas.iter().any(|a| a.id == *id && (a.rows)(b)),
        AreaId::Fixed => false,
    }
}

/// The first id segment, capitalized: `layer.lock` → `Layer`.
fn id_group(id: &str) -> String {
    let first = id.split('.').next().unwrap_or(id);
    let mut chars = first.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// A row's group header (`None`: no header) with its rank among groups, and how many path parts
/// the header stands for.
pub(crate) fn group(area: &AreaId, b: &CommandDef, submenus: bool, text: &Say, scopes: &craft_keymap::Scopes) -> (u8, Option<String>, usize) {
    let path = b.paths.first().map(Vec::as_slice).unwrap_or_default();
    let menu = |depth| path.first().map(|m| (0, Some(text.segment(m).into_owned()), depth));
    match area {
        AreaId::All => menu(1).unwrap_or_else(|| {
            if let CommandKind::Tool { .. } = b.kind {
                (1, Some(text.words().tools.as_str().to_owned()), 0)
            } else if !b.scope.is_app() {
                (2, Some(panel_label(text, scopes, b.scope.as_str())), 0)
            } else {
                (3, Some(text.words().other.as_str().to_owned()), 0)
            }
        }),
        AreaId::Menu(_) if submenus && path.len() >= 3 => (0, path.get(1).map(|s| text.segment(s).into_owned()), 2),
        AreaId::Menu(_) => (0, None, 1),
        AreaId::Tools => match &b.kind {
            CommandKind::Tool { group: Some(g) } => (0, Some(text.segment(g).into_owned()), usize::MAX),
            _ => (0, None, usize::MAX),
        },
        AreaId::Other => (0, Some(id_group(&b.command.id)), usize::MAX),
        AreaId::Application | AreaId::Panel(_) | AreaId::App(_) | AreaId::Fixed => menu(1).unwrap_or((0, None, usize::MAX)),
    }
}

/// Between the parts of a menu path, where a row names it.
pub(crate) const PATH_SEPARATOR: &str = " \u{203a} ";

/// The Menu column's text for `b`: the menus over it, from the top; for a command in no menu the group `area` lists it
/// under, else the one All Commands does (Tools, its panel, Other).
fn menu_of(area: &AreaId, b: &CommandDef, text: &Say, scopes: &craft_keymap::Scopes) -> String {
    let path = b.paths.first().map(Vec::as_slice).unwrap_or_default();
    match path.split_last() {
        Some((_, menus)) if !menus.is_empty() => menus.iter().map(|menu| text.segment(menu)).collect::<Vec<_>>().join(PATH_SEPARATOR),
        _ => group(area, b, false, text, scopes).1.or_else(|| group(&AreaId::All, b, false, text, scopes).1).unwrap_or_default(),
    }
}

/// Where a shortcut stands in the shortcut column's order: by its key, so the shortcuts of one key come together, then
/// the ones with fewer modifiers first. Mouse shortcuts come after the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Key(KeyName, usize, Reverse<Mods>, PressKind),
    Click(Button, Option<KeyName>, usize, Reverse<Mods>),
}

impl Place {
    fn of(trigger: Trigger, platform: Platform) -> Place {
        let held = |mods: Mods| [mods.cmd, mods.ctrl, mods.alt, mods.shift].into_iter().filter(|held| *held).count();
        match trigger.effective(platform) {
            Trigger::Keys { chord, press } => Place::Key(chord.key, held(chord.mods), Reverse(chord.mods), press),
            Trigger::Click(click) => Place::Click(click.button, click.key, held(click.mods), Reverse(click.mods)),
        }
    }
}

/// `order`, turned round when the rows sort descending.
fn turned(order: Ordering, sort: RowSort) -> Ordering {
    if sort.descending { order.reverse() } else { order }
}

/// Sorts `rows` by the column `sort` names. By shortcut a row stands where its first shortcut does, and the rows with
/// no shortcut come last in both directions, by name.
fn sort_rows(rows: &mut [Row], sort: RowSort, platform: Platform, names: &Collator) {
    let by_name = |a: &Row, b: &Row| names.compare(&a.label, &b.label).then(a.index.cmp(&b.index));
    let place = |row: &Row| row.chips.first().map(|chip| Place::of(chip.binding.trigger, platform));
    rows.sort_by(|a, b| match sort.by {
        SortBy::Command => turned(by_name(a, b), sort),
        SortBy::Shortcut => match (place(a), place(b)) {
            (Some(a_at), Some(b_at)) => turned(a_at.cmp(&b_at), sort).then_with(|| by_name(a, b)),
            (a_at, b_at) => a_at.is_none().cmp(&b_at.is_none()).then_with(|| by_name(a, b)),
        },
    });
}

/// Sorts the Fixed Keys rows, each with its chord if it has one, by the column `sort` names: by shortcut the rows with a
/// chord as [`sort_rows`] orders commands, then the ones whose keys are only a text (a wheel, a range of digits), by it.
fn sort_fixed(rows: &mut [(Option<Trigger>, FixedLine)], sort: RowSort, platform: Platform, names: &Collator) {
    let place = |chord: Option<Trigger>| chord.map(|chord| Place::of(chord, platform));
    rows.sort_by(|(a_chord, a), (b_chord, b)| {
        let by_name = || names.compare(&a.label, &b.label);
        match sort.by {
            SortBy::Command => turned(by_name(), sort),
            SortBy::Shortcut => match (place(*a_chord), place(*b_chord)) {
                (Some(a_at), Some(b_at)) => turned(a_at.cmp(&b_at), sort).then_with(by_name),
                (None, None) => turned(names.compare(&a.keys, &b.keys), sort).then_with(by_name),
                (a_at, b_at) => a_at.is_none().cmp(&b_at.is_none()),
            },
        }
    });
}

/// What a query asks for: the text folded by the env's `Folder`, and the trigger it spells, if any. With Match
/// Case, the text as typed, which only names match.
struct Query {
    matcher: craft_i18n::matcher::Matcher,
    trigger: Option<Trigger>,
    exact: Option<String>,
}

impl Query {
    fn new(q: &str, match_case: bool, platform: Platform, folder: &Folder) -> Query {
        let matcher = craft_i18n::matcher::Matcher::new(folder, q.trim());
        let trigger = Trigger::parse(q.trim()).ok().map(|t| t.effective(platform));
        let exact = match_case.then(|| q.trim().to_owned());
        Query { matcher, trigger, exact }
    }

    /// Whether the query lists everything: nothing left after folding, and with Match Case nothing typed either.
    fn is_empty(&self) -> bool {
        self.matcher.is_empty() && self.exact.as_deref().is_none_or(str::is_empty)
    }

    fn hit(&self, s: &str) -> bool {
        self.matcher.score(s).is_some()
    }

    /// With Match Case: whether one of `names` contains the query with the exact case.
    fn exact_hit(&self, names: &[&str]) -> Option<bool> {
        self.exact.as_deref().map(|q| names.iter().any(|name| name.contains(q)))
    }

    /// Label, aliases, path parts and id, as written and translated, and a panel command's scope as the editor shows it
    /// (its label, not its id); then the bindings: the same
    /// effective trigger when the query spells one, else their canonical or display text. A query
    /// that spells a chord (`cmd+s`, `⌘S`) does not also match longer chords containing its text.
    fn matches(&self, b: &CommandDef, bindings: &[Binding], text: &Say, scopes: &craft_keymap::Scopes, platform: Platform) -> bool {
        if self.is_empty() {
            return true;
        }
        if let Some(hit) = self.exact_hit(&[&b.label, &text.command(b)]) {
            return hit;
        }
        let named = self.hit(&b.label)
            || self.hit(&text.command(b))
            || b.aliases.iter().any(|a| self.hit(a))
            || b.paths.iter().flatten().any(|s| self.hit(s) || self.hit(&text.segment(s)))
            || self.hit(&b.command.id)
            || (!b.scope.is_app() && self.hit(&text.panel_name(scopes, b.scope.as_str())));
        named
            || match self.trigger {
                Some(t) => bindings.iter().any(|x| x.trigger.effective(platform) == t),
                None => bindings.iter().any(|x| {
                    self.hit(&x.trigger.to_string()) || self.hit(&x.trigger.display(platform)) || self.hit(&text.trigger(&x.trigger, platform))
                }),
            }
    }
}

/// Count non-held triggers within tool groups to mark keys that cycle.
fn tool_key_counts<'a>(keymap: &Keymap, catalog: &'a [CommandDef], bindings: &[Vec<Binding>]) -> HashMap<(Option<&'a str>, Trigger), usize> {
    let platform = keymap.platform();
    let mut counts = HashMap::new();
    for (b, list) in catalog.iter().zip(bindings) {
        if let CommandKind::Tool { group } = &b.kind {
            for x in list.iter().filter(|x| !x.trigger.is_hold()) {
                *counts.entry((group.as_deref().filter(|_| !keymap.shares_tool_keys()), x.trigger.effective(platform))).or_default() += 1;
            }
        }
    }
    counts
}

fn build(keymap: &Keymap, options: &Options, text: &Say, view: &View) -> Built {
    let platform = keymap.platform();
    let catalog = keymap.catalog();
    let mut built = Built::default();
    let mut clashing: HashSet<String> = HashSet::new();
    for c in keymap.conflicts().into_iter().filter(|c| !keymap.twins_in(c)) {
        match c.kind {
            ConflictKind::Clash => {
                built.clashes += 1;
                clashing.insert(c.a.0.key());
                clashing.insert(c.b.0.key());
            }
            ConflictKind::Shadow => built.shadows += 1,
            _ => {}
        }
    }
    let query = Query::new(view.query, view.match_case, platform, &text.folder());
    if *view.area == AreaId::Fixed {
        build_fixed(keymap, options, text, view, &query, &mut built);
        return built;
    }
    let selected_areas: Vec<_> = match view.area {
        AreaId::App(id) => options.areas.iter().filter(|a| a.id == *id).collect(),
        _ => Vec::new(),
    };
    let selected_area = selected_areas.first().copied();
    let in_selected_area = |b: &CommandDef| match view.area {
        AreaId::App(_) => selected_areas.iter().any(|a| (a.rows)(b)),
        _ => in_area(view.area, b, options),
    };
    let order_fn = selected_area.and_then(|a| a.order);
    let show_icons = selected_area.is_some_and(|a| a.show_icons);
    // An app's own entry that lists no catalog entry at all: its empty table says the category has none yet, which a
    // query that finds nothing does not. A built-in entry with no rows keeps today's message.
    built.category_empty = matches!(view.area, AreaId::App(_)) && !listed(keymap, options).any(in_selected_area);

    let bindings: Vec<Vec<Binding>> = catalog.iter().map(|b| keymap.bindings(&b.command)).collect();
    let tool_keys = tool_key_counts(keymap, catalog, &bindings);
    // The tree and the shortcut lines are the table's: the Commands list of `Layout::CommandLists` is one flat entry
    // per command, with no header to open.
    let own = app_area(options, view.area).filter(|_| options.layout == Layout::Table);
    let key_rows = own.is_some_and(|area| area.key_rows);
    let menus = options.sorts_columns();
    // Sorted by a column header, the rows are one list, whatever groups, tree or order the area gives them.
    let mut flat: Vec<Row> = Vec::new();
    // An entry listed as a tree gathers its rows with their menus and its rank first, and places them once sorted.
    let mut tree_rows: Option<Vec<(usize, Vec<String>, Row)>> = own.is_some_and(|area| area.tree).then(Vec::new);
    let submenus = match view.area {
        AreaId::Menu(m) => listed(keymap, options).any(|b| top_menu(b) == Some(m.as_str()) && b.paths.first().is_some_and(|p| p.len() >= 3)),
        _ => false,
    };

    // Groups in first-seen order within their rank.
    let mut groups: Vec<(u8, Option<String>, Vec<Row>)> = Vec::new();
    for (index, (b, list)) in catalog.iter().zip(&bindings).enumerate() {
        let hidden = options.visible.is_some_and(|f| !f(b));
        if hidden || !in_selected_area(b) || !query.matches(b, list, text, keymap.scopes(), platform) {
            continue;
        }
        let key = b.command.key();
        let changed = keymap.overrides().get(&key).is_some();
        let conflict = clashing.contains(&key);
        let keep = match view.filter {
            Filter::All => true,
            Filter::WithShortcut => !list.is_empty(),
            Filter::Changed => changed,
            Filter::Conflicts => conflict,
        };
        if !keep {
            continue;
        }
        let (mut rank, mut header, depth) = group(view.area, b, submenus, text, keymap.scopes());
        if order_fn.is_some() {
            rank = 0;
            header = None;
        }
        let path = b.paths.first().map(Vec::as_slice).unwrap_or_default();
        let menu = menus.then(|| menu_of(view.area, b, text, keymap.scopes()));
        let prefix = if menus {
            Vec::new()
        } else {
            path.get(depth..path.len().saturating_sub(1)).unwrap_or_default().iter().map(|s| text.segment(s).into_owned()).collect()
        };
        let defaults = &b.defaults;
        let chip = |x: &Binding| {
            let mut t = text.trigger(&x.trigger, platform);
            if x.scope_or(&b.scope) != &b.scope {
                let scope = text.panel_name(keymap.scopes(), x.scope_or(&b.scope).as_str());
                let s = text.words().chord_scope.fill(&[("chord", &t), ("scope", &scope)]);
                t = around_chord(text.rtl(), &s, &t);
            }
            Chip { binding: x.clone(), text: t, changed: !defaults.contains(x) }
        };
        let click_column = options.clicks == super::ClickCells::Column;
        let chips = list.iter().filter(|x| !x.trigger.is_hold() && !(click_column && x.trigger.is_click())).map(chip).collect();
        let hold_chips = list.iter().filter(|x| x.trigger.is_hold()).map(chip).collect();
        let click_chips = if click_column { list.iter().filter(|x| x.trigger.is_click()).map(chip).collect() } else { Vec::new() };
        let gesture = b.kind.is_gesture();
        let cycles = match &b.kind {
            CommandKind::Tool { group } => list.iter().filter(|x| !x.trigger.is_hold()).any(|x| {
                tool_keys.get(&(group.as_deref().filter(|_| !keymap.shares_tool_keys()), x.trigger.effective(platform))).is_some_and(|n| *n > 1)
            }),
            _ => false,
        };
        let unparsed = keymap.unparsed_texts(&b.command).into_iter().map(str::to_owned).collect();
        let order = order_fn.and_then(|f| f(b));
        let row = Row {
            index,
            command: b.command.clone(),
            key,
            label: text.command(b),
            icon: if show_icons { b.icon.as_deref().map(str::to_owned) } else { None },
            order,
            prefix,
            menu,
            chips,
            hold_chips,
            click_chips,
            gesture,
            unparsed,
            changed,
            cycles,
            conflict,
            depth: 0,
            shown: None,
        };
        if view.sort.is_some() {
            flat.push(row);
            continue;
        }
        if let Some(tree_rows) = tree_rows.as_mut() {
            let rank = own.and_then(|area| area.tree_rank).map_or(0, |rank| rank(b));
            let menus = path.get(..path.len().saturating_sub(1)).unwrap_or_default().to_vec();
            // The menus above the command are rows of the tree, not a dim path before its name.
            tree_rows.push((rank, menus, Row { prefix: Vec::new(), ..row }));
            continue;
        }
        match groups.iter_mut().find(|(r, h, _)| *r == rank && *h == header) {
            Some((_, _, rows)) => rows.push(row),
            None => groups.push((rank, header, vec![row])),
        }
    }
    if let Some(sort) = view.sort {
        sort_rows(&mut flat, sort, platform, text.collator());
        built.matches = flat.len();
        for row in flat {
            push_row(&mut built.lines, row, key_rows);
        }
        return built;
    }
    if let Some(mut tree_rows) = tree_rows {
        // A stable sort: commands of one rank keep catalog order.
        tree_rows.sort_by_key(|(rank, _, _)| *rank);
        let mut tree = Tree::default();
        for (_, menus, row) in tree_rows {
            tree.insert(&menus, row);
        }
        tree.order(own.map_or(&[], |area| area.tree_order));
        tree.emit(&mut built, &mut Vec::new(), text, view, !query.is_empty(), key_rows);
        return built;
    }
    groups.sort_by_key(|(rank, _, _)| *rank);
    for (_, header, mut rows) in groups {
        if order_fn.is_some() {
            rows.sort_by_key(|r| (r.order.is_none(), r.order));
        } else if options.sort_by_label {
            rows.sort_by_cached_key(|r| r.label.to_lowercase());
        }
        built.matches += rows.len();
        let collapsed = header.as_ref().is_some_and(|h| view.collapsed.contains(h));
        if let Some(name) = header {
            built.lines.push(Line::Header { key: name.clone(), name, depth: None, starts_closed: false, collapsed });
        }
        if !collapsed {
            for row in rows {
                push_row(&mut built.lines, row, key_rows);
            }
        }
    }
    built
}

/// Pushes a command's row; with `key_rows`, one line per shortcut, the later ones with an empty command cell.
fn push_row(lines: &mut Vec<Line>, row: Row, key_rows: bool) {
    if !key_rows || row.chips.len() < 2 {
        lines.push(Line::Row(Box::new(row)));
        return;
    }
    for n in 0..row.chips.len() {
        lines.push(Line::Row(Box::new(Row { shown: Some(n), ..row.clone() })));
    }
}

/// The key a tree's menu is opened and closed by: its path, apart from every flat group's name.
pub(crate) fn tree_key(path: &[String]) -> String {
    let mut key = String::from("\u{1f}tree");
    for part in path {
        key.push('\u{1f}');
        key.push_str(part);
    }
    key
}

/// The commands of an entry listed as a tree ([`Area::tree`]): the menus and commands of one level, each where its
/// first command comes in the catalog, as the menu bar orders them.
#[derive(Default)]
struct Tree {
    entries: Vec<TreeEntry>,
}

enum TreeEntry {
    Menu(String, Tree),
    Row(Box<Row>),
}

impl Tree {
    /// Adds `row` under the menus `path` names, from the top level down.
    fn insert(&mut self, path: &[String], row: Row) {
        let Some((first, rest)) = path.split_first() else {
            self.entries.push(TreeEntry::Row(Box::new(row)));
            return;
        };
        let at = match self.entries.iter().position(|entry| matches!(entry, TreeEntry::Menu(name, _) if name == first)) {
            Some(at) => at,
            None => {
                self.entries.push(TreeEntry::Menu(first.clone(), Tree::default()));
                self.entries.len() - 1
            }
        };
        if let Some(TreeEntry::Menu(_, menu)) = self.entries.get_mut(at) {
            menu.insert(rest, row);
        }
    }

    /// Puts the top-level menus in `menus`' order, a menu it leaves out after them and a command outside every menu
    /// last, each kind keeping catalog order.
    fn order(&mut self, menus: &[&str]) {
        if menus.is_empty() {
            return;
        }
        self.entries.sort_by_key(|entry| match entry {
            TreeEntry::Menu(name, _) => menus.iter().position(|menu| menu == name).unwrap_or(menus.len()),
            TreeEntry::Row(_) => menus.len() + 1,
        });
    }

    /// The commands under this level, the ones in closed menus too.
    fn count(&self) -> usize {
        self.entries.iter().map(|entry| if let TreeEntry::Menu(_, menu) = entry { menu.count() } else { 1 }).sum()
    }

    /// Pushes this level's lines at the depth `path` gives: a menu's header, and its lines while it is open. With no
    /// search a menu is open once opened; a search shows every menu over a hit open until it is closed.
    fn emit(self, built: &mut Built, path: &mut Vec<String>, text: &Say, view: &View, searching: bool, key_rows: bool) {
        let depth = path.len();
        for entry in self.entries {
            match entry {
                TreeEntry::Row(row) => {
                    built.matches += 1;
                    push_row(&mut built.lines, Row { depth, ..*row }, key_rows);
                }
                TreeEntry::Menu(segment, menu) => {
                    let mut name = text.segment(&segment).into_owned();
                    path.push(segment);
                    let key = tree_key(path);
                    let collapsed = if searching { view.collapsed.contains(&key) } else { !view.opened.contains(&key) };
                    // A submenu's name ends in ">", as the reference lists it; a top-level menu's does not.
                    if depth > 0 {
                        name.push('>');
                    }
                    built.lines.push(Line::Header { name, key, depth: Some(depth), starts_closed: !searching, collapsed });
                    if collapsed {
                        built.matches += menu.count();
                    } else {
                        menu.emit(built, path, text, view, searching, key_rows);
                    }
                    path.pop();
                }
            }
        }
    }
}

fn build_fixed(keymap: &Keymap, options: &Options, text: &Say, view: &View, query: &Query, built: &mut Built) {
    if matches!(view.filter, Filter::Changed | Filter::Conflicts) {
        return;
    }
    let platform = keymap.platform();
    let menus = options.sorts_columns();
    let mut flat: Vec<(Option<Trigger>, FixedLine)> = Vec::new();
    let mut groups: Vec<(&str, Vec<FixedLine>)> = Vec::new();
    for f in &options.fixed {
        if !query.is_empty()
            && !query.exact_hit(&[&f.label]).unwrap_or_else(|| {
                query.hit(&f.label)
                    || query.hit(&f.keys)
                    || query.hit(&f.group)
                    || query.trigger.is_some_and(|t| f.chord.is_some_and(|c| c.effective(platform) == t))
            })
        {
            continue;
        }
        let now_used_by = f.chord.and_then(|c| {
            let c = c.effective(platform);
            keymap.catalog().iter().find(|b| keymap.bindings(&b.command).iter().any(|x| x.trigger.effective(platform) == c)).map(|b| text.command(b))
        });
        let line = FixedLine { label: f.label.clone(), keys: f.keys.clone(), menu: menus.then(|| f.group.clone()), now_used_by };
        if view.sort.is_some() {
            flat.push((f.chord, line));
            continue;
        }
        match groups.iter_mut().find(|(g, _)| *g == f.group) {
            Some((_, lines)) => lines.push(line),
            None => groups.push((&f.group, vec![line])),
        }
    }
    if let Some(sort) = view.sort {
        sort_fixed(&mut flat, sort, platform, text.collator());
        built.matches = flat.len();
        built.lines.extend(flat.into_iter().map(|(_, line)| Line::Fixed(line)));
        return;
    }
    for (name, lines) in groups {
        built.matches += lines.len();
        let collapsed = view.collapsed.contains(name);
        built.lines.push(Line::Header { name: name.to_string(), key: name.to_string(), depth: None, starts_closed: false, collapsed });
        if !collapsed {
            built.lines.extend(lines.into_iter().map(Line::Fixed));
        }
    }
}
