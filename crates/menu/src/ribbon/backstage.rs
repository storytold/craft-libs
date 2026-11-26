//! A full-window File view with a side menu and a page body.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::fmt::Debug;
use std::hash::Hash;

use craft_ui::contract::{BodyCx, NoValue, Outcome};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Label;
use egui::{Response, Ui};

/// A full-window File page frame with a side menu, a Back command and one roving entry group.
#[derive(craft_ui::contract::Pattern)]
#[pattern(probe(BackstageView<'static, u32>))]
pub struct BackstageView<'a, K: Clone + Eq + Hash + Send + Sync + Debug + 'static> {
    _entries: &'a [BackstageEntry<'a, K>],
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + Debug + 'static> BackstageView<'a, K> {
    /// A File view with the given page shown.
    pub fn new(shown: K) -> Self {
        let _ = shown;
        todo!("sh.F8")
    }

    /// Whether the view offers the Back command.
    pub fn back(self, on: bool) -> Self {
        let _ = on;
        todo!("sh.F8")
    }

    /// Adds a group of entries to the side menu.
    pub fn group(self, entries: &'a [BackstageEntry<'a, K>]) -> Self {
        let _ = entries;
        todo!("sh.F8")
    }

    /// Places entries at the bottom of the side menu.
    pub fn bottom(self, entries: &'a [BackstageEntry<'a, K>]) -> Self {
        let _ = entries;
        todo!("sh.F8")
    }

    /// Names the page frame's heading.
    pub fn heading(self, heading: impl Into<Label>) -> Self {
        let _ = heading;
        todo!("sh.F8")
    }

    /// Requests focus on the shown entry for this pass.
    pub fn focus_shown(self, on: bool) -> Self {
        let _ = on;
        todo!("sh.F8")
    }

    /// Shows the side menu and the supplied page, reporting at most one event this pass.
    pub fn show(self, ui: &mut Ui, cx: &mut BodyCx<'_>, page: impl FnOnce(&mut Ui, &mut BodyCx<'_>)) -> BackstageOutput<K> {
        let _ = (ui, cx, page);
        todo!("sh.F8")
    }
}

/// A side-menu page entry or an action that runs immediately, with its supplied icon.
#[derive(Clone)]
pub struct BackstageEntry<'a, K> {
    _key: K,
    _icon: IconSpec<'a>,
}

impl<'a, K> BackstageEntry<'a, K> {
    /// An entry that shows the keyed page.
    pub fn page(key: K, label: impl Into<Label>, icon: impl Into<IconSpec<'a>>) -> Self {
        let _ = (key, label, icon);
        todo!("sh.F9")
    }

    /// An entry that runs the keyed action immediately.
    pub fn action(key: K, label: impl Into<Label>, icon: impl Into<IconSpec<'a>>) -> Self {
        let _ = (key, label, icon);
        todo!("sh.F9")
    }

    /// Whether the entry can be activated.
    pub fn enabled(self, on: bool) -> Self {
        let _ = on;
        todo!("sh.F9")
    }
}

/// The one page, action or Back event of the pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum BackstageEvent<K> {
    /// Show the keyed page.
    Show(K),
    /// Run the keyed action.
    Act(K),
    /// Return from the File view.
    Back,
}

/// The response and the one event of the File view this pass.
#[non_exhaustive]
pub struct BackstageOutput<K> {
    /// The view's response.
    pub response: Response,
    /// The event reported in this pass.
    pub event: Option<BackstageEvent<K>>,
}

impl<K> Outcome for BackstageOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        todo!("sh.F10")
    }
}

/// Commands in the File view's scope, after a focused field's own claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::CommandSet)]
#[command(prefix = "backstage", scope = "backstage")]
#[non_exhaustive]
pub enum BackstageCommands {
    /// Return from the File view with Escape.
    #[command(label = "Back", default = "Escape")]
    Back,
}
