//! `ui.preferences.page` on an app's [`PreferencesState`].
//!
//! The app's method table hands the method to [`preferences_method`].

use craft_ui::patterns::preferences::PreferencesState;
use serde_json::Value;

/// `ui.preferences.page {page}` selects the preferences page `page`; an id not in `pages` is an error. Every other
/// method returns `None`.
// P3(chrome-w3): ch.F14
#[allow(dead_code)]
pub fn preferences_method(state: &mut PreferencesState, pages: &[&str], method: &str, params: &Value) -> Option<Result<Value, String>> {
    let _ = (state, pages, method, params);
    todo!("ch.F14")
}
