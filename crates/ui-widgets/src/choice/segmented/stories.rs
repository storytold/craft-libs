//! Stories of `Segmented`.

use super::{Segmented, SegmentedLayout, SegmentedLook};
use crate::buttons::ActiveLook;
use crate::contract::{Entry, Props as _, Show as _, ShowContainer as _, Sizing, Validity};
use crate::runtime::env::{Message, with_env};
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use craft_behavior::{IconId, Mixed};
use craft_theme::ControlSize;
use egui::{Key, Modifiers, Ui};

/// The combine modes of the text stories, of which a story shows the first three or all five.
const MODES: [&str; 5] = ["New", "Add", "Subtract", "Intersect", "Exclude"];

/// The tools of the icon stories: icon and name.
const TOOLS: [(&str, &str); 5] = [("move", "Move"), ("hand", "Hand"), ("brush", "Brush"), ("eraser", "Eraser"), ("eyedropper", "Eyedropper")];

fn sizes() -> [Entry<u8>; 3] {
    [Entry::new(1, "Small"), Entry::new(2, "Medium"), Entry::new(3, "Large")]
}

fn modes(count: u8) -> Vec<Entry<u8>> {
    (0..count).zip(MODES).map(|(at, mode)| Entry::new(at, mode)).collect()
}

fn tools(count: u8) -> Vec<Entry<u8>> {
    (0..count).zip(TOOLS).map(|(at, (icon, name))| Entry::new(at, name).icon(IconId::new(icon))).collect()
}

/// The text row of the first `count` modes at `size`, starting on mode `first`, over its "Selected" readout.
fn text_row(ui: &mut Ui, data: &mut StoryData, count: u8, first: u8, size: ControlSize) -> StoryOutput {
    let entries = modes(count);
    let (picked, picked_at) = data.value_at("mode", first);
    let shown: StoryOutput = Segmented::new(format!("Combine ({count})"), picked_at.bind(&mut *picked), &entries).size(size).show(ui).into();
    shown.readout(format!("Selected: {}", MODES[usize::from(*picked)]))
}

/// The icon row of the first `count` tools, starting on tool `first`, over its "Selected" readout.
fn icon_row(ui: &mut Ui, data: &mut StoryData, count: u8, first: u8) -> StoryOutput {
    let entries = tools(count);
    let (picked, picked_at) = data.value_at("tool", first);
    let shown: StoryOutput = Segmented::new(format!("Tool ({count})"), picked_at.bind(&mut *picked), &entries).show(ui).into();
    shown.readout(format!("Selected: {}", TOOLS[usize::from(*picked)].1))
}

fn pick_add(fixture: &mut Fixture) {
    if let Some(add) = fixture.by_label("Add") {
        fixture.click(&add);
    }
}

#[story(Segmented<'static, u8>, covers = [Default], drive = Drive::Custom(pick_add), group = "Text", title = "Three segments")]
fn segmented(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    text_row(ui, data, 3, 0, ControlSize::Md)
}

#[story(Segmented<'static, u8>, covers = [], drive = Drive::Custom(pick_add), group = "Text", title = "Five segments")]
fn segmented_five(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    text_row(ui, data, 5, 2, ControlSize::Md)
}

/// Five choices as buttons (`SegmentedLook::Buttons`) sharing the row's width: each wears the button face, the picked
/// one the toggle button's on look. Below it, the same row disabled.
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Never, group = "Text", title = "Buttons")]
fn segmented_buttons(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes(5);
    let (picked, picked_at) = data.value_at("mode", 2u8);
    let shown: StoryOutput = Segmented::new("Combine (buttons)", picked_at.bind(&mut *picked), &entries)
        .look(SegmentedLook::Buttons)
        .sizing(Sizing::FillWidth)
        .show(ui)
        .into();
    let readout = format!("Selected: {}", MODES[usize::from(*picked)]);
    let _ = Segmented::new("Combine (buttons, disabled)", data.bind("disabled_mode", 2u8), &entries)
        .look(SegmentedLook::Buttons)
        .sizing(Sizing::FillWidth)
        .enabled(false)
        .show(ui);
    shown.readout(readout)
}

/// Five segments that wrap in a room narrower than one row, as a narrow properties panel shows its subject chips: the
/// later segments flow onto further lines, a gap apart.
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Custom(pick_add), group = "Text", title = "Wrap")]
fn segmented_wrap(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = modes(5);
    let (picked, picked_at) = data.value_at("mode", 0u8);
    // design: allow[contract/allocate, literal-size/vec2](the story gives the row a stage narrower than one row to show it wrap)
    let shown: StoryOutput = ui
        .allocate_ui(egui::vec2(180.0, 200.0), |ui| {
            Segmented::new("Combine (wrap)", picked_at.bind(&mut *picked), &entries).layout(SegmentedLayout::Wrap).show(ui)
        })
        .inner
        .into();
    shown.readout(format!("Selected: {}", MODES[usize::from(*picked)]))
}

#[story(Segmented<'static, u8>, covers = [], drive = Drive::Custom(pick_add), group = "Text", title = "Small")]
fn segmented_small(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    text_row(ui, data, 3, 0, ControlSize::Sm)
}

/// Five segments in a room narrower than their line, as a narrow pane gives them: the segments wrap to a second line
/// and every one stays whole.
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Custom(pick_add), group = "Text", title = "Narrow room")]
fn segmented_narrow(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ui.set_max_width(180.0);
    text_row(ui, data, 5, 2, ControlSize::Md)
}

#[story(Segmented<'static, u8>, covers = [Mixed], drive = Drive::Never)]
fn segmented_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Segmented::new("Size", data.bind_mixed("mixed", Mixed::Mixed), &sizes()).show(ui).into()
}

#[story(Segmented<'static, u8>, covers = [Invalid], drive = Drive::Never)]
fn segmented_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_large = |size: &u8| if *size == 3 { Validity::Refuse(Message::new("Too large")) } else { Validity::Ok };
    Segmented::new("Size", data.bind("large", 3u8).check(refuse_large), &sizes()).show(ui).into()
}

#[story(Segmented<'static, u8>, covers = [], disabled_text = "Pick a layer first")]
fn segmented_with_reason(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tooltip = data.tooltip("The size of the brush");
    Segmented::new("Size", data.bind("size", 1u8), &sizes()).tooltip(tooltip).show(ui).into()
}

#[story(Segmented<'static, u8>, covers = [], drive = Drive::Never, group = "Icons", title = "Three icons")]
fn segmented_icons(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    icon_row(ui, data, 3, 0)
}

#[story(Segmented<'static, u8>, covers = [], drive = Drive::Never, group = "Icons", title = "Five icons")]
fn segmented_icons_five(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    icon_row(ui, data, 5, 2)
}

/// An options form of an app that sets `ActiveLook::Solid` at its root (LoopCraft's dialogs): labels at the rows'
/// start in one column with no colon (`LabelScheme::Inspector`), each choice a row of equal button cells across the
/// field column with the picked one solid, and an on/off setting a field lamp (`SwitchLook::FieldLamp`).
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Never, group = "Text", title = "Solid look in a form")]
fn segmented_solid_form(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let formats = [Entry::new(0u8, "WAV"), Entry::new(1, "FLAC"), Entry::new(2, "MP3"), Entry::new(3, "OGG"), Entry::new(4, "MIDI")];
    let ranges = [Entry::new(0u8, "Full song"), Entry::new(1, "Pattern"), Entry::new(2, "Loop region")];
    let mut output = StoryOutput::default();
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ActiveLook::Solid);
        },
        |ui| {
            crate::form::FieldGroup::new("Export options").labels(crate::contract::LabelScheme::Inspector).show(ui, |ui, _| {
                crate::form::Field::new("Format").id_salt("format").show(ui, |ui, _| {
                    output = Segmented::new("Format", data.bind("format", 0u8), &formats)
                        .look(SegmentedLook::Buttons)
                        .sizing(Sizing::FillWidth)
                        .show(ui)
                        .into();
                });
                crate::form::Field::new("Range").id_salt("range").show(ui, |ui, _| {
                    Segmented::new("Range", data.bind("range", 0u8), &ranges).look(SegmentedLook::Buttons).sizing(Sizing::FillWidth).show(ui);
                });
                crate::form::Field::new("Master effects").id_salt("fx").show(ui, |ui, _| {
                    crate::choice::Switch::new(data.bind("fx", true)).look(crate::choice::SwitchLook::FieldLamp).label("Master effects").show(ui);
                });
            });
        },
    );
    output
}

/// The row of an app that sets `ActiveLook::Pressed` at its root: the picked segment takes the pressed
/// fill with the normal text colour, as an icon button that is on does, at rest, under the pointer and pressed.
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Custom(pick_add), group = "Text", title = "Pressed look")]
fn segmented_pressed_look(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ActiveLook::Pressed);
        },
        |ui| text_row(ui, data, 3, 0, ControlSize::Md),
    )
}

/// The sizes of the optional stories, each picking `Some` size; `None` picks none.
fn optional_sizes() -> [Entry<Option<u8>>; 3] {
    [Entry::new(Some(1), "Small"), Entry::new(Some(2), "Medium"), Entry::new(Some(3), "Large")]
}

/// Picks the picked "Medium" again, which clears the row.
fn pick_medium(fixture: &mut Fixture) {
    if let Some(medium) = fixture.by_label("Medium") {
        fixture.click(&medium);
    }
}

/// An optional row, as a filter strip is: picking the picked segment again picks none.
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Custom(pick_medium), group = "Optional", title = "Optional")]
fn segmented_optional(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = optional_sizes();
    let (picked, picked_at) = data.value_at("size", Some(2u8));
    let shown: StoryOutput = Segmented::optional("Size filter", picked_at.bind(&mut *picked), &entries).show(ui).into();
    let name = (*picked).and_then(|size| entries.iter().find(|entry| entry.value() == Some(&Some(size))));
    shown.readout(format!("Selected: {}", name.map_or("none", |entry| entry.label().as_str())))
}

/// A width the five modes do not fit on one line, so a folding row folds.
const FOLDED: f32 = 120.0;

/// Opens the first folded row's menu from the keyboard.
fn open_fold(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
}

/// Two folding rows in a room too narrow for their line, as a narrow shelf header shows them: each is one icon button
/// whose menu lists the entries. The first has a mode picked, so its button carries the marker dot; the second is
/// optional and picks none, so its menu ends with "Show all", and it lists a size not offered yet that only the menu
/// shows, as a shelf's type row lists a type to come.
#[story(Segmented<'static, u8>, covers = [Open], drive = Drive::Custom(open_fold), group = "Fold", title = "Folded")]
fn segmented_folded(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ui.set_max_width(FOLDED);
    let modes = modes(5);
    let mut sizes = optional_sizes().to_vec();
    sizes.push(Entry::new(Some(4), "Huge").menu_only(true).disabled_reason("Not offered yet"));
    crate::testing::memory::scoped(ui, |ui| {
        let shown: StoryOutput =
            Segmented::new("Combine (folded)", data.bind("mode", 2u8), &modes).layout(SegmentedLayout::fold(IconId::new("funnel"))).show(ui).into();
        let _ =
            Segmented::optional("Size (folded)", data.bind("size", None::<u8>), &sizes).layout(SegmentedLayout::fold(IconId::new("funnel"))).show(ui);
        shown
    })
}

/// Text segments that describe themselves, as a tool's mode strip does: each tooltip is the description, and the
/// disabled segment's is the reason it is disabled.
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Never, group = "Text", title = "With descriptions")]
fn segmented_with_descriptions(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [
        Entry::new(0u8, "Linear").description("Even steps between the stops"),
        Entry::new(1u8, "Smooth").description("Eased steps between the stops").disabled_reason("Needs three stops or more"),
    ];
    Segmented::new("Interpolation", data.bind("interpolation", 0u8), &entries).show(ui).into()
}

/// The row of an app whose icon toggles take the pressed fill and whose labelled toggles a solid accent tile
/// (`TextToggleLook`, FilmCraft's): a picked text segment is a labelled toggle and takes the tile.
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Custom(pick_add), group = "Text", title = "Labelled toggle look")]
fn segmented_labelled_toggle_look(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ActiveLook::Pressed);
            overrides.values.set(crate::buttons::TextToggleLook::new(ActiveLook::Solid).flat());
        },
        |ui| text_row(ui, data, 3, 0, ControlSize::Md),
    )
}

/// A strip sized to fill its width: one line, its two segments sharing the width in equal parts, a label too long for
/// its part cut (with the label as its tooltip), as a source and sequence switcher over a narrow column.
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Never, group = "Text", title = "Fill width")]
fn segmented_fill_width(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [Entry::new(0, "Source · Ocean_Sunset.mp4"), Entry::new(1, "Main Edit · Ocean_Sunset.mp4")];
    let (picked, picked_at) = data.value_at("mode", 0);
    ui.set_max_width(260.0);
    let shown: StoryOutput = Segmented::new("Source and sequence", picked_at.bind(&mut *picked), &entries).sizing(Sizing::FillWidth).show(ui).into();
    shown.readout(format!("Selected: {}", if *picked == 0 { "Source" } else { "Sequence" }))
}

/// A strip whose "Add" entry is marked as modified, as a view's tab strip marks a channel with changes: a dot in the
/// entry's ink follows its label, and its accessible name ends with ", modified".
#[story(Segmented<'static, u8>, covers = [], drive = Drive::Custom(pick_add), group = "Text", title = "Modified")]
fn segmented_modified(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries: Vec<Entry<u8>> = modes(3)
        .into_iter()
        .map(|entry| {
            let add = entry.value() == Some(&1);
            entry.marked(add)
        })
        .collect();
    let (picked, picked_at) = data.value_at("mode", 0u8);
    let shown: StoryOutput = Segmented::new("Combine (modified)", picked_at.bind(&mut *picked), &entries).show(ui).into();
    shown.readout(format!("Selected: {}", MODES[usize::from(*picked)]))
}
