//! `ui.notice` on a shown notice center.

use craft_automation::notices::notice_method;
use craft_ui::notices::{NoticeCenter, ToastStack};
use craft_ui::runtime::env::WindowKey;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use serde_json::{Value, json};

/// `ui.notice` posts one notice the shown center delivers without other input; a call with an unknown field, blank
/// text or a flag that is no boolean is refused and posts nothing, and another method is not `ui.notice`'s.
#[trial]
fn ui_notice_posts_one_notice_and_refuses_unknown_fields() {
    let center = NoticeCenter::new();
    let shown = center.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.clone().show(ui);
        ToastStack::show(ui, &WindowKey::main(), ui.max_rect());
    });
    fixture.room(Vec2::new(800.0, 600.0)).motion(craft_behavior::MotionMode::Off).settle();
    let text = "Couldn't export “poster.png”";
    let painted = |fixture: &Fixture| fixture.texts().iter().filter(|run| run.text == text).count();
    let ctx = fixture.ctx().clone();
    let call = |method: &str, params: Value| notice_method(&center, &ctx, method, &params);

    assert_eq!(call("ui.notice", json!({"text": text, "error": true, "sticky": true})), Some(Ok(Value::Null)));
    fixture.settle();
    assert_eq!(painted(&fixture), 1, "the notice shows once");

    for params in [json!({"text": text, "colour": "red"}), json!({"text": "  "}), json!({"text": text, "error": "yes"})] {
        assert!(matches!(call("ui.notice", params.clone()), Some(Err(_))), "{params} is refused");
    }
    fixture.settle();
    assert_eq!(painted(&fixture), 1, "a refused call posts nothing");
    assert_eq!(call("ui.dialog.confirm", json!({"text": text})), None, "another method is not ui.notice's");
}
