//! Stories of `GroupBox`.

use super::GroupBox;
use crate::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _, Validity};
use crate::layout_components::Stack;
use crate::runtime::env::Message;
use crate::sections::GateLook;
use crate::sections::sample::body;
use crate::style::SurfaceKind;
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use crate::text::NumberField;
use craft_behavior::Mixed;
use egui::Ui;

fn toggle_gate(fixture: &mut Fixture) {
    let gate = fixture.by_role(Role::CHECK_BOX).into_iter().find(|check| fixture.tree().name_of(check.node) == Some("Enable"));
    if let Some(gate) = gate {
        fixture.click(&gate);
    }
}

#[story(GroupBox<'static>, covers = [Default], drive = Drive::Custom(toggle_gate))]
fn group_box(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    GroupBox::new("Grid", Some(data.bind("gate", true))).show(ui, |ui, _| body(ui)).into()
}

fn toggle_switch(fixture: &mut Fixture) {
    if let Some(switch) = fixture.by_role(Role::SWITCH).into_iter().next() {
        fixture.click(&switch);
    }
}

/// The gate as a switch at the end of the header in place of the check box lead.
#[story(GroupBox<'static>, covers = [], drive = Drive::Custom(toggle_switch))]
fn group_box_with_a_switch_gate(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    GroupBox::new("Grid", Some(data.bind("gate", true))).gate_look(GateLook::Switch).show(ui, |ui, _| body(ui)).into()
}

#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_without_gate(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    GroupBox::new("Grid", None).show(ui, |ui, _| body(ui)).into()
}

#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_gate_off(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    GroupBox::new("Grid", Some(data.bind("gate", false))).show(ui, |ui, _| body(ui)).into()
}

#[story(GroupBox<'static>, covers = [Mixed], drive = Drive::Never)]
fn group_box_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    GroupBox::new("Grid", Some(data.bind_mixed("mixed", Mixed::Mixed))).show(ui, |ui, _| body(ui)).into()
}

#[story(GroupBox<'static>, covers = [Invalid], drive = Drive::Never)]
fn group_box_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_on = |on: &bool| if *on { Validity::Refuse(Message::new("Not available")) } else { Validity::Ok };
    GroupBox::new("Grid", Some(data.bind("gate", true).check(refuse_on))).show(ui, |ui, _| body(ui)).into()
}

fn toggle_apply(fixture: &mut Fixture) {
    if let Some(check) = fixture.by_role(Role::CHECK_BOX).into_iter().next() {
        fixture.click(&check);
    }
}

#[story(GroupBox<'static>, covers = [], drive = Drive::Custom(toggle_apply))]
fn group_box_apply(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let value = *data.value("opacity", Mixed::<Option<f64>>::Mixed);
    GroupBox::apply("Opacity", data.bind("apply", false))
        .show(ui, |ui, _| {
            NumberField::new("Opacity", Bind::given(value)).show(ui);
        })
        .into()
}

#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_apply_on(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    GroupBox::apply("Opacity", data.bind("apply", true))
        .show(ui, |ui, _| {
            NumberField::new("Opacity", Bind::given(Some(80.0))).show(ui);
        })
        .into()
}

/// A bulk-edit row one level under another: Flow's check box and field start a child inset in from Opacity's.
#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_apply_child(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    // The rows are as wide as their content, so the stack that holds them lines up their start edges.
    let rows = Stack::new().show(ui, |ui, _| {
        let opacity = GroupBox::apply("Opacity", data.bind("apply", true)).id_salt("opacity").show(ui, |ui, _| {
            NumberField::new("Opacity", Bind::given(Some(80.0))).show(ui);
        });
        GroupBox::apply("Flow", data.bind("flow", false)).id_salt("flow").level(1).show(ui, |ui, _| {
            NumberField::new("Flow", Bind::given(Some(100.0))).show(ui);
        });
        opacity
    });
    match rows.inner {
        Some(opacity) => opacity.into(),
        None => rows.output.into(),
    }
}

#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_apply_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    GroupBox::apply("Opacity", data.bind_mixed("mixed", Mixed::<bool>::Mixed)).show(ui, |_, _| {}).into()
}

#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_apply_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_on = |on: &bool| if *on { Validity::Refuse(Message::new("Not available")) } else { Validity::Ok };
    GroupBox::apply("Opacity", data.bind("apply", true).check(refuse_on)).show(ui, |_, _| {}).into()
}

/// A foldable box that starts open: the disclosure leads the header and folds the body.
#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_foldable(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    GroupBox::new("Grid", None).foldable(true).show(ui, |ui, _| body(ui)).into()
}

/// A foldable box that starts closed: the header alone.
#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_foldable_closed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    GroupBox::new("Grid", None).foldable(false).show(ui, |ui, _| body(ui)).into()
}

/// A box on a floating card's surface, as wide as its content: the frame and its shadow are the popup surface's.
#[story(GroupBox<'static>, covers = [], drive = Drive::Never)]
fn group_box_on_a_popup_surface(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    GroupBox::new("Rendering", None).fill(false).surface(SurfaceKind::Popup).show(ui, |ui, _| body(ui)).into()
}
