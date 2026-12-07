//! ThemeCraft's menu bar: one `MenuBar` built from the command sets, shown natively on macOS (`mac::install`) and in
//! the title bar elsewhere (`MenuBarUi`, which draws nothing where the OS shows the menus). Items take their enabled and
//! checked state from the app-scope command states, in the window bar through the runtime and in the native bar
//! through `apply_state`, so both show the same.

use crate::viewer::{GalleryCommands, PanelCommands, RecentCommands, ViewCommands};
use craft_menu::{HelpLabels, HelpMenu, Item, ItemRole, ItemState, LayoutOptions, Menu, MenuBar, MenuBarUi, MenuRole, NativeMenu, Node, Target};
use craft_theme::AppId;
use craft_theme_editor::{ThemeCommands, WorkspaceCommands};
use craft_ui::contract::{CommandSet, MemoProps, Revision, Tracked};
use craft_ui::patterns::form_dialogs::{AboutInfo, AboutLink};
use craft_ui::runtime::commands::{CommandRef, CommandStates, EditCommands, QuitCommand};
use egui::Ui;

/// The app's name in the menus the layouts add (About, Hide, Quit).
const APP_NAME: &str = "ThemeCraft";

/// The page ThemeCraft Help opens. It resolves once the editor lands upstream.
const HELP_URL: &str = "https://github.com/storytold/craft-libs/blob/main/docs/themecraft-help.md";

const REPOSITORY_URL: &str = "https://github.com/storytold/craft-libs";

/// The Help menu's rows. Keyboard Shortcuts… is left out: craft-menu's `ShortcutsDialog` edits an app-owned `Keymap`
/// (`ShortcutsDialog::new(&mut Keymap)`), which the gallery does not keep.
fn help_menu() -> HelpMenu {
    HelpMenu::new(APP_NAME).help_center(HELP_URL)
}

/// What Help › About shows: the app's name and version and a link to the repository.
pub(super) fn about_info() -> AboutInfo {
    let mut info = AboutInfo::new(APP_NAME, "The theme editor of the Craft suite.", env!("CARGO_PKG_VERSION"));
    info.links.push(AboutLink::new("craft-libs on GitHub", REPOSITORY_URL));
    info
}

/// The URL the Help row `command` opens, `None` for any other command.
pub(super) fn help_url(command: &CommandRef) -> Option<String> {
    help_menu().url(command).map(str::to_owned)
}

/// What the menus list besides the commands: the apps of the Scope menu and the recent documents, with their labels.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct MenuLists {
    /// The apps the shown theme has a section for.
    pub apps: Vec<AppId>,
    /// The recent documents' Open Recent items and labels, most recent first.
    pub recent: Vec<(CommandRef, String)>,
}

/// The menu bar: its model, the model laid out for the window bar, and the native bar on macOS.
pub struct Menus {
    model: Tracked<MenuBar>,
    lists: MenuLists,
    /// The model laid out for the window bar, and the target and model revision it was laid out for.
    laid: (Tracked<MenuBar>, Option<(Target, Revision)>),
    /// The native bar, the model with the keymap's shortcuts and the command states applied, and the model revision
    /// that copy was taken at.
    native: Option<(NativeMenu, Tracked<MenuBar>, Revision)>,
}

impl Menus {
    /// The menus over empty lists, installed natively on macOS: call it in the app's creator, on the main thread.
    pub fn install(ctx: &egui::Context) -> Menus {
        let mut menus = Menus::new();
        let laid = craft_menu::mac_layout(&menus.model, &LayoutOptions::new(APP_NAME)).bar;
        let revision = menus.model.revision();
        menus.native = craft_menu::mac::install(ctx, &laid).map(|native| (native, menus.model.clone(), revision));
        menus
    }

    /// The menus over empty lists, without a native bar.
    pub fn new() -> Menus {
        let lists = MenuLists::default();
        Menus { model: Tracked::new(model(&lists)), lists, laid: (Tracked::default(), None), native: None }
    }

    /// Builds the model again when `lists` changed.
    pub fn follow(&mut self, lists: MenuLists) {
        if lists != self.lists {
            *self.model = model(&lists);
            self.lists = lists;
        }
    }

    /// The window bar, in the title bar's menu slot. Where the OS shows the menus it draws nothing.
    pub fn show(&mut self, ui: &mut Ui) {
        let target = Target::of_shell(craft_ui::runtime::env::Env::of(ui).view().shell());
        let key = (target, self.model.revision());
        if self.laid.1 != Some(key) {
            *self.laid.0 = craft_menu::layout(&self.model, target, &LayoutOptions::new(APP_NAME)).bar;
            self.laid.1 = Some(key);
        }
        MenuBarUi::new(&self.laid.0).show(ui);
    }

    /// The native bar's frame: its key equivalents go to egui, `modal` greys the app's items, and the clicked commands
    /// come back for the app to run as window-bar clicks. The items follow `states`. Nothing without a native bar.
    pub fn native_frame(&mut self, ctx: &egui::Context, modal: bool, states: &CommandStates) -> Vec<CommandRef> {
        let Some((native, bar, taken)) = self.native.as_mut() else { return Vec::new() };
        native.poll(ctx);
        let typing = craft_ui::runtime::windows::WindowHost::of(ctx).typing();
        native.set_gate(craft_menu::Gate::default().modal(modal).text_editing(typing));
        let clicks = native.take_clicks(ctx);
        if *taken != self.model.revision() {
            *bar = self.model.clone();
            *taken = self.model.revision();
        }
        // Both write the bar, and move its revision, only when an item changes.
        if let Some(keymap) = craft_ui::runtime::commands::keymap(ctx) {
            craft_menu::apply_keymap(bar, &keymap);
        }
        craft_menu::apply_state(bar, |command| match states.get(command) {
            Some(state) => {
                ItemState::default().enabled(state.is_enabled()).checked(state.is_checked()).title(state.title_ref().map(|title| title.to_string()))
            }
            None => ItemState::default(),
        });
        let key = NativeKey { bar, keymap: craft_ui::runtime::commands::keymap_generation(ctx) };
        let keys = |chord: &craft_menu::Chord| craft_ui::runtime::commands::holder(ctx, chord);
        let _clashes = native.sync_with(&key, || craft_menu::mac_layout(bar, &LayoutOptions::new(APP_NAME).keys(&keys)));
        clicks
    }
}

impl Default for Menus {
    fn default() -> Self {
        Menus::new()
    }
}

/// What the native layout reads: the bar with its states and shortcuts applied, and the keymap's generation.
#[derive(MemoProps)]
struct NativeKey<'a> {
    bar: &'a Tracked<MenuBar>,
    keymap: u64,
}

/// The label a command set gives `command`.
pub fn label_of<C: CommandSet>(command: C) -> String {
    let id = command.id();
    C::defs().ok().and_then(|defs| defs.into_iter().find(|def| def.command.id == id).map(|def| def.label)).unwrap_or_else(|| id.to_owned())
}

/// The item of `command`, labelled as its set labels it.
fn item<C: CommandSet + Into<CommandRef>>(command: C) -> Node {
    Item::new(command, label_of(command)).into()
}

/// A radio item of `command`; its selection comes from the command states.
fn radio(command: impl Into<CommandRef>, label: impl Into<String>) -> Node {
    Item::new(command, label).radio(false).into()
}

/// The menus over `lists`: File, Edit, View, Theme, Window and Help.
fn model(lists: &MenuLists) -> MenuBar {
    let recent: Vec<Node> = lists
        .recent
        .iter()
        .map(|(command, label)| Node::from(Item::new(command.clone(), label.clone())))
        .chain([Node::Separator, item(RecentCommands::Clear)])
        .collect();
    let file = Menu::new(
        "File",
        vec![
            item(ThemeCommands::New),
            item(ThemeCommands::Open),
            Node::submenu("Open Recent", recent).enabled(!lists.recent.is_empty()),
            Node::Separator,
            item(ThemeCommands::Close),
            item(ThemeCommands::Save),
            item(ThemeCommands::SaveAs),
            item(ThemeCommands::SaveCopy),
            item(ThemeCommands::RevertToSaved),
            Node::Separator,
            item(ThemeCommands::AddToLibrary),
            Node::submenu("Export", vec![item(ThemeCommands::ExportTheme), item(ThemeCommands::ExportIconSet), item(ThemeCommands::ExportAppIcons)]),
            item(ThemeCommands::ThemeInfo),
            Node::Separator,
            Item::new(QuitCommand::Quit, "Quit").role(ItemRole::Quit).into(),
        ],
    )
    .role(MenuRole::File);
    let edit = Menu::new(
        "Edit",
        vec![
            item(EditCommands::Undo),
            item(EditCommands::Redo),
            Node::Separator,
            item(EditCommands::Cut),
            item(EditCommands::Copy),
            item(EditCommands::Paste),
            item(WorkspaceCommands::CopyCode),
            Node::Separator,
            item(WorkspaceCommands::Find),
        ],
    )
    .role(MenuRole::Edit);
    let choices = |command: ViewCommands, title: &str| {
        Node::submenu(
            title,
            ViewCommands::choices(command).into_iter().map(|(name, label)| radio(ViewCommands::choice(command, name), label)).collect(),
        )
    };
    let view = Menu::new(
        "View",
        vec![
            Node::submenu("Scene", ViewCommands::SCENES.into_iter().map(|(command, _)| radio(command, label_of(command))).collect()),
            Node::submenu(
                "Mode",
                vec![radio(ViewCommands::Light, "Light"), radio(ViewCommands::Dark, "Dark"), radio(ViewCommands::SideBySide, "Side by Side")],
            ),
            choices(ViewCommands::Contrast, "Contrast"),
            choices(ViewCommands::Density, "Density"),
            choices(ViewCommands::TextSize, "Text Size"),
            Node::Separator,
            Item::new(ViewCommands::BeforeAfter, label_of(ViewCommands::BeforeAfter)).check(false).into(),
            Item::new(ViewCommands::CompareBase, label_of(ViewCommands::CompareBase)).check(false).into(),
            Item::new(ViewCommands::CompareTheme, label_of(ViewCommands::CompareTheme)).check(false).into(),
            Item::new(ViewCommands::HighlightUses, label_of(ViewCommands::HighlightUses)).check(false).into(),
            Item::new(ViewCommands::HighlightChanges, label_of(ViewCommands::HighlightChanges)).check(false).into(),
            Node::Separator,
            item(ViewCommands::ZoomIn),
            item(ViewCommands::ZoomOut),
            item(ViewCommands::ZoomFit),
            Node::Separator,
            item(WorkspaceCommands::Back),
            item(WorkspaceCommands::Forward),
            Node::Separator,
            Node::submenu("Workspace", ViewCommands::WORKSPACES.into_iter().map(|(command, _)| radio(command, label_of(command))).collect()),
        ],
    )
    .role(MenuRole::View);
    let scope: Vec<Node> = std::iter::once(radio(WorkspaceCommands::ScopeAll, "All Apps"))
        .chain((!lists.apps.is_empty()).then_some(Node::Separator))
        .chain(lists.apps.iter().map(|app| radio(WorkspaceCommands::scope(app), app.as_str().to_owned())))
        .collect();
    let theme = Menu::new(
        "Theme",
        vec![
            Item::new(ViewCommands::PickTool, label_of(ViewCommands::PickTool)).check(false).into(),
            Node::Separator,
            Node::submenu("Scope", scope),
            item(WorkspaceCommands::RemoveAppValues),
            Node::submenu("Variants", WorkspaceCommands::VARIANTS.into_iter().map(|(command, _)| radio(command, label_of(command))).collect()),
            Node::Separator,
            item(PanelCommands::CheckContrast),
            item(WorkspaceCommands::FixContrast),
            item(WorkspaceCommands::RevertAllToBase),
            Node::Separator,
            item(WorkspaceCommands::UseInAllApps),
        ],
    );
    let panels = PanelCommands::PANELS.into_iter().map(|(command, _)| Item::new(command, label_of(command)).check(false).into());
    let window = Menu::new("Window", panels.chain([Node::Separator, item(GalleryCommands::ResetLayout)]).collect()).role(MenuRole::Window);
    MenuBar::new(vec![file, edit, view, theme, window, help_menu().menu(&HelpLabels::default())])
}
