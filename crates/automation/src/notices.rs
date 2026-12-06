//! `ui.notice` on an app's [`NoticeCenter`].
//!
//! The app's method table hands the method to [`notice_method`].

use craft_ui::notices::NoticeCenter;
use egui::Context;
use serde_json::Value;

/// `ui.notice {text, error?, sticky?}` posts one notice through [`NoticeCenter::enqueue`] and requests a repaint so
/// the notice shows without other input; `sticky: true` keeps it until dismissed. Unknown fields and empty text are
/// refused; every other method returns `None`.
// P3(chrome-w3): ch.F13
#[allow(dead_code)]
pub fn notice_method(center: &NoticeCenter, ctx: &Context, method: &str, params: &Value) -> Option<Result<Value, String>> {
    let _ = (center, ctx, method, params);
    todo!("ch.F13")
}
