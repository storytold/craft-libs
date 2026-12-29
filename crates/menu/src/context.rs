//! The rows of the app's menu model as command rows, for the bar's menus and for context menus.
//!
//! A row is a [`MenuItem`] bound to the item's command: its enabled state, check mark and chord follow the
//! command, the model supplies the label, mnemonic, tint and tooltip, and choosing it fires the command with
//! [`craft_ui::runtime::commands::FireSource::Menu`]. [`Builtin::Quit`] and [`Builtin::Minimize`] are local rows
//! that act on the root window through the runtime.

use craft_behavior::IconId;
use craft_keymap::mnemonic::{self, Own};
use craft_keymap::{CommandRef, Platform};
use craft_theme::Srgba;
use craft_ui::contract::{Props as _, Show as _, TooltipSpec};
use craft_ui::display::Divider;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::pointer;
use craft_ui::runtime::windows::{WindowAction, WindowHost};
use craft_ui::runtime::{commands, frame};
use egui::{Ui, ViewportId};

use crate::bar::keymap_platform;
use crate::keymap::ItemState;
use crate::layout::{Target, writes_label};
use crate::model::{Builtin, Document, Item, ItemKind, Node};

/// What draws the body of a submenu the app draws: it gets the submenu's content key ([`Node::custom_content`]) and the body's `Ui`.
pub(crate) type Drawer<'a> = &'a dyn Fn(&str, &mut Ui);

/// What gives an item's state as its row is drawn ([`rows_with_state`], [`crate::MenuBarUi::state`]).
pub(crate) type StateFn<'a> = &'a dyn Fn(&CommandRef) -> ItemState;

/// Shows `nodes` as rows of the menu body `ui` is in: a context menu's
/// (`Menu::context(label, &response).show(ui, |ui, _| craft_menu::context::rows(ui, &nodes))`) or any other menu's.
///
/// A [`Node::Item`] is a command row, a [`Node::Separator`] a divider, a [`Node::Heading`] a caption that takes no
/// mnemonic letter and a [`Node::Submenu`] a submenu row;
/// AppKit's own items ([`Node::Standard`]) are left out. The chord of a row without a binding is the item's own
/// shortcut, written for the shell's operating system.
pub fn rows(ui: &mut Ui, nodes: &[Node]) {
    rows_with_icons(ui, nodes, |_| None);
}

/// Shows the menu rows with optional leading icons supplied by the caller for this menu and its
/// submenus. An item without an override uses its command's icon.
pub fn rows_with_icons(ui: &mut Ui, nodes: &[Node], icon: fn(&Item) -> Option<IconId>) {
    let env = Env::of(ui);
    let mut rows = Rows::new(Target::of_shell(env.view().shell())).cjk(cjk(&env));
    rows.item_icon = Some(icon);
    let labels = rows.level_labels(nodes, rows.platform(ui), env.view().keyboard_layout());
    rows.show(ui, nodes, &labels);
}

/// [`rows`], with each item's state asked of `state` as its row is drawn, for an app that keeps no state in the
/// model ([`crate::apply_state`]). The state's enabled, checked and title combine with the item as `apply_state`
/// combines them: `checked` makes a plain item a check item and selects or clears a radio item, a mixed item keeps its
/// dash, and a title replaces the label, except on items tagged About, Settings or Quit, whose label the bar's layout
/// writes: a context menu keeps their label too. The built-in items are not asked.
///
/// Only the rows drawn are asked, each time they are drawn. The rows of a closed submenu are not, so a submenu row is
/// greyed by the model alone (its own `enabled` and the items the model disables): a submenu whose rows `state`
/// disables still opens, and shows them greyed.
///
/// Called inside a memoized view of the app's own (a `MemoView`), a pass that replays the view shows the state of
/// its last run: such a view must run in every pass while the menu is open, as [`crate::MenuBarUi::state`] makes the
/// bar do.
pub fn rows_with_state(ui: &mut Ui, nodes: &[Node], state: &dyn Fn(&CommandRef) -> ItemState) {
    let env = Env::of(ui);
    let rows = Rows::new(Target::of_shell(env.view().shell())).cjk(cjk(&env)).state(Some(state));
    let labels = rows.level_labels(nodes, rows.platform(ui), env.view().keyboard_layout());
    rows.show(ui, nodes, &labels);
}

/// The text a menu level shows for its nodes, parallel to them: what [`LevelLabels::build`] works out once for a
/// model, so a pass that shows the menu again writes none of it.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct LevelLabels {
    rows: Vec<RowLabels>,
}

/// One node's text: its label as the menu shows it (markers escaped, mnemonic marked), the letter it takes without
/// showing it, the item's shortcut text, and the text of a submenu's own level. Separators and AppKit's items hold
/// empty text.
#[derive(Debug, Default, PartialEq)]
struct RowLabels {
    label: Shown,
    shortcut: Option<String>,
    children: LevelLabels,
}

/// The text of a bar: its titles as the bar shows them and the text of each menu's rows.
#[derive(Debug, PartialEq)]
pub(crate) struct BarLabels {
    pub(crate) titles: Vec<Shown>,
    pub(crate) menus: Vec<LevelLabels>,
}

/// A label as its menu shows it, and the letter it takes without a marker in the label: the English letter of a
/// translated label with no letter of its own in a script that writes none after it (Cyrillic, Greek, Arabic…), or the
/// fixed letter of a row ([`Rows::fixed`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    pub(crate) label: String,
    pub(crate) hidden: Option<Own>,
}

/// Whether the interface language of `env`'s scope is written in a CJK script.
pub(crate) fn cjk(env: &Env) -> bool {
    let code = env.view().host().map_or("en", |host| host.language_code());
    craft_i18n::scripts(code).first().is_some_and(|script| script.cjk())
}

/// How the rows of a menu are written: the target that names the shortcuts, the app's preferred mnemonic letters and
/// whether the interface language is CJK.
pub(crate) struct Rows<'a> {
    target: Target,
    /// Whether a label with no letter of its own shows its English label's letter after it.
    cjk: bool,
    preferred: &'a [(&'a str, char)],
    /// The rows whose letter is exactly the given one, or none ([`crate::MenuBarUi::fixed_mnemonics`]).
    fixed: &'a [(&'a str, Option<char>)],
    /// Whether rows show their command's icon.
    icons: bool,
    item_icon: Option<fn(&Item) -> Option<IconId>>,
    /// Whether rows are a text line tall.
    compact: bool,
    /// Draws the content of a submenu the app draws ([`Node::custom_content`]), by its key.
    custom: Option<Drawer<'a>>,
    /// Gives each drawn item's state, in place of the model's ([`rows_with_state`]).
    state: Option<StateFn<'a>>,
    /// The open documents, whose items `state` is not asked for.
    documents: &'a [Document],
}

impl<'a> Rows<'a> {
    pub(crate) fn new(target: Target) -> Self {
        Rows {
            target,
            cjk: false,
            preferred: &[],
            fixed: &[],
            icons: true,
            item_icon: None,
            compact: false,
            custom: None,
            state: None,
            documents: &[],
        }
    }

    pub(crate) fn state(mut self, state: Option<StateFn<'a>>) -> Self {
        self.state = state;
        self
    }

    pub(crate) fn documents(mut self, documents: &'a [Document]) -> Self {
        self.documents = documents;
        self
    }

    pub(crate) fn cjk(mut self, on: bool) -> Self {
        self.cjk = on;
        self
    }

    pub(crate) fn icons(mut self, on: bool) -> Self {
        self.icons = on;
        self
    }

    pub(crate) fn compact(mut self, on: bool) -> Self {
        self.compact = on;
        self
    }

    pub(crate) fn custom(mut self, custom: Option<Drawer<'a>>) -> Self {
        self.custom = custom;
        self
    }

    pub(crate) fn preferred(mut self, preferred: &'a [(&'a str, char)]) -> Self {
        self.preferred = preferred;
        self
    }

    pub(crate) fn fixed(mut self, fixed: &'a [(&'a str, Option<char>)]) -> Self {
        self.fixed = fixed;
        self
    }

    /// The labels of `siblings` as their menu shows them: markers escaped and the app's preferred letter marked. A
    /// label with no letter or digit of its own takes its English label's letter: in a CJK language shown after it,
    /// "文件(&F)", the convention there; in any other script hidden, so Alt+F still opens "Файл". `key` names each
    /// sibling for the preferred letters, `english` asks for its English label.
    pub(crate) fn labels<T>(
        &self,
        siblings: &[T],
        label: impl Fn(&T) -> &str,
        key: impl Fn(&T) -> &str,
        english: impl Fn(&T) -> Option<String>,
    ) -> Vec<Shown> {
        let english: Vec<String> = siblings.iter().map(|sibling| english(sibling).unwrap_or_default()).collect();
        let english_refs: Vec<&str> = english.iter().map(String::as_str).collect();
        let letters = mnemonic::assign(&english_refs, &craft_i18n::Folder::new("en"));
        siblings
            .iter()
            .zip(letters)
            .map(|(sibling, letter)| {
                let text = label(sibling);
                let escaped = text.replace('&', "&&");
                let typed = text.chars().any(|c| c.is_ascii_alphanumeric());
                match letter.filter(|_| !typed) {
                    Some((letter, _)) if self.cjk => Shown { label: with_key(&escaped, letter), hidden: None },
                    Some((letter, _)) => Shown { label: escaped, hidden: Some(Own::Letter(letter)) },
                    None => {
                        let label = match self.preferred_letter(key(sibling)) {
                            Some(letter) => marked(&escaped, letter),
                            None => escaped,
                        };
                        Shown { label, hidden: None }
                    }
                }
            })
            .collect()
    }

    fn preferred_letter(&self, key: &str) -> Option<char> {
        self.preferred.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
    }

    /// The text of the row `node`, labelled `title` where given, with its fixed letter: none for a row without one or
    /// whose label lacks it. It comes before the English letter of a translated label.
    fn fixed_row(&self, node: &Node, title: Option<&str>) -> Option<Shown> {
        let (key, text) = match node {
            Node::Item(item) => (item.command.id.as_str(), title.unwrap_or(item.label.as_str())),
            Node::Submenu { label, .. } => (label.as_str(), label.as_str()),
            _ => return None,
        };
        let own = match self.fixed.iter().find(|(k, _)| *k == key)?.1 {
            Some(letter) => text.chars().any(|c| c.eq_ignore_ascii_case(&letter)).then_some(Own::Shared(letter))?,
            None => Own::Unlettered,
        };
        Some(Shown { label: text.replace('&', "&&"), hidden: Some(own) })
    }

    /// The label a node shows as the menu's sibling, for the preferred letters and the English labels.
    pub(crate) fn node_labels(&self, nodes: &[Node]) -> Vec<Shown> {
        self.node_labels_titled(nodes, &[])
    }

    /// [`Rows::node_labels`] with `titles[i]`, where given, in place of the label of item `nodes[i]`.
    fn node_labels_titled(&self, nodes: &[Node], titles: &[Option<&str>]) -> Vec<Shown> {
        let shown: Vec<(&Node, Option<&str>)> =
            nodes.iter().enumerate().filter(|(_, node)| !takes_no_letter(node)).map(|(at, node)| (node, titles.get(at).copied().flatten())).collect();
        let mut labels = self
            .labels(
                &shown,
                |(node, title)| match node {
                    Node::Item(item) => title.unwrap_or(item.label.as_str()),
                    Node::Submenu { label, .. } => label.as_str(),
                    _ => "",
                },
                |(node, _)| match node {
                    Node::Item(item) => item.command.id.as_str(),
                    Node::Submenu { label, .. } => label.as_str(),
                    _ => "",
                },
                |(node, _)| match node {
                    Node::Item(item) => item.english.clone(),
                    Node::Submenu { english, .. } => english.clone(),
                    _ => None,
                },
            )
            .into_iter();
        let mut titles = titles.iter().copied().chain(std::iter::repeat(None));
        nodes
            .iter()
            .map(|node| {
                let title = titles.next().flatten();
                if takes_no_letter(node) {
                    return Shown::default();
                }
                let label = labels.next().unwrap_or_default();
                self.fixed_row(node, title).unwrap_or(label)
            })
            .collect()
    }

    /// The text of `nodes` and of every submenu below them, with shortcuts written for `platform` and
    /// their keys named as `layout` labels them.
    pub(crate) fn level_labels(&self, nodes: &[Node], platform: Platform, layout: &craft_keymap::Layout) -> LevelLabels {
        let labels = self.node_labels(nodes);
        let rows = nodes
            .iter()
            .zip(labels)
            .map(|(node, label)| match node {
                Node::Item(item) => RowLabels {
                    label,
                    shortcut: item.shortcut.as_ref().map(|chord| chord.display_for(platform, layout)),
                    children: LevelLabels::default(),
                },
                Node::Submenu { children, .. } => RowLabels { label, shortcut: None, children: self.level_labels(children, platform, layout) },
                Node::Separator | Node::Heading(_) | Node::Standard { .. } => RowLabels::default(),
            })
            .collect();
        LevelLabels { rows }
    }

    /// The text of a whole bar: the titles and each menu's rows.
    pub(crate) fn bar_labels(&self, menus: &[crate::model::Menu], platform: Platform, layout: &craft_keymap::Layout) -> BarLabels {
        let titles = self.labels(menus, |menu| menu.title.as_str(), |menu| menu.title.as_str(), |menu| menu.english.clone());
        BarLabels { titles, menus: menus.iter().map(|menu| self.level_labels(&menu.children, platform, layout)).collect() }
    }

    /// Shows `nodes` as the rows of the menu body `ui` is in, with their `labels`.
    pub(crate) fn show(&self, ui: &mut Ui, nodes: &[Node], labels: &LevelLabels) {
        // The state of this level's items, asked once each as the level is drawn.
        let states: Vec<Option<ItemState>> = match self.state {
            Some(state) => nodes
                .iter()
                .map(|node| {
                    if let Node::Item(item) = node
                        && self.asks(item)
                    {
                        Some(state(&item.command))
                    } else {
                        None
                    }
                })
                .collect(),
            None => Vec::new(),
        };
        // A title changes the level's text as a changed label would: the mnemonic letters are assigned again over the
        // siblings, as the text `apply_state` leaves in the model would be. The labels the layout writes stay, as they
        // do over the titles `apply_state` sets before the layout.
        let titles: Vec<Option<&str>> = nodes
            .iter()
            .zip(states.iter().map(Option::as_ref).chain(std::iter::repeat(None)))
            .map(|(node, state)| match (node, state) {
                (Node::Item(item), Some(state)) if !writes_label(item) => state.title.as_deref(),
                _ => None,
            })
            .collect();
        let titled = titles.iter().any(Option::is_some).then(|| self.node_labels_titled(nodes, &titles));
        for (at, (node, text)) in nodes.iter().zip(&labels.rows).enumerate() {
            let label = titled.as_ref().and_then(|titled| titled.get(at)).unwrap_or(&text.label).clone();
            match node {
                Node::Item(item) => self.item(ui, item, states.get(at).and_then(Option::as_ref), label, text.shortcut.clone()),
                Node::Separator => {
                    Divider::horizontal().show(ui);
                }
                Node::Submenu { custom: Some(content), enabled, key, tint, .. } if self.custom.is_some() => {
                    // The app's content in place of the children: it is drawn while open, so the row opens while enabled.
                    let draw = self.custom.unwrap_or(&|_, _| {});
                    let key = key.as_deref().unwrap_or(content.as_str());
                    let head = self.submenu_head(ui, &label, Some(key), *enabled, *tint);
                    Menu::show_submenu_for(ui, label.label, head, |ui, _| {
                        // An idle open menu replays the bar, which would keep the content of the last run. Asking for the next
                        // pass runs the bar again, so the drawer runs every frame the submenu is open, as documented.
                        frame::request_repaint(ui.ctx());
                        draw(content, ui);
                    });
                }
                Node::Submenu { children, enabled, key, open_with_disabled_children, tint, .. } => {
                    let live = *enabled && !children.is_empty() && (*open_with_disabled_children || !is_dead(children, self.custom.is_some()));
                    let head = self.submenu_head(ui, &label, key.as_deref(), live, *tint);
                    if live || key.is_some() {
                        Menu::show_submenu_for(ui, label.label, head, |ui, _| self.show(ui, children, &text.children));
                    }
                }
                Node::Heading(text) => {
                    MenuItem::heading(text.clone()).show(ui);
                }
                Node::Standard { .. } => {}
            }
        }
    }

    /// The row that opens a submenu, shaded with the submenu's own `tint` (the rows inside keep theirs).
    fn submenu_head(&self, ui: &mut Ui, label: &Shown, key: Option<&str>, enabled: bool, tint: Option<Srgba>) -> craft_ui::menu::MenuItemOutput {
        let mut row = MenuItem::submenu(label.label.clone()).enabled(enabled).no_icon(!self.icons).compact(self.compact);
        if let Some(tint) = tint {
            row = row.tint(tint);
        }
        if let Some(key) = key {
            row = row.automation_key(key.to_owned());
        }
        if let Some(letter) = label.hidden {
            row = row.mnemonic(letter);
        }
        row.show(ui)
    }

    /// Whether the state function is asked for `item`: the built-in items and the open documents keep the model's state,
    /// as [`crate::apply_state`] leaves them.
    fn asks(&self, item: &Item) -> bool {
        Builtin::of(&item.command).is_none() && !self.documents.iter().any(|document| document.command == item.command)
    }

    /// The row of `item`, with `state` in place of the model's enabled state, kind and label where it is given.
    fn item(&self, ui: &mut Ui, item: &Item, state: Option<&ItemState>, label: Shown, shortcut: Option<String>) {
        let (enabled, kind) = state.map_or((item.enabled, item.kind), |state| (state.enabled, state.kind_of(item.kind)));
        let builtin = Builtin::of(&item.command);
        let row = match builtin {
            Some(Builtin::Quit | Builtin::Minimize) => local(ui, item, enabled, label, shortcut),
            _ => command_row(ui, item, enabled, kind, label, shortcut),
        }
        .no_icon(!self.icons)
        .compact(self.compact);
        let row = if let Some(icon) = self.item_icon.and_then(|icon| icon(item)) { row.icon(icon) } else { row };
        if row.show(ui).ran {
            let action = match builtin {
                Some(Builtin::Quit) => WindowAction::Close,
                Some(Builtin::Minimize) => WindowAction::Minimize,
                _ => return,
            };
            WindowHost::of(ui.ctx()).act(ViewportId::ROOT, action);
        }
    }

    /// The platform whose key names the shortcut column shows.
    pub(crate) fn platform(&self, ui: &Ui) -> Platform {
        keymap_platform(self.target, Env::of(ui).view().shell().os)
    }
}

/// A local row for a built-in command: the bar runs it itself.
fn local<'a>(ui: &Ui, item: &Item, enabled: bool, label: Shown, shortcut: Option<String>) -> MenuItem<'a> {
    let mut row = tooltip(MenuItem::new(label.label).enabled(enabled), item, || enabled && Env::of(ui).enabled);
    if let Some(key) = &item.key {
        row = row.automation_key(key.as_str());
    }
    if let Some(swatch) = item.swatch {
        row = row.swatch(swatch);
    }
    if let Some(letter) = label.hidden {
        row = row.mnemonic(letter);
    }
    if let Some(shortcut) = shortcut {
        row = row.shortcut(shortcut);
    }
    extras(row, item)
}

/// `row` with `item`'s detail line and keep-open choice.
fn extras<'a>(row: MenuItem<'a>, item: &Item) -> MenuItem<'a> {
    let row = row.keep_open(item.keep_open);
    match &item.detail {
        Some(detail) => row.detail(detail.clone()),
        None => row,
    }
}

/// `row` with `item`'s tooltip. While the row is disabled (`enabled` is false: the item, the command the row runs and the
/// scope around it all count) and the item says why, the reason is the tooltip's disabled text and the row's accessible
/// description, as a popup row's is, and keeps the row a keyboard stop.
fn tooltip<'a>(row: MenuItem<'a>, item: &Item, enabled: impl FnOnce() -> bool) -> MenuItem<'a> {
    match (item.disabled_reason.as_ref().filter(|_| !enabled()), &item.tooltip) {
        (Some(reason), tooltip) => {
            let spec = TooltipSpec::new(tooltip.clone().unwrap_or_else(|| reason.clone())).disabled_text(reason.clone());
            row.description(reason.clone()).tooltip(spec)
        }
        (None, Some(tooltip)) => row.tooltip(tooltip.clone()),
        (None, None) => row,
    }
}

/// The command row of `item`, enabled while `enabled` and the command allow and showing `kind`. `label` is the model's
/// label, or the title of the app's state ([`rows_with_state`]), with its mnemonic; the state of the command itself
/// also greys the row and sets a check item's mark.
fn command_row<'a>(ui: &Ui, item: &Item, enabled: bool, kind: ItemKind, label: Shown, shortcut: Option<String>) -> MenuItem<'a> {
    // The alternate swaps the command only; the label, kind, shortcut, tint and tooltip stay the
    // item's. The salt is the item's own command, so hover and focus stay on the row through the swap.
    let held = pointer::frame(ui.ctx()).mods;
    let command = match &item.alternate {
        Some(alternate) if alternate.selected_by(held) => alternate.command.clone(),
        _ => item.command.clone(),
    };
    let mut row = MenuItem::command(command.clone()).label(label.label).enabled(enabled).id_salt(item.command.key());
    if let Some(letter) = label.hidden {
        row = row.mnemonic(letter);
    }
    if let Some(key) = &item.key {
        row = row.automation_key(key.as_str());
    }
    row = match kind {
        ItemKind::Plain => row,
        ItemKind::Check(on) => row.check(checked(ui, &item.command).unwrap_or(on)),
        ItemKind::Mixed => row.check(true).mixed(),
        ItemKind::Radio(on) => row.radio_mark(on),
    };
    if let Some(shortcut) = shortcut {
        row = row.shortcut(shortcut);
    }
    if let Some(tint) = item.tint {
        row = row.tint(tint);
    }
    if let Some(swatch) = item.swatch {
        row = row.swatch(swatch);
    }
    // The row is disabled by the item, by the command it runs now (the alternate's while its modifiers are held) and by
    // the scope around it, as `MenuItem` decides.
    row = tooltip(row, item, || enabled && Env::of(ui).enabled && command_enabled(ui, command));
    if let Some((aspect, face)) = &item.sample {
        row = row.sample(*aspect, face.clone());
    }
    extras(row, item)
}

/// Whether `node` shows no row of its own to choose, so it takes no mnemonic letter and leaves its siblings'
/// letters as they are.
fn takes_no_letter(node: &Node) -> bool {
    matches!(node, Node::Separator | Node::Heading(_) | Node::Standard { .. })
}

/// The checked state the command itself reports.
fn checked(ui: &Ui, command: &CommandRef) -> Option<bool> {
    commands::resolve(ui.ctx(), command.clone()).checked
}

/// Whether `command` is enabled for a row in `ui`, resolved against the command chain around the row as `MenuItem` resolves its
/// bound command, so a row inside one panel instance reads that instance's state, not the focused one's. A scoped command
/// with no instance in the chain is read as the window reads it, which is where a menu row reaches it.
fn command_enabled(ui: &Ui, command: CommandRef) -> bool {
    commands::resolver_in(ui)(command.clone()).unwrap_or_else(|| commands::resolve(ui.ctx(), command)).enabled
}

/// Whether no row of `nodes` can be chosen. `drawn` says the bar has a drawer, so an enabled submenu the app draws is a row
/// that can be chosen, with or without children. It reads the model only: with a state function ([`rows_with_state`])
/// the rows of a closed submenu are not asked, so their model state decides.
fn is_dead(nodes: &[Node], drawn: bool) -> bool {
    !nodes.iter().any(|node| match node {
        Node::Item(item) => item.enabled,
        Node::Submenu { children, enabled, open_with_disabled_children, custom, .. } => {
            *enabled && ((drawn && custom.is_some()) || (!children.is_empty() && (*open_with_disabled_children || !is_dead(children, drawn))))
        }
        Node::Separator | Node::Heading(_) | Node::Standard { .. } => false,
    })
}

/// `label` with a marker before the first `letter` it has.
fn marked(label: &str, letter: char) -> String {
    match label.char_indices().find(|(_, c)| c.eq_ignore_ascii_case(&letter)) {
        Some((at, _)) => format!("{}&{}", &label[..at], &label[at..]),
        None => label.to_owned(),
    }
}

/// `label` followed by its English label's `letter` as the mnemonic, before a trailing ellipsis: "新建(&N)…".
fn with_key(label: &str, letter: char) -> String {
    match label.strip_suffix('…').map(|base| (base, "…")).or_else(|| label.strip_suffix("...").map(|base| (base, "..."))) {
        Some((base, tail)) => format!("{base}(&{letter}){tail}"),
        None => format!("{label}(&{letter})"),
    }
}
