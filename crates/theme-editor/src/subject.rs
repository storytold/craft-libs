//! The theme under inspection, what the user picked in the panels, and the explanation the panels share.

use crate::session::Sessions;
use craft_theme::{AppId, AppSizes, Appearance, ColorToken, Explained, ThemeDef, explain_sized};
use craft_ui::contract::{MemoProps, PlainData, Tracked};
use egui::{Context, Id};
use std::sync::Arc;

/// The theme and appearance the panels explain, the app whose pins apply, and the app's size overrides. Every field is
/// a tracked value or a plain one, so a view or a derived value keyed on a subject follows every change of it.
#[derive(Clone, Copy, MemoProps)]
pub struct ThemeSubject<'a> {
    /// The committed draft of the theme's session.
    pub(crate) theme: &'a Tracked<Arc<ThemeDef>>,
    #[memo_props(hash = "a plain value: mode, contrast, size, text size and motion")]
    pub(crate) appearance: Appearance,
    #[memo_props(hash = "an app id: a string")]
    pub(crate) app: Option<&'a AppId>,
    pub(crate) sizes: &'a Tracked<AppSizes>,
}

impl<'a> ThemeSubject<'a> {
    /// The subject `theme` shows in `appearance` with the size overrides `sizes`, and no app pins.
    pub fn new(theme: &'a Tracked<Arc<ThemeDef>>, appearance: Appearance, sizes: &'a Tracked<AppSizes>) -> Self {
        ThemeSubject { theme, appearance, app: None, sizes }
    }

    /// The pins of `app` apply.
    #[must_use]
    pub fn app(mut self, app: &'a AppId) -> Self {
        self.app = Some(app);
        self
    }

    /// The theme explained.
    pub fn theme(&self) -> &'a ThemeDef {
        self.theme
    }
}

/// The id the explanation is derived under: one for every panel, so they share one build.
pub(crate) fn explanation_id() -> Id {
    Id::new("craft-theme-editor.explained")
}

/// The explanation of `subject`: built once per subject and shared by every panel that asks for it in a frame.
pub fn explained(ctx: &Context, subject: &ThemeSubject<'_>) -> Arc<Explained> {
    craft_ui::runtime::derived::derived(ctx, explanation_id(), subject, || {
        explain_sized(subject.theme, subject.appearance, subject.app, subject.sizes)
    })
}

/// A row the user picked in the browser, the Problems view or the detail: a colour token, or a size by its
/// path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum Pick {
    /// A colour token.
    Token(ColorToken),
    /// A size, by its path such as `size.control.md`.
    Size(String),
}

/// What the theme panels share: the sessions of the themes opened, the picked row, the row Problems asks the browser to
/// bring into view, and the app layer. Its fields are apart, so a host can lend a session's draft and the app layer to
/// a subject while a panel edits the pick.
#[derive(Default)]
#[non_exhaustive]
pub struct ThemeWorkspace {
    /// One session per theme opened in this run.
    pub sessions: Sessions,
    /// The row picked in the browser, the Problems view or the detail.
    pub pick: Tracked<Option<Pick>>,
    /// A row the Problems view asked the browser to bring into view; the browser clears it once it has.
    pub reveal: Tracked<Option<Pick>>,
    /// The app's size overrides: the sizes the panels explain with.
    pub sizes: Tracked<AppSizes>,
}

impl ThemeWorkspace {
    /// A workspace with no session, an empty app layer and nothing picked.
    pub fn new() -> Self {
        Self::default()
    }
}
