//! Host controls follow the transform fields without moving the existing bar members.
use craft_behavior::kurbo::Rect;
use craft_draw::ui::transform::{BarSlot, TransformBar, TransformEdit, TransformGroups, TransformSession, TransformSettings};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::display::Text;
use craft_ui::testing::{Fixture, trial};
use std::cell::Cell;
use std::rc::Rc;

fn fixture(warping: bool, added: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let mut session = TransformSession::<()>::new(Rect::new(0.0, 0.0, 200.0, 100.0));
        if warping {
            let _ = session.apply(TransformEdit::Warp(()), 0.0);
        }
        let mut groups = TransformGroups::NONE;
        groups.reference = true;
        groups.angle = true;
        let mut bar = TransformBar::new("Transform", &session, Bind::given(TransformSettings::default()));
        if added {
            bar = bar.groups(groups).after_fields(BarSlot::new(|ui| {
                Checkbox::new(Bind::given(false)).label("After-fields option").enabled(false).show(ui);
            }));
        }
        bar.extra(BarSlot::new(|ui| {
            Text::new("Existing extra").show(ui);
        }))
        .warp_fields(BarSlot::new(|ui| {
            Text::new("Warp fields").show(ui);
        }))
        .show(ui);
    });
    // The default complete bar must be visible so its trailing members can be compared too.
    fixture.window(egui::vec2(2400.0, 900.0)).settle();
    fixture
}

#[trial]
fn transform_bar_host_slot_follows_fields_before_existing_extra_and_warp_switch() {
    let fixture = fixture(false, true);
    let reference = fixture.by_label("Show Reference Point").expect("existing check");
    let angle = fixture.by_label("Angle").expect("angle field");
    let added = fixture.by_label("After-fields option").expect("host control");
    let extra = fixture.by_label("Existing extra").expect("existing extra");
    let warp = fixture.by_label("Switch between free transform and warp modes").expect("warp switch");
    assert!(reference.rect.right() <= angle.rect.left());
    assert!(angle.rect.right() <= added.rect.left());
    assert!(added.rect.right() <= extra.rect.left());
    assert!(added.rect.right() <= warp.rect.left());
}

/// Typing the same numbers puts the reference point the zero's distance further along than from the document's origin.
#[trial]
fn typed_x_and_y_count_from_the_position_zero() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use craft_behavior::kurbo::Point;
    use egui::{Key, Modifiers};

    let typed = |zero: Point| {
        let session = Rc::new(RefCell::new(TransformSession::<()>::new(Rect::new(0.0, 0.0, 200.0, 100.0))));
        let shown = Rc::clone(&session);
        let mut fixture = Fixture::new(move |ui| {
            let out = TransformBar::new("Transform", &shown.borrow(), Bind::given(TransformSettings::default())).position_zero(zero).show(ui);
            for edit in out.edits {
                let _ = shown.borrow_mut().apply(edit, 0.0);
            }
        });
        fixture.window(egui::vec2(2400.0, 900.0)).settle();
        for (label, value) in [("X position", "70"), ("Y position", "45")] {
            let field = fixture.by_label(label).expect("a position field");
            fixture.click(&field);
            fixture.key(Key::A, Modifiers::COMMAND);
            fixture.type_text(value);
            fixture.key(Key::Enter, Modifiers::NONE);
            fixture.idle(3);
        }
        session.borrow().state().pivot
    };
    let zero = Point::new(40.0, 10.0);
    let moved = typed(zero) - typed(Point::ZERO);
    assert!((moved - zero.to_vec2()).hypot() < 1e-6, "{moved:?}");
}

#[trial]
fn transform_bar_host_slot_does_not_replace_the_warp_phase_fields() {
    let fixture = fixture(true, true);
    assert!(fixture.by_label("After-fields option").is_none());
    assert!(fixture.by_label("Warp fields").is_some());
    assert!(fixture.by_label("Existing extra").is_none());
}

#[trial]
fn transform_bar_without_a_host_slot_keeps_the_default_strip_and_existing_extra() {
    let fixture = fixture(false, false);
    assert!(fixture.by_label("After-fields option").is_none());
    let angle = fixture.by_label("Angle").expect("angle");
    let skew_h = fixture.by_label("Horizontal skew").expect("horizontal skew");
    let skew_v = fixture.by_label("Vertical skew").expect("vertical skew");
    let interpolation = fixture.by_label("Interpolation").expect("interpolation");
    let reference = fixture.by_label("Show Reference Point").expect("reference point");
    let extra = fixture.by_label("Existing extra").expect("existing extra");
    assert!(reference.rect.right() <= angle.rect.left());
    assert!(angle.rect.right() <= skew_h.rect.left());
    assert!(skew_h.rect.right() <= skew_v.rect.left());
    assert!(skew_v.rect.right() <= interpolation.rect.left());
    assert!(interpolation.rect.right() <= extra.rect.left());
}

const SWITCH: &str = "Switch between free transform and warp modes";

/// The bar in a `width` wide window, in the Warp phase or not. The returned counts are the commits and the cancels it
/// reported.
fn ending(warping: bool, width: f32) -> (Fixture, Rc<Cell<(u32, u32)>>) {
    let ended = Rc::new(Cell::new((0, 0)));
    let seen = Rc::clone(&ended);
    let mut fixture = Fixture::new(move |ui| {
        let mut session = TransformSession::<()>::new(Rect::new(0.0, 0.0, 200.0, 100.0));
        if warping {
            let _ = session.apply(TransformEdit::Warp(()), 0.0);
        }
        let out = TransformBar::new("Transform", &session, Bind::given(TransformSettings::default()))
            .warp_fields(BarSlot::new(|ui| {
                Text::new("Warp fields").show(ui);
            }))
            .show(ui);
        let (commits, cancels) = seen.get();
        seen.set((commits + u32::from(out.apply), cancels + u32::from(out.discard)));
    });
    fixture.window(egui::vec2(width, 900.0)).settle();
    (fixture, ended)
}

#[trial]
fn cancel_and_commit_follow_the_last_setting_in_a_wide_bar_in_both_phases() {
    for (warping, last, cancel, commit) in
        [(false, SWITCH, "Cancel transform", "Commit transform"), (true, "Reset warp", "Cancel warp", "Commit warp")]
    {
        let rects = |width: f32| {
            let (bar, _) = ending(warping, width);
            [last, cancel, commit].map(|label| bar.by_label(label).unwrap_or_else(|| panic!("no {label} at {width}")).rect)
        };
        let (wide, wider) = (rects(2400.0), rects(3000.0));
        let gap = wide[1].left() - wide[0].right();
        assert!(gap >= 0.0 && gap < wide[1].width(), "{cancel} is {gap} pt past {last}");
        assert!(wide[1].right() <= wide[2].left(), "{cancel} comes before {commit}");
        assert_eq!(wide, wider, "a wider window moves neither button away from the settings");
    }
}

#[trial]
fn cancel_and_commit_stay_in_view_and_work_while_a_narrow_bar_scrolls_its_settings() {
    for (warping, width, cancel, commit) in [(false, 420.0, "Cancel transform", "Commit transform"), (true, 180.0, "Cancel warp", "Commit warp")] {
        let (mut bar, ended) = ending(warping, width);
        let (cancel, commit) = (bar.by_label(cancel).expect("cancel"), bar.by_label(commit).expect("commit"));
        assert!(cancel.rect.left() >= 0.0 && commit.rect.right() <= width, "both are in the window: {:?} {:?}", cancel.rect, commit.rect);
        bar.click(&cancel);
        assert_eq!(ended.get(), (0, 1), "cancel works at {width}");
        bar.click(&commit);
        assert_eq!(ended.get(), (1, 1), "commit works at {width}");
    }
}

#[trial]
fn typed_inches_use_the_document_resolution_with_pixel_rulers() {
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};
    use std::cell::RefCell;

    let session = Rc::new(RefCell::new(TransformSession::<()>::new(Rect::new(0.0, 0.0, 300.0, 150.0))));
    let shown = Rc::clone(&session);
    let mut fixture = Fixture::new(move |ui| {
        let mut settings = TransformSettings::default();
        settings.size_unit = Some(UnitKind::Inches);
        let out = TransformBar::new("Transform", &shown.borrow(), Bind::given(settings)).pixels_per_inch(300.0).show(ui);
        for edit in out.edits {
            let _ = shown.borrow_mut().apply(edit, 0.0);
        }
    });
    fixture.window(egui::vec2(2400.0, 900.0)).settle();
    let field = fixture.by_label("Width").expect("width field");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("2");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
    let quad = session.borrow().state().quad;
    assert!((quad[1].distance(quad[0]) - 600.0).abs() < 1e-6, "{quad:?}");
}
