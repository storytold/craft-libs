//! Host controls follow the transform fields without moving the existing bar members.
use craft_behavior::kurbo::Rect;
use craft_draw::ui::transform::{BarSlot, TransformBar, TransformEdit, TransformGroups, TransformSession, TransformSettings};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::testing::{Fixture, trial};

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
fn transform_bar_host_slot_follows_fields_before_existing_checks_and_warp_switch() {
    let fixture = fixture(false, true);
    let angle = fixture.by_label("Angle").expect("angle field");
    let added = fixture.by_label("After-fields option").expect("host control");
    let reference = fixture.by_label("Show Reference Point").expect("existing check");
    let extra = fixture.by_label("Existing extra").expect("existing extra");
    let warp = fixture.by_label("Switch between free transform and warp modes").expect("warp switch");
    assert!(angle.rect.right() <= added.rect.left());
    assert!(added.rect.right() <= reference.rect.left());
    assert!(reference.rect.right() <= extra.rect.left());
    assert!(added.rect.right() <= warp.rect.left());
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
    assert!(angle.rect.right() <= skew_h.rect.left());
    assert!(skew_h.rect.right() <= skew_v.rect.left());
    assert!(skew_v.rect.right() <= interpolation.rect.left());
    assert!(interpolation.rect.right() <= reference.rect.left());
    assert!(reference.rect.right() <= extra.rect.left());
}

const WARP_SWITCH: &str = "Switch between free transform and warp modes";

#[trial]
fn transform_bar_actions_keep_their_identity_when_warp_ends() {
    let warping = std::rc::Rc::new(std::cell::Cell::new(true));
    let phase = warping.clone();
    let mut bar = action_bar_phase(true, move || phase.get(), 2200.0);
    let actions = |bar: &Fixture, cancel, commit| [WARP_SWITCH, cancel, commit].map(|label| bar.by_label(label).unwrap().node);
    let warp = actions(&bar, "Cancel warp", "Commit warp");
    let reset = bar.by_label("Reset warp").unwrap().node;

    warping.set(false);
    bar.settle();
    assert_eq!(actions(&bar, "Cancel transform", "Commit transform"), warp);
    assert!(bar.target(reset).is_none());

    warping.set(true);
    bar.settle();
    assert_eq!(bar.by_label("Reset warp").unwrap().node, reset);
}

fn action_bar(adjacent: bool, warping: bool, width: f32) -> Fixture {
    action_bar_phase(adjacent, move || warping, width)
}

fn action_bar_phase(adjacent: bool, warping: impl Fn() -> bool + 'static, width: f32) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Options", BarKind::Options)
            .trailing(|ui, _| {
                Text::new("Window controls").show(ui);
            })
            .show(ui, |ui, _| {
                Text::new("Current tool").show(ui);
                let mut session = TransformSession::<()>::new(Rect::new(0.0, 0.0, 200.0, 100.0));
                if warping() {
                    let _ = session.apply(TransformEdit::Warp(()), 0.0);
                }
                let bar = TransformBar::new("Transform", &session, Bind::given(TransformSettings::default()))
                    .extra(BarSlot::new(|ui| {
                        Text::new("Box option").show(ui);
                    }))
                    .warp_fields(BarSlot::new(|ui| {
                        Text::new("Warp option").show(ui);
                    }));
                let bar = if adjacent { bar.actions_after_fields() } else { bar };
                bar.show(ui);
            });
    });
    fixture.window(egui::vec2(width, 400.0)).settle();
    fixture
}

#[trial]
fn transform_bar_adjacent_actions_stay_next_to_the_fields_on_wide_windows() {
    for (warping, field, cancel, commit) in
        [(false, "Box option", "Cancel transform", "Commit transform"), (true, "Warp option", "Cancel warp", "Commit warp")]
    {
        let wide = action_bar(true, warping, 2200.0);
        let wider = action_bar(true, warping, 2600.0);
        let pinned = action_bar(false, warping, 2600.0);
        let field = wide.by_label(field).expect("last option").rect;
        let switch = wide.by_label(WARP_SWITCH).expect("Warp switch").rect;
        let cancel_button = wide.by_label(cancel).expect("cancel button").rect;
        let commit_button = wide.by_label(commit).expect("commit button").rect;
        let first = if warping {
            let reset = wide.by_label("Reset warp").expect("reset button").rect;
            assert!(reset.right() <= switch.left());
            reset
        } else {
            switch
        };
        assert!(field.right() <= first.left() && switch.right() <= cancel_button.left() && cancel_button.right() <= commit_button.left());
        let group_gap = first.left() - field.right();
        let button_gap = commit_button.left() - cancel_button.right();
        assert!(group_gap > button_gap, "leave more space between groups than between the action buttons");
        assert!(group_gap < 2.0 * first.width(), "the end group is detached from the fields: {field:?}, {first:?}");
        assert!(switch.right() < cancel_button.left(), "separate Warp from the action buttons");
        assert!(wider.by_label(cancel).unwrap().rect.left() < cancel_button.left() + cancel_button.width());
        let pinned_commit = pinned.by_label(commit).expect("default commit button").rect;
        let pinned_switch = pinned.by_label(WARP_SWITCH).expect("default Warp switch").rect;
        assert!(pinned_commit.left() > commit_button.right() + commit_button.width(), "the default bar still pins the buttons");
        assert!(pinned_commit.right() <= pinned_switch.left(), "the default bar still ends with the Warp switch");
    }
}

#[trial]
fn transform_bar_adjacent_actions_stay_visible_when_the_fields_overflow() {
    let width = 540.0;
    let fixture = action_bar(true, false, width);
    let switch = fixture.by_label(WARP_SWITCH).expect("Warp switch").rect;
    let cancel = fixture.by_label("Cancel transform").expect("cancel button").rect;
    let commit = fixture.by_label("Commit transform").expect("commit button").rect;
    let window_controls = fixture.by_label("Window controls").expect("outer bar end").rect;
    assert!(switch.left() > 0.0 && switch.right() <= cancel.left());
    assert!(cancel.right() <= commit.left() && commit.right() <= window_controls.left());
    assert!(window_controls.right() <= width);
    assert!(commit.right() > width / 2.0, "actions should stay at the end when fields overflow");
}
