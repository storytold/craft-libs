//! Gestures: Escape restores, an app change or an undo cancels, a cancelled gesture stays cancelled under its press, a
//! reset is one `Set`, a read-only component refuses edits and a composite adopts its children's edits.

use super::kit::{APP_VALUE, AT, HELD, INITIAL, PlainStyle, Scrub, near};
use craft_behavior::{CancelReason, EditEvent, Mixed, Sense};
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditReply, EditResponse, HookProps as _, MeasureCx, PaintUi, Props as _, Role, Show as _,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, Frames, trial};
use craft_ui::text::NumberField;
use egui::{Event, Key, Modifiers, Pos2, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

fn start() -> Pos2 {
    Pos2::new(AT.left() + 10.0, AT.center().y)
}

/// Pressed on the track, past the slop and moved once more: a drag in progress.
fn dragging(frames: &mut Frames, show: &mut impl FnMut(&mut Ui)) {
    frames.idle(3, &mut *show);
    frames.frame(vec![moved(start())], &mut *show);
    frames.frame(vec![press(start())], &mut *show);
    frames.frame(vec![moved(start() + Vec2::new(30.0, 0.0))], &mut *show);
    frames.frame(vec![moved(start() + Vec2::new(35.0, 0.0))], &mut *show);
}

/// The passes of a click on a toggle with `held` down: each pass's event count and whether it reports Alt.
fn click_toggle(held: Modifiers) -> Vec<(usize, bool)> {
    let mut frames = Frames::new();
    let mut on = false;
    let seen = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let out = ToggleButton::new("Bold", Bind::bound(&mut on)).show_at(ui, AT);
        seen.borrow_mut().push((out.events.len(), out.activation_mods.alt));
    };
    frames.hold(held);
    let at = AT.center();
    frames.idle(3, &mut show);
    frames.frame(vec![moved(at)], &mut show);
    frames.frame(vec![press(at)], &mut show);
    frames.frame(vec![release(at)], &mut show);
    frames.idle(2, &mut show);
    seen.take()
}

/// An Alt click reports Alt in the pass that applies the value, and nothing in idle passes or a plain click.
#[trial]
fn an_alt_click_on_a_toggle_reports_alt_in_activation_mods() {
    let alt = click_toggle(Modifiers::ALT);
    assert!(alt.iter().any(|&(events, alt)| events > 0 && alt), "{alt:?}");
    assert!(alt.iter().filter(|&&(events, _)| events == 0).all(|&(_, alt)| !alt), "{alt:?}");
    let plain = click_toggle(Modifiers::NONE);
    assert!(plain.iter().any(|&(events, _)| events > 0), "{plain:?}");
    assert!(plain.iter().all(|&(_, alt)| !alt), "{plain:?}");
}

/// A composite whose child is a value control: it adopts the child's edit as its own gesture.
#[derive(craft_ui::contract::Component)]
struct Wrapper<'a> {
    #[common]
    common: Common,
    value: Bind<'a, f32>,
}

impl Component for Wrapper<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = EditResponse<f32>;

    fn style(_: &StyleCx<'_>, _: WrapperStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        AT.size()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn bind(&mut self) -> Option<BindMut<'_, f32>> {
        Some(self.value.reborrow())
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let shown = cx.value().copied().unwrap_or(0.0);
        let child = ui.child("scrub", cx.rect, Scrub::new(Bind::given(shown)));
        cx.adopt(&child, &APP_VALUE, |value, mine| *mine = *value);
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f32> {
        cx.edit_response()
    }
}

/// A host that turns the bound field mixed during a drag cancels it, and the moves and the release that follow under the
/// same press leave the field mixed.
#[trial]
fn a_drag_does_not_write_over_a_host_that_turned_the_field_mixed() {
    let mut frames = Frames::new();
    let field = RefCell::new(Mixed::Same(INITIAL));
    let seen = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let out = Scrub::new(Bind::bound_mixed(&mut *field.borrow_mut())).show_at(ui, AT);
        seen.borrow_mut().extend(out.events.iter().cloned());
    };
    dragging(&mut frames, &mut show);
    assert!(matches!(*field.borrow(), Mixed::Same(value) if near(value, HELD)), "the drag writes through: {field:?}");
    seen.borrow_mut().clear();
    *field.borrow_mut() = Mixed::Mixed;
    frames.frame(vec![moved(start() + Vec2::new(38.0, 0.0))], &mut show);
    frames.frame(vec![moved(start() + Vec2::new(40.0, 0.0))], &mut show);
    frames.frame(vec![release(start() + Vec2::new(40.0, 0.0))], &mut show);
    frames.idle(2, &mut show);
    let events = seen.take();
    assert!(matches!(events.as_slice(), [EditEvent::Cancel { reason: CancelReason::HostChanged, before: None, .. }]), "one cancel: {events:?}");
    assert_eq!(*field.borrow(), Mixed::Mixed, "the host's change stands");
}

/// A composite whose field the host turned mixed drops the rest of its child's drag, also when the child cannot tell:
/// here the child is dragged to 0, the value the composite shows it for a mixed field. The next drag edits again.
#[trial]
fn a_childs_drag_does_not_write_over_a_host_that_turned_the_composite_mixed() {
    let mut frames = Frames::new();
    let field = RefCell::new(Mixed::Same(INITIAL));
    let seen = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let out = Wrapper { common: Common::new(), value: Bind::bound_mixed(&mut *field.borrow_mut()) }.id_salt("wrapper").show_at(ui, AT);
        seen.borrow_mut().extend(out.events.iter().cloned());
    };
    let edge = Pos2::new(AT.left(), start().y);
    dragging(&mut frames, &mut show);
    frames.frame(vec![moved(edge)], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(*field.borrow(), Mixed::Same(0.0), "the child's drag writes through");
    seen.borrow_mut().clear();
    *field.borrow_mut() = Mixed::Mixed;
    frames.frame(vec![moved(edge + Vec2::new(20.0, 0.0))], &mut show);
    frames.frame(vec![moved(edge + Vec2::new(25.0, 0.0))], &mut show);
    frames.frame(vec![release(edge + Vec2::new(25.0, 0.0))], &mut show);
    frames.idle(2, &mut show);
    let events = seen.take();
    assert!(matches!(events.as_slice(), [EditEvent::Cancel { reason: CancelReason::HostChanged, .. }]), "one cancel: {events:?}");
    assert_eq!(*field.borrow(), Mixed::Mixed, "the host's change stands");
    dragging(&mut frames, &mut show);
    frames.frame(vec![release(start() + Vec2::new(35.0, 0.0))], &mut show);
    frames.idle(2, &mut show);
    assert!(matches!(*field.borrow(), Mixed::Same(value) if near(value, HELD)), "a new drag edits the field: {field:?}");
}

/// A composite whose value is mixed maps the child's edit onto the start value: one `Begin` and one `Commit` that
/// begins from the mixed value, instead of dropping the edit.
#[trial]
fn a_mixed_composite_adopts_its_childs_edit_onto_the_start_value() {
    let mut frames = Frames::new();
    let mut field = Mixed::Mixed;
    let seen = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let out = Wrapper { common: Common::new(), value: Bind::bound_mixed(&mut field) }.id_salt("wrapper").show_at(ui, AT);
        seen.borrow_mut().extend(out.events.clone());
    };
    dragging(&mut frames, &mut show);
    frames.frame(vec![release(start() + Vec2::new(35.0, 0.0))], &mut show);
    frames.idle(2, &mut show);
    let events = seen.take();
    let commits: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EditEvent::Commit { before, after, .. } => Some((*before, *after)),
            EditEvent::Set { before, after, .. } => Some((*before, *after)),
            _ => None,
        })
        .collect();
    assert_eq!(commits.len(), 1, "one commit for one gesture: {events:?}");
    assert_eq!(commits[0].0, Mixed::Mixed, "the edit began from the mixed value");
    assert!(near(commits[0].1, HELD), "the child's last value is the commit's: {}", commits[0].1);
    assert!(matches!(field, Mixed::Same(value) if near(value, HELD)), "every target took the value: {field:?}");
}

/// A composite that takes clicks itself beside the number field whose edit it adopts.
#[derive(craft_ui::contract::Component)]
struct ClickableField<'a> {
    #[common]
    common: Common,
    value: Bind<'a, f64>,
}

impl Component for ClickableField<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = EditResponse<f64>;

    fn style(_: &StyleCx<'_>, _: ClickableFieldStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        AT.size()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.value.reborrow())
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let shown = cx.value().copied().unwrap_or(0.0);
        let (field, _) = cx.rect.split_left_right_at_fraction(0.5);
        let child = ui.child("field", field, NumberField::new("Size", Bind::given(Some(shown))));
        cx.adopt(&child, &0.0, |value, mine| *mine = value.unwrap_or_default());
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f64> {
        cx.edit_response()
    }
}

/// A press on the composite itself that ends a refused typed value of its child is no drag: the value from before the
/// edit comes back, not the first digit.
#[trial]
fn a_press_on_a_composite_that_ends_its_childs_text_is_no_drag() {
    let value = Rc::new(RefCell::new(10.0));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.borrow_mut();
        let field = ClickableField { common: Common::new(), value: Bind::bound(&mut *now) };
        field.before_edit(|edit| if *edit.new <= 40.0 { EditReply::Accept } else { EditReply::Refuse }).show_at(ui, AT);
    });
    fixture.settle();
    let field = *fixture.by_role(Role::SPIN_BUTTON).first().expect("the number field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).settle();
    for text in ["4", "2"] {
        fixture.frame(vec![Event::Text(text.into())]).settle();
        assert_eq!(*value.borrow(), 4.0, "typed {text}");
    }
    let own = Pos2::new(AT.right() - 4.0, AT.center().y);
    fixture.frame(vec![moved(own)]).frame(vec![press(own)]).settle();
    fixture.frame(vec![release(own)]).settle();
    assert_eq!(*value.borrow(), 10.0);
}
