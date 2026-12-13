//! A deferred text edit can reject Enter without ever starting a value gesture.
use std::cell::{Cell, RefCell};

use craft_behavior::{NumberCodec, PartKey, Sense};
use craft_ui::contract::{Bind, BindMut, Common, Component, Edit as _, EditResponse, Input, MeasureCx, PartsCx, Props as _, Role, Show as _};
use craft_ui::primitives::{TextKey, TextOptions};
use craft_ui::style::StyleCx;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::click;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2};

const TEXT: PartKey = PartKey::new("deferred-number");

#[derive(Debug)]
struct Flags {
    refused_submit: bool,
    kept_rejected: bool,
    response_rejected: bool,
    escaped: bool,
    has_value_event: bool,
}

#[derive(craft_ui::contract::Component)]
struct DeferredField<'a> {
    #[common]
    common: Common,
    value: Bind<'a, Option<f64>>,
    cancel_rejected: bool,
    reports: &'a RefCell<Vec<Flags>>,
}

impl Component for DeferredField<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<Option<f64>>;

    fn style(_: &StyleCx<'_>, _: DeferredFieldStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let options = TextOptions { live: false, cancel_rejected_submit: self.cancel_rejected, ..TextOptions::default() };
        let shown = cx.value().copied().unwrap_or_default();
        cx.text(TextKey::new(TEXT), cx.content_rect, &NumberCodec::default(), &shown, &options);
    }

    fn bind(&mut self) -> Option<BindMut<'_, Option<f64>>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> Self::Output {
        let edit = cx.edit_response();
        if let Some(text) = cx.text(&TextKey::<Option<f64>>::new(TEXT)) {
            self.reports.borrow_mut().push(Flags {
                refused_submit: text.refused_submit,
                kept_rejected: text.rejected,
                response_rejected: edit.rejected,
                escaped: edit.escaped,
                has_value_event: edit.events.iter().any(|event| event.value().is_some()),
            });
        }
        edit
    }
}

#[trial]
fn a_cancelled_numeric_submit_reports_once_without_a_value_gesture() {
    // The new signal distinguishes a cancelled Enter from a retained draft, blur and Escape.
    for (cancel_rejected, end) in [(true, "enter"), (false, "enter"), (true, "blur"), (true, "escape")] {
        let mut frames = Frames::new();
        let value = RefCell::new(Some(30.0));
        let reports = RefCell::new(Vec::new());
        let at = Cell::new(Pos2::ZERO);
        let mut show = |ui: &mut egui::Ui| {
            let mut held = value.borrow_mut();
            let out = DeferredField { common: Common::new(), value: Bind::bound(&mut *held), cancel_rejected, reports: &reports }
                .id_salt("deferred-number")
                .label("Deferred number")
                .show(ui);
            at.set(out.response.rect.center());
        };
        frames.idle(3, &mut show);
        click(&mut frames, at.get(), &mut show);
        frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
        frames.frame(vec![Event::Text("abc".into())], &mut show);
        match end {
            "enter" => {
                frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
            }
            "escape" => {
                frames.frame(vec![key_press(Key::Escape, Modifiers::NONE)], &mut show);
            }
            _ => {
                click(&mut frames, Pos2::new(300.0, 200.0), &mut show);
            }
        }
        frames.idle(3, &mut show);
        let flags = reports.borrow();
        assert_eq!(
            flags.iter().filter(|f| f.refused_submit).count(),
            usize::from(cancel_rejected && end == "enter"),
            "{cancel_rejected} {end}: {flags:?}"
        );
        assert_eq!(
            flags.iter().filter(|f| f.kept_rejected).count(),
            usize::from(!cancel_rejected && end == "enter"),
            "old retained-draft flag: {flags:?}"
        );
        assert_eq!(
            flags.iter().filter(|f| f.response_rejected).count(),
            usize::from(cancel_rejected && matches!(end, "enter" | "blur")),
            "old response flag: {flags:?}"
        );
        assert_eq!(flags.iter().filter(|f| f.escaped).count(), usize::from(end == "escape"), "old escape flag: {flags:?}");
        assert!(flags.iter().all(|f| !f.has_value_event), "no applied value gesture: {flags:?}");
        assert_eq!(*value.borrow(), Some(30.0));
    }
}
