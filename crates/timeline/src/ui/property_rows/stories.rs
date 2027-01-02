//! Stories of the property rows: a group with property rows and their lanes, a long list, long names, a disabled row, a
//! selected group and a row that holds an inline graph.

use craft_behavior::Selection;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::display::Text;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Drive, StoryData, StoryOutput, stage_width, story};
use craft_ui::text::NumberField;
use egui::Ui;

use super::{Cell, NavigatorState, PropertyRowInfo, PropertyRows, RowKey, RowKind, RowSizes, RowsCollection, show_rows};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::graph::{GraphCurve, GraphEditor, GraphKey, GraphLayout, GraphRange};
use crate::ui::keyframes::{KeyframeId, KeyframeInterpolation, KeyframeMark};

/// The sequence's end, in seconds.
const END_SECONDS: f64 = 12.0;
/// The playhead, in seconds.
const PLAYHEAD_SECONDS: f64 = 4.0;
/// The list column's width.
const LIST_WIDTH: f32 = 360.0;
/// How many rows the long list holds.
const MANY: u64 = 60;

fn secs(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

fn format() -> TimeFormat {
    TimeFormat::timecode(FrameRate::FPS_24)
}

/// The keys every property row of a story shows.
fn lane_keys() -> Vec<KeyframeMark> {
    let key = |id: u64, at: f64, interpolation| KeyframeMark::new(KeyframeId::new(id), secs(at), interpolation);
    vec![
        key(1, 1.0, KeyframeInterpolation::Linear),
        key(2, 3.0, KeyframeInterpolation::Hold),
        key(3, 6.0, KeyframeInterpolation::Bezier),
        key(4, 9.0, KeyframeInterpolation::Linear),
    ]
}

fn selected_keys() -> Selection<KeyframeId> {
    Selection::new(vec![KeyframeId::new(2)], Some(KeyframeId::new(2)), Some(KeyframeId::new(2)))
}

fn group(key: u64, label: &str) -> PropertyRowInfo<'static> {
    PropertyRowInfo::new(RowKey::new(key), RowKind::group(true, Some(true), None, true), label.to_owned())
}

fn property<'a>(key: u64, label: &str, keys: &'a [KeyframeMark]) -> PropertyRowInfo<'a> {
    let navigator = NavigatorState::new(true, true, false);
    PropertyRowInfo::new(RowKey::new(key), RowKind::property(Some(true), Some(false), Some(navigator), true), label.to_owned()).depth(1).keys(keys)
}

/// The rows of the default story: one group, three animated or still properties and a plain row.
fn default_rows(keys: &[KeyframeMark]) -> Vec<PropertyRowInfo<'_>> {
    let still = RowKind::property(Some(false), None, Some(NavigatorState::new(false, false, false)), true);
    vec![
        group(1, "Motion"),
        property(2, "Position", keys),
        PropertyRowInfo::new(RowKey::new(3), still, "Scale").depth(1),
        property(4, "Rotation", keys).separator_above(true),
        PropertyRowInfo::new(RowKey::new(5), RowKind::Plain, "Blend Mode").depth(1),
    ]
}

/// Fills a row's cells: a number in a value cell, a line of text in the rest.
fn fill(ui: &mut Ui, key: RowKey, cell: Cell, graph: Option<&(Vec<GraphCurve>, Selection<KeyframeId>)>) {
    match cell {
        Cell::Value => {
            NumberField::new("Value", Bind::given(Some(f64::from(u32::try_from(key.0 % 100).unwrap_or(0))))).show(ui);
        }
        Cell::Content => {
            Text::new("Normal").show(ui);
        }
        Cell::DetailList => {
            Text::new("Graph").show(ui);
        }
        Cell::DetailLane => {
            if let Some((curves, selection)) = graph {
                GraphEditor::new("Opacity graph", Bind::given(GraphRange::default()), curves, selection).layout(GraphLayout::Inline).show(ui);
            }
        }
        _ => {}
    }
}

/// The curve the inline graph shows.
fn curve() -> (Vec<GraphCurve>, Selection<KeyframeId>) {
    let keys = vec![
        GraphKey::new(KeyframeId::new(1), secs(1.0), 0.0, KeyframeInterpolation::Linear),
        GraphKey::new(KeyframeId::new(3), secs(6.0), 100.0, KeyframeInterpolation::Linear),
    ];
    let samples = (0..=100).map(|step| (secs(f64::from(step) * 0.1), f64::from(step))).collect();
    (vec![GraphCurve::new(1, "Opacity", samples, keys)], Selection::default())
}

/// Shows `rows` under a property rows of the stage's width.
fn shown(ui: &mut Ui, data: &mut StoryData, rows: &[PropertyRowInfo<'_>], graph: Option<&(Vec<GraphCurve>, Selection<KeyframeId>)>) -> StoryOutput {
    let start = (TimeView::fit(crate::time::TimeRange::new(Tick::ZERO, secs(END_SECONDS)), stage_width(ui) - LIST_WIDTH, 0.0), Tick::ZERO);
    let (state, at) = data.value_at("state", start);
    let (view, drag) = (&mut state.0, &mut state.1);
    let selection = selected_keys();
    let out = PropertyRows::new("Properties", rows, &selection, at.bind(drag), at.bind(view), format(), secs(END_SECONDS))
        .playhead(secs(PLAYHEAD_SECONDS))
        .list_width(LIST_WIDTH)
        .show(ui, |ui, key, cell| fill(ui, key, cell, graph));
    StoryOutput::from(out.items)
}

/// A group of properties with their lanes: a stopwatch, a navigator and a reset button beside each name.
#[story(PropertyRows<'static>, covers = [Default])]
fn group_with_properties(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let keys = lane_keys();
    shown(ui, data, &default_rows(&keys), None)
}

/// A list that scrolls.
#[story(PropertyRows<'static>, covers = [])]
fn many(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let keys = lane_keys();
    let rows: Vec<_> = (0..MANY)
        .map(|at| if at % 6 == 0 { group(at, &format!("Effect {}", at / 6 + 1)) } else { property(at, &format!("Parameter {at}"), &keys) })
        .collect();
    shown(ui, data, &rows, None)
}

/// Names longer than their column.
#[story(PropertyRows<'static>, covers = [])]
fn long_text(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let keys = lane_keys();
    let long = "A parameter whose name is far longer than the list column can show at its width";
    let rows = vec![group(1, "An effect whose name is far longer than the list column can show at its width"), property(2, long, &keys)];
    shown(ui, data, &rows, None)
}

/// A row that is off: its controls and lane are disabled and its keys stay out of the group.
#[story(PropertyRows<'static>, covers = [])]
fn disabled_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let keys = lane_keys();
    let rows = vec![group(1, "Motion"), property(2, "Position", &keys), property(3, "Scale", &keys).enabled(false)];
    shown(ui, data, &rows, None)
}

/// A selected group.
#[story(PropertyRows<'static>, covers = [])]
fn selected_group(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let keys = lane_keys();
    let rows = vec![group(1, "Motion").selected(true), property(2, "Position", &keys), property(3, "Scale", &keys)];
    shown(ui, data, &rows, None)
}

/// A detail row under a property holds an inline graph across both columns.
#[story(PropertyRows<'static>, covers = [])]
fn inline_graphs(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let keys = lane_keys();
    let graph = curve();
    let rows = vec![
        group(1, "Opacity"),
        property(2, "Opacity", &keys),
        PropertyRowInfo::new(RowKey::new(3), RowKind::Detail, "Opacity graph").depth(1),
        property(4, "Blend", &keys),
    ];
    shown(ui, data, &rows, Some(&graph))
}

fn collection(ui: &mut Ui, count: u64) -> StoryOutput {
    let rows: Vec<_> = (0..count).map(|index| PropertyRowInfo::new(RowKey::new(index), RowKind::Plain, format!("Property {}", index + 1))).collect();
    let sizes = RowSizes::of(&Env::of(ui).tokens);
    let out = show_rows(ui, &rows, &"Properties".into(), (LIST_WIDTH, None, true), (&vec![None; rows.len()], &vec![0.0; rows.len()]), sizes);
    let acted = out.events.iter().any(|event| matches!(event, craft_ui::contract::CollectionEvent::Item(_, _)));
    let mut facts = StoryOutput::from(out);
    facts.clicked |= acted;
    facts
}

#[story(RowsCollection, covers = [Empty], drive = Drive::Never)]
fn property_collection_empty(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    collection(ui, 0)
}

#[story(RowsCollection, covers = [One], drive = Drive::Never)]
fn property_collection_one(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    collection(ui, 1)
}

#[story(RowsCollection, covers = [Default, Many], drive = Drive::Never)]
fn property_collection_many(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    collection(ui, 4)
}
