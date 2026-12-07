//! The context menu of a colour role, one list of rows for every place that shows a role: the Roles rows, the part
//! view's colour rows and the preview's picked part.

use craft_theme::Rgba;
use craft_ui::contract::{Entry, PlainData, ShowContainer as _};
use craft_ui::menu::{Menu, MenuRow, menu_rows};
use craft_ui::runtime::commands::{ClipItem, ClipboardHandle};
use egui::Response;

/// A row of the role menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum RoleMenu {
    /// Selects the role and outlines its places in the preview.
    Highlight,
    /// Selects the role, so the Inspector's Used by lists its places.
    ShowUses,
    /// Sets the role by hand, or makes it follow its source again.
    Toggle,
    /// Gives the scope's app its own value of the role.
    SetForApp,
    /// Removes the scope's app's own value of the role.
    RemoveAppValue,
    /// Copies the role's colour as hex.
    CopyHex,
    /// Copies the role's code.
    CopyCode,
}

/// What decides the rows of a role's menu.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct RoleFacts<'a> {
    /// The scope's app, when the scope is an app's.
    pub app: Option<&'a str>,
    /// In all apps: whether the role is set by hand, which the Set by Hand / Follow Source row toggles; `None` for a
    /// place that cannot edit the role (a part's colour row), which has no such row.
    pub by_hand: Option<bool>,
    /// In an app scope: whether the app sets the role itself.
    pub app_set: bool,
    /// Whether the theme takes edits.
    pub editable: bool,
}

impl<'a> RoleFacts<'a> {
    /// The facts of a role in `app`'s scope (`None` in all apps), set by hand or not in all apps (`None` where the role
    /// cannot be edited), set by the app, in a theme that takes edits when `editable`.
    pub fn new(app: Option<&'a str>, by_hand: Option<bool>, app_set: bool, editable: bool) -> Self {
        RoleFacts { app, by_hand, app_set, editable }
    }
}

/// The rows of the menu of a role.
pub fn role_rows(facts: RoleFacts<'_>) -> Vec<MenuRow<RoleMenu>> {
    role_rows_with(facts, |item| item)
}

/// [`role_rows`] whose rows pick `wrap(row)`, for a menu that holds the rows of several roles.
pub fn role_rows_with<T: Clone + PartialEq>(facts: RoleFacts<'_>, wrap: impl Fn(RoleMenu) -> T) -> Vec<MenuRow<T>> {
    let mut rows: Vec<MenuRow<T>> =
        vec![Entry::new(wrap(RoleMenu::Highlight), "Highlight").into(), Entry::new(wrap(RoleMenu::ShowUses), "Show Uses").into()];
    match (facts.app, facts.by_hand) {
        (Some(app), _) if facts.app_set => {
            rows.push(Entry::new(wrap(RoleMenu::RemoveAppValue), format!("Remove {app} Value")).enabled(facts.editable).into());
        }
        (Some(app), _) => rows.push(Entry::new(wrap(RoleMenu::SetForApp), format!("Set for {app}\u{2026}")).enabled(facts.editable).into()),
        (None, Some(by_hand)) => {
            rows.push(Entry::new(wrap(RoleMenu::Toggle), if by_hand { "Follow Source" } else { "Set by Hand" }).enabled(facts.editable).into());
        }
        (None, None) => {}
    }
    rows.push(Entry::new(wrap(RoleMenu::CopyHex), "Copy Hex").into());
    rows.push(Entry::new(wrap(RoleMenu::CopyCode), "Copy Code").into());
    rows
}

/// Shows `rows` as the context menu of `opener` and returns the value picked at any depth.
pub fn show_menu<T: Clone + PartialEq + 'static>(ui: &mut egui::Ui, label: &str, opener: &Response, rows: &[MenuRow<T>]) -> Option<T> {
    Menu::context(label.to_owned(), opener).show(ui, |ui, _| menu_rows(ui, rows)).inner.flatten()
}

/// Puts `hex` or `code` on the clipboard for a copy row; other rows do nothing.
pub fn copy(ctx: &egui::Context, item: RoleMenu, hex: Rgba, code: &str) {
    match item {
        RoleMenu::CopyHex => ClipboardHandle::of(ctx).put(&[ClipItem::Text(hex.to_hex().into())]),
        RoleMenu::CopyCode => ClipboardHandle::of(ctx).put(&[ClipItem::Text(code.to_owned().into())]),
        _ => {}
    }
}
