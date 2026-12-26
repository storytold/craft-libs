//! Stories of `IconPicker`.

use super::{IconPicker, IconPickerGroup, IconPickerGroups, IconPickerItem, IconPickerSearch};
use crate::buttons::Button;
use crate::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use crate::display::Text;
use crate::layout_components::{Row, Stack};
use crate::popover::Popover;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use crate::tile_grid::{GlyphLayout, PictureEdge};
use craft_behavior::IconId;
use craft_theme::variant::Tone;
use egui::Ui;

fn groups() -> Vec<IconPickerGroup<u8>> {
    vec![
        IconPickerGroup::new(
            "Selection",
            vec![
                IconPickerItem::new(1, "Move").icon(IconId::new("move")),
                IconPickerItem::new(2, "Marquee").icon(IconId::new("marquee_rect")).keywords(vec!["select".to_owned()]),
            ],
        ),
        IconPickerGroup::new(
            "Drawing",
            vec![
                IconPickerItem::new(3, "Brush").icon(IconId::new("brush")),
                IconPickerItem::new(4, "Eraser").icon(IconId::new("eraser")),
                IconPickerItem::new(5, "Pen").icon(IconId::new("pencil")),
            ],
        ),
    ]
}

/// The picker as an app hosts it: a button opens it in a popover, and a pick closes it.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_in_a_popover(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let groups = groups();
    let opener = Button::new("Choose an icon").show(ui);
    let (open, open_at) = data.value_at("open", false);
    let mut picked = None;
    let shown = Popover::new("Icons", open_at.bind(open)).opened_by(&opener).show(ui, |ui, _| {
        picked = IconPicker::new("Tool", Bind::bound(&mut None), &groups).show(ui).picked;
    });
    if picked.is_some() {
        *data.value("open", false) = false;
    }
    let chosen = data.note("chosen", None::<u8>);
    if picked.is_some() {
        *chosen = picked;
    }
    let name = chosen.and_then(|key| groups.iter().flat_map(|group| &group.items).find(|item| item.key == key).map(|item| item.label.clone()));
    let readout = name.map_or_else(|| "Nothing chosen".to_owned(), |name| format!("Chosen: {name}"));
    StoryOutput::from(shown.output).readout(readout)
}

/// A popover's picker whose search keeps its query on Escape, so one Escape closes the popover whatever is typed.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_keeps_query(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let groups = groups();
    let opener = Button::new("Choose an icon").show(ui);
    let (open, open_at) = data.value_at("open", false);
    let shown = Popover::new("Icons", open_at.bind(open)).opened_by(&opener).show(ui, |ui, _| {
        IconPicker::new("Tool", Bind::bound(&mut None), &groups).search(IconPickerSearch::KeepsQuery).show(ui);
    });
    shown.output.into()
}

/// A long library in a popover with its rows capped: the grid scrolls its own rows under the search field.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_capped_rows(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shapes = ["move", "marquee_rect", "brush", "eraser", "pencil"];
    let groups: Vec<IconPickerGroup<u8>> = ["Selection", "Drawing", "Retouch", "Type"]
        .iter()
        .enumerate()
        .map(|(group, name)| {
            let items = (0..24u8).map(|at| {
                let key = group as u8 * 24 + at;
                IconPickerItem::new(key, format!("{name} {}", at + 1)).icon(IconId::new(shapes[usize::from(at) % shapes.len()]))
            });
            IconPickerGroup::new(*name, items.collect())
        })
        .collect();
    let opener = Button::new("Choose an icon").show(ui);
    let (open, open_at) = data.value_at("open", false);
    let shown = Popover::new("Icons", open_at.bind(open)).opened_by(&opener).show(ui, |ui, _| {
        IconPicker::new("Library", Bind::bound(&mut None), &groups).max_rows(6).show(ui);
    });
    shown.output.into()
}

#[story(IconPicker<'static, u8>, covers = [Default], drive = Drive::Never)]
fn icon_picker(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    IconPicker::new("Tool", data.bind("tool", Some(3u8)), &groups()).show(ui).into()
}

/// The groups as a filter row: All first, then each group.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_filter(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    IconPicker::new("Tool", data.bind("tool", Some(3u8)), &groups()).group_display(IconPickerGroups::Filter).show(ui).into()
}

/// Headings over the groups until a search is typed; the matches of "er" (Marquee, Eraser) then show as one list.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Type("er"))]
fn icon_picker_flat_while_searching(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    IconPicker::new("Tool", data.bind("tool", Some(3u8)), &groups()).group_display(IconPickerGroups::FlatWhileSearching).show(ui).into()
}

/// Glyph faces use the cell's name for its tooltip and its selected state for its ink.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_glyphs(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let groups = vec![IconPickerGroup::new(
        "Symbols",
        vec![
            IconPickerItem::new(1, "Circle").glyph("●").icon(IconId::new("brush")),
            IconPickerItem::new(2, "Square").glyph("■"),
            IconPickerItem::new(3, "Triangle").glyph("▲"),
        ],
    )];
    opened_picker(ui, data, &groups, IconPickerSearch::Field)
}

/// Wide text faces, including the selected and unavailable picker states.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_wide_glyphs(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let groups = vec![IconPickerGroup::new(
        "Sequences",
        vec![
            IconPickerItem::new(1, "Decimal sequence").glyph("1. 2. 3.").glyph_layout(GlyphLayout::Wide),
            IconPickerItem::new(2, "Letter sequence").glyph("a. b. c.").glyph_layout(GlyphLayout::Wide),
            IconPickerItem::new(3, "Numeral sequence").glyph("i. ii. iii.").glyph_layout(GlyphLayout::Wide),
        ],
    )];
    opened_picker(ui, data, &groups, IconPickerSearch::None)
}

/// Wide tiles with lamps and vendor keywords: each plugin's name is its wide face, after a lamp in the tone of its
/// kind, and the search also finds it by its vendor ("harbour" leaves the effects).
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_wide_lamps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let item = |key: u8, name: &str, vendor: &str, lamp: Tone| {
        IconPickerItem::new(key, name).glyph(name).glyph_layout(GlyphLayout::Wide).lamp(lamp).keywords(vec![vendor.to_owned()])
    };
    let groups = vec![
        IconPickerGroup::new(
            "Instruments",
            vec![item(1, "Sampler", "Northfield Audio", Tone::Good), item(2, "Wavetable", "Northfield Audio", Tone::Good)],
        ),
        IconPickerGroup::new("Effects", vec![item(3, "Delay", "Harbour Labs", Tone::Accent), item(4, "Reverb", "Harbour Labs", Tone::Accent)]),
    ];
    IconPicker::new("Plugins", data.bind("plugin", None), &groups).automation_key("picker").show(ui).into()
}

/// Search bound to the host: the host's string starts the filter at "br", and what is typed writes back to it, shown
/// beside the picker.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_bound_search(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let groups = groups();
    let shown = Row::new().show(ui, |ui, _| {
        IconPicker::new("Tool", Bind::given(None), &groups).query(data.bind("query", "br".to_owned())).show(ui);
        let query = data.value("query", "br".to_owned()).clone();
        Text::new(format!("Host's search: {query}")).show(ui);
    });
    shown.output.into()
}

/// Bullet styles as a grid of cells without a search field, the chosen one under the selection fill
/// (`PictureEdge::Fill`) instead of a ring.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_filled_choice(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let groups = vec![IconPickerGroup::new(
        "",
        ["•", "○", "■", "□", "◆", "★"].iter().zip(1u8..).map(|(glyph, key)| IconPickerItem::new(key, *glyph).glyph(*glyph)).collect(),
    )];
    IconPicker::new("Bullets", data.bind("bullet", Some(1u8)), &groups)
        .search(IconPickerSearch::None)
        .columns(3)
        .picture_edge(PictureEdge::Fill)
        .show(ui)
        .into()
}

/// A picker whose host supplies the context without a search field.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_without_search(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    opened_picker(ui, data, &groups(), IconPickerSearch::None)
}

fn opened_picker(ui: &mut Ui, data: &mut StoryData, groups: &[IconPickerGroup<u8>], search: IconPickerSearch) -> StoryOutput {
    let opener = Button::new("Choose an icon").show(ui);
    let mut selected = *data.value("selected", Some(1u8));
    let (open, open_at) = data.value_at("open", false);
    let mut picked = None;
    let shown = Popover::new("Icons", open_at.bind(open)).opened_by(&opener).show(ui, |ui, _| {
        picked = IconPicker::new("Symbol", Bind::bound(&mut selected), groups).search(search).show(ui).picked;
        Stack::new().enabled(false).show(ui, |ui, _| {
            IconPicker::new("Unavailable symbols", Bind::given(selected), groups).search(search).show(ui);
        });
    });
    *data.value("selected", Some(1u8)) = selected;
    if picked.is_some() {
        *data.value("open", false) = false;
    }
    shown.output.into()
}

/// The filter row with a search that matches nothing, and the app's own empty text.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Type("zzz"))]
fn icon_picker_filter_no_match(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    IconPicker::new("Tool", data.bind("none", None), &groups())
        .group_display(IconPickerGroups::Filter)
        .empty("No icons in this category")
        .show(ui)
        .into()
}

#[story(IconPicker<'static, u8>, covers = [Empty], drive = Drive::Type("zzz"))]
fn icon_picker_no_match(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    IconPicker::new("Tool", data.bind("none", None), &groups()).show(ui).into()
}

/// Large previews in a filter row, four cells to a row: the picker is as wide as its cells and keeps its height when
/// a category holds fewer icons.
#[story(IconPicker<'static, u8>, covers = [], drive = Drive::Never)]
fn icon_picker_large_previews(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    IconPicker::new("Tool", data.bind("tool", Some(3u8)), &groups())
        .group_display(IconPickerGroups::Filter)
        .large_previews()
        .columns(4)
        .show(ui)
        .into()
}
