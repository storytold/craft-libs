//! `ui.notice` on an app's [`NoticeCenter`].
//!
//! The app's method table hands the method to [`notice_method`].

use crate::protocol::Params;
use craft_theme::variant::Tone;
use craft_ui::notices::{NoticeCenter, PostedNotice};
use egui::Context;
use serde_json::Value;

/// `ui.notice {text, error?, sticky?}` posts one notice through [`NoticeCenter::enqueue`] and requests a repaint so
/// the notice shows without other input; `error: true` posts it in the bad tone and `sticky: true` keeps it until
/// dismissed. Unknown fields and empty text are refused; every other method returns `None`.
pub fn notice_method(center: &NoticeCenter, ctx: &Context, method: &str, params: &Value) -> Option<Result<Value, String>> {
    if method != "ui.notice" {
        return None;
    }
    Some(post(center, ctx, params))
}

/// Checks the parameters of `ui.notice` and posts its notice.
fn post(center: &NoticeCenter, ctx: &Context, params: &Value) -> Result<Value, String> {
    let params = Params(params).only(None, &["text", "error", "sticky"])?;
    let read = Params(&params);
    let text = read.str_field("text")?.filter(|text| !text.trim().is_empty()).ok_or("`text` must be a non-empty string")?;
    let mut notice = PostedNotice::new(text);
    if read.bool_field("error")?.unwrap_or(false) {
        notice = notice.tone(Tone::Bad);
    }
    if read.bool_field("sticky")?.unwrap_or(false) {
        notice = notice.sticky();
    }
    center.enqueue(notice);
    // The center delivers at its next `show`; without other input no frame would run it.
    ctx.request_repaint();
    Ok(Value::Null)
}
