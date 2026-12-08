//! ThemeCraft's menu bar: one `MenuBar` built from the command sets, shown natively on macOS (`mac::install`) and in
//! the title bar elsewhere (`MenuBarUi`, which draws nothing where the OS shows the menus). Items take their enabled and
//! checked state from the app-scope command states, in the window bar through the runtime and in the native bar
//! through `apply_state`, so both show the same.

use crate::viewer::{GalleryCommands, PanelCommands, RecentCommands, ViewCommands};
use craft_menu::{HelpLabels, HelpMenu, Item, ItemRole, ItemState, LayoutOptions, Menu, MenuBar, MenuBarUi, MenuRole, NativeMenu, Node, Target};
use craft_theme::AppId;
use craft_theme_editor::{ThemeCommands, WorkspaceCommands};
use craft_ui::contract::{CommandSet, MemoProps, Tracked};
use craft_ui::patterns::form_dialogs::{AboutInfo, AboutLink};
use craft_ui::runtime::commands::{CommandRef, CommandStates, EditCommands, QuitCommand};
use craft_ui::runtime::derived::derived;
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
    /// The apps the Scope and Use in menus list.
    pub apps: Vec<AppId>,
    /// The recent documents' Open Recent items and labels, most recent first.
    pub recent: Vec<(CommandRef, String)>,
}

/// The menu bar: its model and the native bar on macOS. The window bar lays the model out when the model or the shell
/// changed.
pub struct Menus {
    model: Tracked<MenuBar>,
    lists: MenuLists,
    native: Option<NativeMenu>,
}

impl Menus {
    /// The menus over empty lists, installed natively on macOS: call it in the app's creator, on the main thread.
    pub fn install(ctx: &egui::Context) -> Menus {
        let mut menus = Menus::new();
        let laid = craft_menu::mac_layout(&menus.model, &LayoutOptions::new(APP_NAME)).bar;
        menus.native = craft_menu::mac::install(ctx, &laid);
        menus
    }

    /// The menus over empty lists, without a native bar.
    pub fn new() -> Menus {
        let lists = MenuLists::default();
        Menus { model: Tracked::new(model(&lists)), lists, native: None }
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
        let model = &self.model;
        let laid = derived(ui.ctx(), egui::Id::NULL.with("craft-ui-gallery.menus.window-bar"), &(target, model), || {
            Tracked::new(craft_menu::layout(model, target, &LayoutOptions::new(APP_NAME)).bar)
        });
        MenuBarUi::new(&laid).show(ui);
    }

    /// The native bar's frame: its key equivalents go to egui, `modal` greys the app's items, and the clicked commands
    /// come back for the app to run as window-bar clicks. The items follow `states`. Nothing without a native bar.
    pub fn native_frame(&mut self, ctx: &egui::Context, modal: bool, states: &Tracked<CommandStates>) -> Vec<CommandRef> {
        let Menus { model, native, .. } = self;
        let Some(native) = native.as_mut() else { return Vec::new() };
        native.poll(ctx);
        let typing = craft_ui::runtime::windows::WindowHost::of(ctx).typing();
        native.set_gate(craft_menu::Gate::default().modal(modal).text_editing(typing));
        let clicks = native.take_clicks(ctx);
        let key = NativeKey { model, states, keymap: craft_ui::runtime::commands::keymap_generation(ctx) };
        let keys = |chord: &craft_menu::Chord| craft_ui::runtime::commands::holder(ctx, chord);
        let _clashes = native.sync_with(&key, || {
            // The model with the keymap's shortcuts and the command states applied.
            let mut bar = model.clone();
            if let Some(keymap) = craft_ui::runtime::commands::keymap(ctx) {
                craft_menu::apply_keymap(&mut bar, &keymap);
            }
            craft_menu::apply_state(&mut bar, |command| match states.get(command) {
                Some(state) => ItemState::default()
                    .enabled(state.is_enabled())
                    .checked(state.is_checked())
                    .title(state.title_ref().map(|title| title.to_string())),
                None => ItemState::default(),
            });
            craft_menu::mac_layout(&bar, &LayoutOptions::new(APP_NAME).keys(&keys))
        });
        clicks
    }
}

impl Default for Menus {
    fn default() -> Self {
        Menus::new()
    }
}

/// What the native layout reads: the model, the command states and the keymap's generation.
#[derive(MemoProps)]
struct NativeKey<'a> {
    model: &'a Tracked<MenuBar>,
    states: &'a Tracked<CommandStates>,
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

/// An item of `command` named `label`.
fn item_of(command: impl Into<CommandRef>, label: impl Into<String>) -> Node {
    Item::new(command, label).into()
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
            Item::new(ViewCommands::ShowUses, label_of(ViewCommands::ShowUses)).check(false).into(),
            Item::new(ViewCommands::HighlightChanges, label_of(ViewCommands::HighlightChanges)).check(false).into(),
            Item::new(ViewCommands::PreviewInEditor, label_of(ViewCommands::PreviewInEditor)).check(false).into(),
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
        .chain(lists.apps.iter().map(|app| radio(WorkspaceCommands::scope(app), app.display_name())))
        .collect();
    let use_in: Vec<Node> = std::iter::once(item_of(WorkspaceCommands::use_in(None, None), "All Apps"))
        .chain((!lists.apps.is_empty()).then_some(Node::Separator))
        .chain(lists.apps.iter().map(|app| item_of(WorkspaceCommands::use_in(None, Some(app)), app.display_name())))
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
            Node::submenu(label_of(WorkspaceCommands::UseIn), use_in),
        ],
    );
    let panels = PanelCommands::PANELS.into_iter().map(|(command, _)| Item::new(command, label_of(command)).check(false).into());
    let window = Menu::new("Window", panels.chain([Node::Separator, item(GalleryCommands::ResetLayout)]).collect()).role(MenuRole::Window);
    MenuBar::new(vec![file, edit, view, theme, window, help_menu().menu(&HelpLabels::default())])
}
