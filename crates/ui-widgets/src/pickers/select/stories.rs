//! Stories of `Select`.

use super::{Select, SelectLook};
use crate::contract::LabelScheme;
use crate::contract::{Bind, Entry, Live, Props, Role, Show as _, ShowContainer as _, Sizing, Validity};
use crate::form::{Field, FieldGroup};
use crate::primitives::IconSpec;
use crate::runtime::env::Message;
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use craft_behavior::{IconId, Mixed};
use craft_theme::ControlSize;
use egui::Ui;

fn modes() -> [Entry<u8>; 3] {
    [Entry::new(0, "Normal"), Entry::new(1, "Multiply"), Entry::new(2, "Screen")]
}

const UNITS: [&str; 4] = ["Pixels", "Inches", "Centimetres", "Points"];

fn units() -> Vec<Entry<u8>> {
    UNITS.iter().enumerate().map(|(at, name)| Entry::new(at as u8, *name)).collect()
}

fn resampling() -> Vec<Entry<u8>> {
    vec![
        Entry::new(0, "Automatic"),
        Entry::separator(),
        Entry::new(1, "Bicubic"),
        Entry::new(2, "Bilinear"),
        Entry::new(3, "Nearest neighbour"),
        Entry::new(4, "Preserve details (AI)").enabled(false),
    ]
}

fn tools() -> Vec<Entry<u8>> {
    ["brush", "eraser", "eyedropper"]
        .into_iter()
        .zip(["Brush", "Eraser", "Eyedropper"])
        .enumerate()
        .map(|(at, (icon, name))| Entry::new(at as u8, name).icon(IconSpec::svg(IconId::new(icon))))
        .collect()
}

/// `select` sized to its widest entry when `fit` is on.
fn fitted<S: Props>(select: S, fit: bool) -> S {
    if fit { select.sizing(Sizing::Content) } else { select }
}

/// A row of the states story, in the group's inspector rows.
fn row(label: &'static str) -> Field<'static> {
    Field::new(label).id_salt(label)
}

#[story(Select<'static, u8>, covers = [Default], drive = Drive::Pick { row: 1 })]
fn select(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let size = *data.choice("size", ControlSize::Md, &[("Sm", ControlSize::Sm), ("Md", ControlSize::Md)]);
    let disabled = *data.value("disabled", false);
    let fit = *data.value("fit", false);
    let units = units();
    let (unit, unit_at) = data.choice_at("unit", 0u8, &[("Pixels", 0), ("Inches", 1), ("Centimetres", 2), ("Points", 3)]);
    let out = FieldGroup::new("Select states").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        let first =
            row("Units").show(ui, |ui, _| fitted(Select::new("Units", unit_at.bind(unit), &units).size(size).enabled(!disabled), fit).show(ui));
        row("Resampling").show(ui, |ui, _| {
            fitted(Select::new("Resampling", Bind::bound(&mut 1u8), &resampling()).size(size).enabled(!disabled), fit).show(ui);
        });
        row("Tool").show(ui, |ui, _| {
            fitted(Select::new("Tool", Bind::bound(&mut 0u8), &tools()).size(size).enabled(!disabled), fit).show(ui);
        });
        let profiles = [Entry::new(0u8, "sRGB"), Entry::new(1, "Display P3"), Entry::new(2, "Adobe RGB")];
        let mut none = u8::MAX;
        row("No choice").show(ui, |ui, _| {
            fitted(Select::new("Profile", Bind::bound(&mut none), &profiles).placeholder("Choose a profile").size(size).enabled(!disabled), fit)
                .show(ui);
        });
        row("Disabled").show(ui, |ui, _| {
            fitted(Select::new("Locked units", Bind::bound(&mut 2u8), &units).size(size).enabled(false), fit).show(ui);
        });
        first.inner
    });
    out.inner.flatten().map(StoryOutput::from).unwrap_or_default()
}

/// The first entry held: a step back offers nothing, so an arrow that steps forward must be the Increment it is.
#[story(Select<'static, u8>, covers = [], drive = Drive::Never)]
fn select_first(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    Select::new("Blend mode", data.bind("first", 0u8), &entries).show(ui).into()
}

/// A grouped list in an app whose group titles are italic captions (`PickListHeading::ItalicCaption`, TextureCraft's):
/// open, each group's title reads as a muted italic aside over its options.
#[story(Select<'static, u8>, covers = [], drive = Drive::Never, title = "Italic caption group titles")]
fn select_italic_caption_headings(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [Entry::heading("Lighting"), Entry::new(1u8, "Material"), Entry::heading("Single channel"), Entry::new(2u8, "Base color")];
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::super::PickListHeading::ItalicCaption);
        },
        |ui| Select::new("View mode", data.bind("value", 1u8), &entries).show(ui).into(),
    )
}

/// A list of standard values shown whole (`lists_every_option`, FilmCraft's frame rates): open, it runs past the
/// dropdown's share of the window down to the screen's edge.
#[story(Select<'static, u8>, covers = [], drive = Drive::Never, title = "Every option listed")]
fn select_lists_every_option(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries: Vec<Entry<u8>> = RATES.iter().enumerate().map(|(at, rate)| Entry::new(at as u8, *rate)).collect();
    Select::new("Frame rate", data.bind("rate", 6u8), &entries).lists_every_option().show(ui).into()
}

const RATES: [&str; 13] = ["10", "12", "12.5", "15", "23.976", "24", "25", "29.97", "30", "50", "59.94", "60", "120"];

/// A filled select (`SelectLook::Filled`, VectorCraft's status bar): `surface.control` with no edge until it has focus.
#[story(Select<'static, u8>, covers = [], drive = Drive::Never)]
fn select_filled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    Select::new("Blend mode", data.bind("filled", 0u8), &entries).look(SelectLook::Filled).show(ui).into()
}

/// A fitted select (`SelectLook::Fitted`, an effect property's blend mode): the field's box, as wide as the entry it
/// shows; the drive picks a longer entry, so the box widens with it.
#[story(Select<'static, u8>, covers = [], drive = Drive::Pick { row: 1 })]
fn select_fitted(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    Select::new("Blend mode", data.bind("fitted", 0u8), &entries).look(SelectLook::Fitted).sizing(Sizing::Content).show(ui).into()
}

#[story(Select<'static, u8>, covers = [Mixed], drive = Drive::Never)]
fn select_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    Select::new("Blend mode", data.bind_mixed("mixed", Mixed::<u8>::Mixed), &entries).show(ui).into()
}

#[story(Select<'static, u8>, covers = [Invalid], drive = Drive::Never)]
fn select_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    let bind = data
        .bind("invalid", 2u8)
        .check(|mode| if *mode == 2 { Validity::Refuse(Message::new("Screen is not available here")) } else { Validity::Ok });
    Select::new("Blend mode", bind, &entries).show(ui).into()
}

/// A select whose value is written live (`Live::Recording`, a mixer's automation mode while its lane records): the
/// failure-colour edge, and its node's state says "Recording".
#[story(Select<'static, u8>, covers = [], drive = Drive::Never, group = "Looks", title = "Recording")]
fn select_recording(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [Entry::new(0u8, "Read"), Entry::new(1, "Latch"), Entry::new(2, "Touch"), Entry::new(3, "Write")];
    let live = if *data.value("recording", true) { Live::Recording } else { Live::Idle };
    Select::new("Automation mode", data.bind("recording mode", 2u8), &entries).live(live).show(ui).into()
}

/// The select of an app that sets `ChosenOption::Accent` at its root: its open list marks the chosen entry with the
/// accent fill, apart from a list's selected rows.
#[story(Select<'static, u8>, covers = [], drive = Drive::Custom(open_listbox), group = "Looks", title = "Accent chosen option")]
fn select_chosen_accent(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    let mut output = StoryOutput::default();
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(crate::list::ChosenOption::Accent);
        },
        |ui| {
            output = Select::new("Blend mode", data.bind("chosen", 1u8), &entries).show(ui).into();
        },
    );
    output
}

/// The open list of an app that sets `ChosenOption::Tint` at its root, its options a menu row high (TextureCraft's view
/// mode): a quiet accent tint and the check mark the chosen entry.
#[story(Select<'static, u8>, covers = [], drive = Drive::Custom(open_listbox), group = "Looks", title = "Tinted option, menu rows")]
fn select_chosen_tint(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(crate::list::ChosenOption::Tint);
        },
        |ui| Select::new("Blend mode", data.bind("chosen", 1u8), &entries).look(SelectLook::Button).menu_rows().show(ui).into(),
    )
}

/// A field and its open list as one box (TextureCraft's Export window).
#[story(Select<'static, u8>, covers = [], drive = Drive::Custom(open_listbox), group = "Looks", title = "Joined list")]
fn select_joined(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(crate::style::PopupLook::Joined);
            overrides.values.set(crate::list::ChosenOption::Sunken);
        },
        |ui| Select::new("Blend mode", data.bind("chosen", 1u8), &entries).show(ui).into(),
    )
}

/// The value of a list row as plain muted text with its arrow (TextureCraft's texture set size).
#[story(Select<'static, u8>, covers = [], drive = Drive::Never, group = "Looks", title = "Plain text")]
fn select_plain_text(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    Select::new("Blend mode", data.bind("chosen", 1u8), &entries).look(SelectLook::PlainText).show(ui).into()
}

fn open_listbox(fixture: &mut Fixture) {
    if let Some(field) = fixture.by_role(Role::COMBO_BOX).first().copied() {
        fixture.click(&field);
    }
}

fn workspaces() -> [Entry<u8>; 3] {
    [Entry::new(0, "Essentials"), Entry::new(1, "Painting"), Entry::new(2, "Print production")]
}

/// The quiet look: the panel surface with no edge until it has focus, as wide as the entry it shows.
#[story(Select<'static, u8>, covers = [], drive = Drive::Never)]
fn select_quiet(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = workspaces();
    Select::new("Workspace", data.bind("quiet", 0u8), &entries).size(ControlSize::Sm).look(SelectLook::Quiet).show(ui).into()
}

/// The caption look: the quiet box and width, with the face's text in the caption type role.
#[story(Select<'static, u8>, covers = [], drive = Drive::Never)]
fn select_caption(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = workspaces();
    Select::new("Workspace", data.bind("caption", 0u8), &entries).size(ControlSize::Sm).look(SelectLook::Caption).show(ui).into()
}

/// The mark look: the caption text with a workspaces glyph after it in place of the chevron, on no box.
#[story(Select<'static, u8>, covers = [], drive = Drive::Never)]
fn select_mark(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = workspaces();
    Select::new("Workspace", data.bind("mark", 0u8), &entries)
        .size(ControlSize::Sm)
        .look(SelectLook::Mark)
        .mark(IconSpec::svg(IconId::new("workspaces")))
        .show(ui)
        .into()
}

#[story(Select<'static, u8>, covers = [Open], drive = Drive::Custom(open_listbox))]
fn select_open(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    Select::new("Blend mode", data.bind("open", 1u8), &entries).show(ui).into()
}

#[story(Select<'static, u8>, covers = [Open], drive = Drive::Custom(open_listbox))]
fn select_searchable_open(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = resampling();
    Select::new("Resampling", data.bind("searchable_open", 2u8), &entries).searchable().show(ui).into()
}

/// Entries that say what they do: an enabled entry's description is its row's tooltip and accessible description,
/// and a disabled entry shows its reason in its place.
#[story(Select<'static, u8>, covers = [], drive = Drive::Custom(open_listbox))]
fn select_described_options(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [
        Entry::new(0u8, "Fast").description("Recognises printed text quickly; handwriting is skipped"),
        Entry::new(1, "Accurate").description("Reads each page twice and keeps the likelier text"),
        Entry::new(2, "Handwriting").description("Reads handwritten notes as well as print").disabled_reason("No handwriting model is installed"),
        Entry::new(3, "Plain"),
    ];
    Select::new("Engine", Bind::bound(data.value("engine", 0u8)), &entries).show(ui).into()
}

#[story(Select<'static, u8>, covers = [], disabled_text = "Pick a layer first")]
fn select_with_reason(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes();
    let tooltip = data.tooltip("Blend mode of the layer");
    Select::new("Blend mode", data.bind("mode", 0u8), &entries).tooltip(tooltip).show(ui).into()
}
