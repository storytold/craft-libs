//! The menu bar drawn in the window, for Windows, Linux and the web (and macOS, for testing): an
//! already laid-out [`MenuBar`] as a row of menu titles whose menus open below them.
//!
//! [`MenuBarUi`] shows the menu model through [`craft_ui::menu::MenuBar`], which owns the look and the
//! behaviour: press-drag-release, hover switching, submenus, scrolling, the keys (F10 and a lone Alt, Alt and a
//! mnemonic letter, Left and Right between menus), overflow into "…" or one "Menu", and AccessKit. Each item is a
//! command row ([`crate::context::rows`]): its enabled state, check mark and chord follow the command, and a
//! choice reaches the app as a fired command with [`craft_ui::runtime::commands::FireSource::Menu`].
//! `Builtin::Quit` and `Builtin::Minimize` act on the root window through the runtime.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_host::target::Os;
use craft_i18n::Words;
use craft_keymap::Platform;
use craft_keymap::mnemonic::Own;
use craft_ui::contract::{MemoProps, MemoView, Show as _, Tracked};
use craft_ui::menu::{MenuBar as Bar, MenuHelp, MenuTitle};
use craft_ui::runtime::env::{Env, Label};
use egui::{Rect, Ui};

use crate::context::{Drawer, Rows, StateFn};
use crate::keymap::ItemState;
use crate::layout::{Target, node_commands};
use crate::model::{Builtin, MenuBar, MenuRole};
use crate::palette::entries_of;

/// Whether a menu of the bar is open; the app's single-key shortcuts wait while it is true.
pub use craft_ui::menu::bar::{is_focused, is_open};

craft_ui::words! {
    /// The words of the in-window bar that the menu family does not hold.
    struct BarWords {
        label: "menuBar.label" = "Main menu";
    }
}

/// The platform whose key names a target's shortcut column shows; for the web, the one the browser runs on
/// (`os`, the shell's).
pub(crate) fn keymap_platform(target: Target, os: Platform) -> Platform {
    match target {
        Target::Mac => Platform::Mac,
        Target::Windows => Platform::Windows,
        Target::Linux => Platform::Linux,
        Target::Web => os,
    }
}

/// A replay at another place moves the titles' rect with the bar.
impl craft_ui::runtime::Shift for MenuBarOutput {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        MenuBarOutput { titles: by.rect(self.titles), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        MenuBarOutput { titles: craft_ui::runtime::Shift::snapped(&self.titles, &to.titles, within), ..self.clone() }
    }
}

/// What the bar did in a frame, from [`MenuBarUi::show`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MenuBarOutput {
    /// The menu titles alone, without the room the bar leaves after them
    /// ([`craft_ui::menu::MenuBarOutput::titles`]).
    pub titles: Rect,
    /// The width every title takes side by side with none in "…", whatever room the bar had
    /// ([`craft_ui::menu::MenuBarOutput::natural`]). Zero when the bar shows nothing.
    pub natural: f32,
    /// True in the one pass where a menu of the bar opened while none was open
    /// ([`craft_ui::menu::MenuBarOutput::opened`]).
    pub opened: bool,
    /// A menu of the bar is open at the end of this pass ([`craft_ui::menu::MenuBarOutput::open`]).
    pub open: bool,
    /// The menu (its position in [`MenuBar::menus`]) open at the end of this pass; none while no menu or "…" is open
    /// ([`craft_ui::menu::MenuBarOutput::open_title`]).
    pub open_title: Option<usize>,
    /// The menu (its position in [`MenuBar::menus`]) whose title a press with the command modifier (⌘ on macOS, Ctrl
    /// elsewhere) opened in this pass ([`craft_ui::menu::MenuBarOutput::command_opened`]): the app can show every row
    /// of it for this open.
    pub command_opened: Option<usize>,
}

/// The bar for one frame: `MenuBarUi::new(&bar).show(ui)`. Draw it at the top of the window, inside a `Stack` (a top
/// panel's body) or the title bar's row: there it folds the titles that don't fit its room into "…".
/// The commands chosen come back through the command queue, not from `show`.
///
/// The bar is a memoized view: while its model, options, place and environment are those of its last run and nothing
/// reaches it (pointer, focus, keys, an open menu), it adds that run again in place of running.
#[derive(craft_ui::contract::Pattern)]
pub struct MenuBarUi<'a> {
    bar: &'a Tracked<MenuBar>,
    /// The platform set with [`target`](Self::target); the shell's when none is.
    target: Option<Target>,
    preferred: &'a [(&'a str, char)],
    fixed: &'a [(&'a str, Option<char>)],
    keyboard: Option<bool>,
    alt_keys: bool,
    help_search: bool,
    icons: bool,
    compact: bool,
    custom: Option<Drawer<'a>>,
    state: Option<StateFn<'a>>,
    open_menu: Option<usize>,
    right_aligned: bool,
}

/// Every input of the bar's view.
#[derive(MemoProps)]
struct BarProps<'a> {
    bar: &'a Tracked<MenuBar>,
    target: Target,
    preferred: &'a [(&'a str, char)],
    fixed: &'a [(&'a str, Option<char>)],
    keyboard: bool,
    alt_keys: bool,
    help: Option<usize>,
    label: Label,
    icons: bool,
    compact: bool,
    /// The menu that opens in this pass.
    open_menu: Option<usize>,
    right_aligned: bool,
    /// Runs only inside an open submenu, which asks for a repaint in every pass it draws it (`Rows::show`), so the view
    /// runs again in the next pass and the content keeps up with what the drawer reads.
    #[memo_props(covered_by = "bar", reason = "the drawer runs only inside an open submenu, which runs the view in every pass it is open")]
    custom: Option<Drawer<'a>>,
    /// Asked only for the rows of an open menu, and `live` runs the view in every pass while one is open.
    #[memo_props(covered_by = "live", reason = "the state is asked only while a menu is open, and `live` runs the view in every pass then")]
    state: Option<StateFn<'a>>,
    /// Set while the bar has a state function and a menu of it is open.
    live: Option<EveryPass>,
}

/// Runs the bar's view in every pass while it is in the props: the app's state, which the bar asks as it draws an open
/// menu's rows, has no revision to key on.
#[derive(MemoProps)]
#[memo_props(every_pass = "the item states come from the app's function, which has no revision")]
struct EveryPass;

impl<'a> MenuBarUi<'a> {
    /// The bar for `bar`, already laid out ([`crate::layout`]), on the shell's platform ([`Target::of_shell`]).
    pub fn new(bar: &'a Tracked<MenuBar>) -> MenuBarUi<'a> {
        MenuBarUi {
            bar,
            target: None,
            preferred: &[],
            fixed: &[],
            keyboard: None,
            alt_keys: true,
            help_search: false,
            icons: true,
            compact: false,
            custom: None,
            state: None,
            open_menu: None,
            right_aligned: false,
        }
    }
}

impl<'a> MenuBarUi<'a> {
    /// The platform the bar is on, for the shortcut column ([`craft_keymap::Chord::display`]): ⌘ glyphs on
    /// [`Target::Mac`] and in a browser on a Mac, Ctrl names everywhere else. On [`Target::Mac`] the native bar
    /// has the keys, and this one takes none unless [`keyboard`](Self::keyboard) says so.
    pub fn target(mut self, target: Target) -> MenuBarUi<'a> {
        self.target = Some(target);
        self
    }

    /// Whether the bar takes F10, Alt and Alt with a letter. By default it does, except on [`Target::Mac`]. The
    /// app turns it off while a modal dialog or the shortcut recorder has the keys.
    pub fn keyboard(mut self, on: bool) -> MenuBarUi<'a> {
        self.keyboard = Some(on);
        self
    }

    /// Whether Alt reaches the bar when it takes the keyboard (on by default). Off, a released lone Alt does not focus
    /// the bar, and Alt with a letter opens no menu: a keymap shortcut on it still runs. F10 still focuses the bar, a
    /// letter on the focused bar still opens its title, and the titles underline their mnemonics only while the bar
    /// has focus.
    pub fn alt_keys(mut self, on: bool) -> MenuBarUi<'a> {
        self.alt_keys = on;
        self
    }

    /// Preferred mnemonics, each for a menu or submenu by its title as shown or for an item by its command id:
    /// the row takes that letter when its label has it and no row before it in its menu took it. Every other row
    /// takes the first unused letter of its label, word starts first.
    pub fn mnemonics(mut self, preferred: &'a [(&'a str, char)]) -> MenuBarUi<'a> {
        self.preferred = preferred;
        self
    }

    /// The exact mnemonics of rows of the menus, each for a submenu by its label as shown or for an item by its command
    /// id; they come before [`mnemonics`](Self::mnemonics) and before the level's own picks. `Some(letter)` is held
    /// when the label has the letter, also by several rows of one menu: typing it then moves to the next of them and
    /// runs none, and Enter runs the one it is on. `None` is a row with no letter. The titles of the bar take none.
    pub fn fixed_mnemonics(mut self, fixed: &'a [(&'a str, Option<char>)]) -> MenuBarUi<'a> {
        self.fixed = fixed;
        self
    }

    /// Start the [`MenuRole::Help`] menu with a search field over every command of the bar
    /// ([`MenuBar::help_entries`]). A bar with no Help menu has no field.
    pub fn help_search(mut self, on: bool) -> MenuBarUi<'a> {
        self.help_search = on;
        self
    }

    /// Whether the rows show their commands' icons (on by default). Off, the menus are text only and their rows a
    /// line shorter, as a classic menu bar's.
    pub fn icons(mut self, on: bool) -> MenuBarUi<'a> {
        self.icons = on;
        self
    }

    /// Whether the rows are a line of text tall instead of a control's height (off by default): a dense classic menu.
    pub fn compact(mut self, on: bool) -> MenuBarUi<'a> {
        self.compact = on;
        self
    }

    /// Draw the body of each submenu marked with [`Node::custom_content`](crate::Node::custom_content): `draw` gets the submenu's
    /// content key and the body's `Ui` every frame the submenu is open (the bar asks for a repaint while it is), in place of
    /// its children. Rows drawn there should run commands
    /// (`MenuItem::command`), so automation sees them, and keep keyboard focus and accessible names as menu rows do.
    /// Without a drawer the submenu shows its children.
    ///
    /// The body closure may run more than once in one frame or pass. Reusing a plain egui widget ID there (an
    /// `egui::TextEdit` with an explicit `.id(..)`, or `MenuItem::command` rows with no salt) triggers egui's
    /// "Second use of widget ID" debug warning. Use craft-ui components, such as craft-ui's `TextField`, and give
    /// repeated rows a stable `id_salt` that is unique to each row. The command key (`.id_salt(command.key())`,
    /// as the menu's own command rows use) works as that salt only when each row has a distinct command.
    pub fn custom_content(mut self, draw: &'a dyn Fn(&str, &mut Ui)) -> MenuBarUi<'a> {
        self.custom = Some(draw);
        self
    }

    /// Ask `state` for each item's enabled state, check mark and title as its row is drawn, for an app that keeps no
    /// state in the model ([`crate::apply_state`]). They combine with the item as `apply_state` combines them
    /// ([`crate::context::rows_with_state`]); the built-in items and the open documents are not asked.
    ///
    /// Only the rows of the open menu are asked, in every pass it is open, so they follow the app's state as it
    /// changes; with no menu open `state` is never asked. The rows of a closed submenu are not asked either, so a
    /// submenu row is greyed by the model alone: one whose rows `state` disables still opens and shows them greyed.
    ///
    /// A title replaces the label except on the items whose label the layout writes (About, Settings, Quit). What else
    /// reads the model sees neither the titles nor the state: the Help menu's search lists the model's labels, and the
    /// macOS layout gives ⌘, to the first item of a Settings submenu that the model enables.
    pub fn state(mut self, state: &'a dyn Fn(&craft_keymap::CommandRef) -> ItemState) -> MenuBarUi<'a> {
        self.state = Some(state);
        self
    }

    /// Opens the menu at `menu` (its position in [`MenuBar::menus`]) in this pass, closing any other: the app reopens a
    /// menu whose rows it changed, as Show All Menu Items does. Give it until the bar reports the menu open; for a menu
    /// folded into "…" the overflow menu opens, with the menu as its submenu.
    pub fn open_menu(mut self, menu: usize) -> MenuBarUi<'a> {
        self.open_menu = Some(menu);
        self
    }

    /// Whether each menu opens with its right edge at its title's right edge (off by default), for an app that follows a
    /// system set to right-handed menus ([`craft_ui::menu::MenuBar::right_aligned`]).
    pub fn right_aligned(mut self, on: bool) -> MenuBarUi<'a> {
        self.right_aligned = on;
        self
    }

    /// Draws the bar and its open menu. Disabled rows never run. A chosen item is a fired command in the frame's
    /// output; [`Builtin::Quit`] and [`Builtin::Minimize`] act on
    /// the root window instead.
    pub fn show(self, ui: &mut Ui) -> MenuBarOutput {
        let env = Env::of(ui);
        let target = self.target.unwrap_or_else(|| Target::of_shell(env.view().shell()));
        let help = self.help_search.then(|| self.bar.menus.iter().position(|menu| menu.role == MenuRole::Help)).flatten();
        let props = BarProps {
            bar: self.bar,
            target,
            preferred: self.preferred,
            fixed: self.fixed,
            keyboard: self.keyboard.unwrap_or(target != Target::Mac),
            alt_keys: self.alt_keys,
            help,
            label: env.words::<BarWords>().label.clone(),
            icons: self.icons,
            compact: self.compact,
            custom: self.custom,
            state: self.state,
            live: self.state.filter(|_| is_open(ui.ctx())).map(|_| EveryPass),
            open_menu: self.open_menu,
            right_aligned: self.right_aligned,
        };
        MemoView::new("menu-bar", props, show_bar).show(ui).unwrap_or(MenuBarOutput {
            titles: Rect::NOTHING,
            natural: 0.0,
            opened: false,
            open: false,
            open_title: None,
            command_opened: None,
        })
    }
}

/// The bar's view: the titles through [`craft_ui::menu::MenuBar`], each menu's rows as command rows.
fn show_bar(props: &mut BarProps<'_>, ui: &mut Ui) -> MenuBarOutput {
    let env = Env::of(ui);
    let cjk = crate::context::cjk(&env);
    let rows = Rows::new(props.target)
        .cjk(cjk)
        .preferred(props.preferred)
        .fixed(props.fixed)
        .icons(props.icons)
        .compact(props.compact)
        .custom(props.custom)
        .state(props.state)
        .documents(&props.bar.documents);
    let os = env.view().shell().os;
    let layout = env.view().keyboard_layout();
    // The text of every menu is worked out once for these inputs and kept: a pass that shows an open menu again writes none of it.
    let key = LabelKey {
        bar: props.bar,
        target: props.target,
        os,
        preferred: props.preferred,
        fixed: props.fixed,
        cjk,
        words: &env.words,
        layout,
        keymap: craft_ui::runtime::commands::keymap_generation(ui.ctx()),
    };
    let labels = craft_ui::runtime::derived::derived(ui.ctx(), ui.scope_id().with("menu-labels"), &key, || {
        rows.bar_labels(&props.bar.menus, keymap_platform(props.target, os), layout)
    });
    let (shared, labels) = (&rows, &*labels);
    let titles: Vec<MenuTitle<'_>> = props
        .bar
        .menus
        .iter()
        .zip(&labels.titles)
        .zip(&labels.menus)
        .map(|((menu, title), level)| {
            // The commands the title holds, for the palette's callout; a built-in has no command of the app.
            let held = menu.children.iter().flat_map(node_commands).filter(|command| Builtin::of(command).is_none()).collect::<Vec<_>>();
            let mut row = MenuTitle::new(title.label.clone(), move |ui| shared.show(ui, &menu.children, level)).holds(held);
            if let Some(key) = &menu.key {
                row = row.automation_key(key.as_str());
            }
            match title.hidden {
                Some(Own::Letter(letter)) => row.mnemonic(letter),
                _ => row,
            }
        })
        .collect();
    // Collecting the search's commands walks every row of every menu: the bar does it only while Help is open.
    let bar_model: &MenuBar = props.bar;
    let entries = move || entries_of(bar_model);
    let mut bar = Bar::new(props.label.clone(), titles).keyboard(props.keyboard).alt_keys(props.alt_keys).right_aligned(props.right_aligned);
    if let Some(menu) = props.open_menu {
        bar = bar.open_menu(menu);
    }
    if let Some(menu) = props.help {
        bar = bar.help(MenuHelp::new(menu, &entries));
    }
    let shown = bar.show(ui);
    MenuBarOutput {
        titles: shown.titles,
        natural: shown.natural,
        opened: shown.opened,
        open: shown.open,
        open_title: shown.open_title,
        command_opened: shown.command_opened,
    }
}

/// What the kept text of a bar is made of: the model, the platform that names its shortcuts, the preferred mnemonics,
/// the language (its words, and whether it is CJK), the keyboard layout that names the keys, and the keymap. The English
/// names are part of the model.
#[derive(MemoProps)]
struct LabelKey<'a> {
    bar: &'a Tracked<MenuBar>,
    target: Target,
    os: Os,
    preferred: &'a [(&'a str, char)],
    fixed: &'a [(&'a str, Option<char>)],
    cjk: bool,
    words: &'a Words,
    #[memo_props(hash = "a keyboard layout is plain data")]
    layout: &'a craft_keymap::Layout,
    keymap: u64,
}
