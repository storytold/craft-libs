//! `ui.preferences.page` on an app's [`PreferencesState`].
//!
//! The app's method table hands the method to [`preferences_method`].

use crate::protocol::Params;
use craft_ui::patterns::preferences::PreferencesState;
use serde_json::Value;

/// `ui.preferences.page {page}` selects the preferences page `page`; an id not in `pages` is an error. Every other
/// method returns `None`.
pub fn preferences_method(state: &mut PreferencesState, pages: &[&str], method: &str, params: &Value) -> Option<Result<Value, String>> {
    if method != "ui.preferences.page" {
        return None;
    }
    Some(select(state, pages, params))
}

/// Checks the parameters of `ui.preferences.page` and selects its page.
fn select(state: &mut PreferencesState, pages: &[&str], params: &Value) -> Result<Value, String> {
    let params = Params(params).only(None, &["page"])?;
    let checked = Params(&params);
    let page = checked.str_field("page")?.ok_or("missing `page`")?;
    if !pages.contains(&page) {
        return Err(format!("unknown page `{page}` (pages: {})", pages.join(", ")));
    }
    state.selected = page.to_owned();
    Ok(Value::Null)
}
