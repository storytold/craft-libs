//! Stories of `LinkedFields`.

use super::{LinkMode, LinkedFields, LinkedLayout};
use crate::contract::{Bind, Props as _, Show as _, SideLabel, Sizing, Validity};
use crate::runtime::env::{Message, UnitKind};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::Mixed;
use craft_theme::ControlSize;
use egui::Ui;

#[story(LinkedFields<'static, 2>, covers = [Default], drive = Drive::Type("120"))]
fn linked_fields(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let size = *data.choice("size", ControlSize::Md, &[("Sm", ControlSize::Sm), ("Md", ControlSize::Md)]);
    let disabled = *data.value("disabled", false);
    let linked = *data.value("linked", true);
    LinkedFields::new("Size", data.bind("size", Mixed::each([Some(100.0), Some(50.0)])), Bind::given(linked))
        .captions(["W", "H"])
        .range(1.0..=1000.0)
        .size(size)
        .enabled(!disabled)
        .show(ui)
        .into()
}

#[story(LinkedFields<'static, 2>, covers = [], drive = Drive::Never)]
fn linked_fields_equal_columns(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let linked = *data.value("linked", true);
    LinkedFields::new("Margins", data.bind("margins", Mixed::each([Some(12.0); 2])), Bind::given(linked))
        .captions(["Inside", "Outside"])
        .mode(LinkMode::Equal)
        .layout(LinkedLayout::Columns)
        .show(ui)
        .into()
}

#[story(LinkedFields<'static, 2>, covers = [], drive = Drive::Never)]
fn linked_fields_percent(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let linked = *data.value("linked", true);
    LinkedFields::new("Scale", data.bind("scale", Mixed::each([Some(100.0); 2])), Bind::given(linked))
        .captions(["W", "H"])
        .range(1.0..=1000.0)
        .unit_kind(UnitKind::Percent)
        .show(ui)
        .into()
}

#[story(LinkedFields<'static, 2>, covers = [], drive = Drive::Type("150"))]
fn linked_fields_with_scales(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (state, at) = data.value_at("dimensions with scales", (Mixed::each([Some(100.0), Some(200.0)]), false));
    LinkedFields::new("Size", at.bind(&mut state.0), at.bind(&mut state.1))
        .captions(["Height", "Width"])
        .layout(LinkedLayout::Column)
        .range(0.01..=1000.0)
        .scales([100.0, 200.0], ["Scale Height".into(), "Scale Width".into()])
        .show(ui)
        .into()
}

/// The `Sliders` layout over a short track, typing reaching a wider range, at two decimals: Tiling's equal link
/// shows the pair as one track while on and a track per field while off, the link at the end of the last line; Offset,
/// shown without its link, keeps the link's room, so its tracks end where Tiling's do.
#[story(LinkedFields<'static, 2>, covers = [], drive = Drive::Never)]
fn linked_fields_sliders(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (tiling, at) = data.value_at("tiling", (Mixed::each([Some(1.0); 2]), true));
    let shown = LinkedFields::new("Tiling", at.bind(&mut tiling.0), at.bind(&mut tiling.1))
        .mode(LinkMode::Equal)
        .layout(LinkedLayout::Sliders)
        .track(0.01..=5.0)
        .range(0.01..=100.0)
        .decimals(2)
        .sizing(Sizing::FillWidth)
        .show(ui);
    LinkedFields::new("Offset", data.bind("offset", Mixed::each([Some(0.0); 2])), Bind::given(false))
        .mode(LinkMode::Equal)
        .layout(LinkedLayout::Sliders)
        .linkable(false)
        .track(-1.0..=1.0)
        .range(-10.0..=10.0)
        .decimals(2)
        .sizing(Sizing::FillWidth)
        .show(ui);
    shown.into()
}

#[story(LinkedFields<'static, 2>, covers = [], drive = Drive::Never)]
fn linked_fields_link_caption(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let linked = *data.value("linked", true);
    LinkedFields::new("Margins", data.bind("link caption", Mixed::each([Some(12.0); 2])), Bind::given(linked))
        .captions(["Inside", "Outside"])
        .caption_with(1, SideLabel::new().link())
        .layout(LinkedLayout::Column)
        .show(ui)
        .into()
}

#[story(LinkedFields<'static, 2>, covers = [Mixed], drive = Drive::Never)]
fn linked_fields_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    LinkedFields::new("Size", data.bind_mixed("mixed", Mixed::<[Mixed<Option<f64>>; 2]>::Mixed), Bind::given(false)).show(ui).into()
}

#[story(LinkedFields<'static, 2>, covers = [], drive = Drive::Never)]
fn linked_fields_mixed_height(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let size = [Mixed::Same(Some(100.0)), Mixed::Mixed];
    LinkedFields::new("Size", data.bind("mixed height", size), Bind::given(false)).captions(["W", "H"]).show(ui).into()
}

#[story(LinkedFields<'static, 2>, covers = [Invalid], drive = Drive::Never)]
fn linked_fields_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let too_wide = |size: &[Mixed<Option<f64>>; 2]| match size[0] {
        Mixed::Same(Some(width)) if width > 500.0 => Validity::Refuse(Message::new("Too wide")),
        _ => Validity::Ok,
    };
    LinkedFields::new("Size", data.bind("wide", Mixed::each([Some(900.0), Some(50.0)])).check(too_wide), Bind::given(false)).show(ui).into()
}
