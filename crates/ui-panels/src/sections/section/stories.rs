//! Stories of `Section`.

use super::Section;
use crate::contract::{Props as _, Role, SectionRhythm, Show as _, ShowContainer as _, Validity};
use crate::display::Text;
use crate::layout_components::Stack;
use crate::runtime::env::{Message, with_env};
use crate::sections::sample::body;
use crate::sections::{GateLook, HeaderAction, HeaderStrength, QuietTitleRow};
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use craft_behavior::Mixed;
use egui::Ui;

/// The section's value is its gate: the drive flips the first gate's switch. The open state is the container's own
/// binding, not the value, so folding is no drive.
fn toggle_switch(fixture: &mut Fixture) {
    if let Some(switch) = fixture.by_role(Role::SWITCH).into_iter().next() {
        fixture.click(&switch);
    }
}

#[story(Section<'static>, covers = [Default], drive = Drive::Never)]
fn section(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Section::new("Layers").open(data.bind("open", true)).show(ui, |ui, _| body(ui));
    shown.output.into()
}

#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_closed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Section::new("Layers").open(data.bind("open", false)).show(ui, |ui, _| body(ui));
    shown.output.into()
}

#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_fixed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Section::fixed("Layers").show(ui, |ui, _| body(ui));
    shown.output.into()
}

#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_caption(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Section::fixed("Preset details").strength(HeaderStrength::Caption).show(ui, |ui, _| body(ui));
    shown.output.into()
}

#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_subheading(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Section::fixed("Shape modes").strength(HeaderStrength::Subheading).show(ui, |ui, _| body(ui));
    shown.output.into()
}

/// A section on a filled band: its title in capitals on the band, its disclosure at the band's start.
#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_band(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Section::new("Parameters").strength(HeaderStrength::Band).open(data.bind("open", true)).show(ui, |ui, _| body(ui));
    shown.output.into()
}

/// A property sheet: its page heading in capitals, and a section on a band across the panel with its chevron at the end.
#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_sheet(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Section::fixed("Brush").strength(HeaderStrength::Capitals).show(ui, |ui, _| {
        Section::new("Size").strength(HeaderStrength::Sheet).open(data.bind("open", true)).show(ui, |ui, _| body(ui));
    });
    shown.output.into()
}

/// A settings popup's page: a ruled heading in capitals over a plain group that folds by a chevron.
#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_settings_page(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let look = |overrides: &mut crate::runtime::env::Overrides| {
        overrides.values.set(crate::controls::disclosure::DisclosureLook::Chevron);
    };
    let shown = Section::fixed("Display").strength(HeaderStrength::CapitalsRow).ruled_header().show(ui, |ui, _| {
        with_env(ui, look, |ui| {
            Section::new("Post effects").strength(HeaderStrength::Plain).open(data.bind("open", true)).show(ui, |ui, _| body(ui));
        });
    });
    shown.output.into()
}

/// Sub-sections one level under their section: Pattern and Size sit under Parameters, their rules, titles and bodies
/// a child inset in from its own.
#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_nested(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Section::new("Parameters").show(ui, |ui, _| {
        body(ui);
        Section::new("Pattern").id_salt("pattern").level(1).open(data.bind("pattern", true)).show(ui, |ui, _| body(ui));
        Section::new("Size").id_salt("size").level(1).open(data.bind("size", false)).show(ui, |ui, _| body(ui));
    });
    shown.output.into()
}

/// A sub-heading of an app that sets `QuietTitleRow::Text` at its root: a text row high over its controls, not a
/// control high.
#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_subheading_text_row(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(QuietTitleRow::Text);
        },
        |ui| Section::fixed("Shape modes").strength(HeaderStrength::Subheading).show(ui, |ui, _| body(ui)).output.into(),
    )
}

#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_with_menu_and_reorder(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Section::new("Layers").open(data.bind("open", true)).actions([HeaderAction::Menu]).reorder(true).show(ui, |ui, _| body(ui));
    shown.output.into()
}

#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_with_controls(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Section::new("Recent")
        .open(data.bind("open", true))
        .controls(|ui, _| {
            Text::new("12 items").show(ui);
        })
        .show(ui, |ui, _| body(ui));
    shown.output.into()
}

/// A section gated by the end switch of its header, once on and once off: the switch alone flips the gate, a title
/// click folds, and the body is disabled while the gate is off.
#[story(Section<'static>, covers = [], drive = Drive::Custom(toggle_switch))]
fn section_gated_with_a_switch(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let on = Section::new("Symmetry").id_salt("on").gate(data.bind("on", true)).gate_look(GateLook::Switch).show(ui, |ui, _| body(ui));
    Section::new("Mirror").id_salt("off").gate(data.bind("off", false)).gate_look(GateLook::Switch).show(ui, |ui, _| body(ui));
    on.output.into()
}

/// A gate over a selection that differs: the switch shows mixed and the body stays enabled.
#[story(Section<'static>, covers = [Mixed], drive = Drive::Never)]
fn section_gate_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Section::new("Symmetry").gate(data.bind_mixed("mixed", Mixed::Mixed)).gate_look(GateLook::Switch).show(ui, |ui, _| body(ui));
    shown.output.into()
}

/// A gate whose on state the binding refuses.
#[story(Section<'static>, covers = [Invalid], drive = Drive::Never)]
fn section_gate_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_on = |on: &bool| if *on { Validity::Refuse(Message::new("Not available")) } else { Validity::Ok };
    let shown = Section::new("Symmetry").gate(data.bind("gate", true).check(refuse_on)).gate_look(GateLook::Switch).show(ui, |ui, _| body(ui));
    shown.output.into()
}

/// A row and two sections under each `SectionRhythm`: `Tight` (the default) gives each rule the stack's gap and its
/// header follows at once; `Spaced` stands each rule `space.gap.section` off what precedes it and its header
/// `space.gap.row` below it.
#[story(Section<'static>, covers = [], drive = Drive::Never)]
fn section_rhythm(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut column = |ui: &mut Ui, key: &'static str| {
        Stack::new().id_salt(key).show(ui, |ui, _| {
            Text::new("Fill").show(ui);
            Section::new("Stroke").open(data.bind(key, true)).show(ui, |ui, _| body(ui));
            Section::fixed("Effects").show(ui, |ui, _| body(ui));
        });
    };
    column(ui, "tight");
    with_env(
        ui,
        |overrides| {
            overrides.values.set(SectionRhythm::Spaced);
        },
        |ui| column(ui, "spaced"),
    );
    StoryOutput::default()
}
