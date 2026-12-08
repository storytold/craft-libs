//! What the shared Appearance group edits and asks for: a draft the app commits ([`SuiteClient::commit`]) and the
//! actions the group hands to its host.
//!
//! [`SuiteClient::commit`]: crate::SuiteClient::commit

use craft_theme::ThemeId;

use crate::SelectionChange;

/// Whose choice a draft's change is written to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// This app's own choice.
    #[default]
    ThisApp,
    /// The suite's choice, which every app follows; the fields it sets are cleared from every app's own choice.
    AllApps,
}

/// The Appearance group's pending edit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppearanceDraft {
    /// Where [`change`](Self::change) is written.
    pub target: Target,
    /// Clear this app's whole own choice first, so it follows the suite in every field.
    pub same_as_all_apps: bool,
    /// The fields the user changed.
    pub change: SelectionChange,
}

/// What the Appearance group asks its host to do, outside the draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppearanceAction {
    /// Pick a `.crafttheme` file and install it.
    Import,
    /// Delete an installed theme from the library, after confirmation.
    Remove(ThemeId),
    /// Mark a theme as a favourite of every app, or unmark it.
    Favorite(ThemeId, bool),
}
