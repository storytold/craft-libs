//! The scope panel and its parts: rows per view, the plot's levels and range, the three refresh paths, the clipping
//! buttons, the tone zones and the commands.

use craft_behavior::EditEvent;
use craft_imaging::ui::{
    LevelCodes, LevelFrame, LevelPlot, LevelScale, ScopeWords, ToneZone, ToneZones, VideoScope, VideoScopeFrame, VideoScopes, ZoneScale, ZoneValues,
    video_scope_cells,
};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape, pos2, vec2};
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn a_scope_with_no_data_shows_its_cell_text_and_an_empty_list_shows_no_scopes() {
    let words = ScopeWords::default();
    let mut empty_data = Fixture::new(|ui| {
        let frame = VideoScopeFrame::new(LevelScale::percent((0.0, 1.0), LevelCodes::None));
        VideoScopes::new("Scopes", &[VideoScope::Waveform], &frame).show(ui);
    });
    empty_data.settle();
    assert!(empty_data.by_label(words.no_data.as_str()).is_some());
    let mut no_scopes = Fixture::new(|ui| {
        let frame = VideoScopeFrame::new(LevelScale::percent((0.0, 1.0), LevelCodes::None));
        VideoScopes::new("Scopes", &[], &frame).show(ui);
    });
    no_scopes.settle();
    assert!(no_scopes.by_label(words.no_scopes.as_str()).is_some());
}

#[trial]
fn a_level_plot_maps_its_range_and_is_named_by_its_kind() {
    let words = ScopeWords::default();
    let bottom_line = |range| {
        let mut fixture = Fixture::new(move |ui| {
            let counts = [1; 16];
            let data = LevelFrame::new(&counts, 4, 4, 1, 0);
            LevelPlot::new("Waveform", data, LevelScale::percent(range, LevelCodes::None)).show(ui);
        });
        fixture.settle();
        let rect = fixture.by_label("Waveform").expect("waveform").rect;
        fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| {
                let points: &[egui::Pos2] = match shape {
                    Shape::LineSegment { points, .. } => points,
                    Shape::Path(path) => &path.points,
                    _ => return None,
                };
                let [a, b] = points else { return None };
                ((a.y - b.y).abs() < 0.1 && (a.x - b.x).abs() > rect.width() * 0.5).then_some(a.y)
            })
            .fold(f32::NEG_INFINITY, f32::max)
    };
    assert!(bottom_line((-0.1, 1.1)) < bottom_line((0.0, 1.0)), "the zero line rises above the bottom in the extended range");
    for channels in [1, 3, 4] {
        let mut fixture = Fixture::new(move |ui| {
            let counts = [1; 64];
            let frame = LevelFrame::new(&counts, 4, 4, channels, 0);
            LevelPlot::new("Scope", frame, LevelScale::nits(1000.0)).show(ui);
        });
        fixture.settle();
        let name = if channels == 1 { words.waveform.as_str() } else { words.parade.as_str() };
        let node = fixture.by_label(name).expect("plot kind");
        assert_eq!(fixture.tree().description_of(node.node), Some(words.nits_axis.as_str()));
    }
}

/// The zone values the rig starts from: each zone at its index, in -100 to 100.
fn start_values() -> ZoneValues {
    ZoneValues::new(vec![0.0, 1.0, 2.0, 3.0, 4.0])
}

/// A fixture of the tone zones alone over a 200 by 100 plot at the origin, over values that start at
/// [`start_values`] and stay there, and the edits they report.
fn zone_rig() -> (Fixture, Rc<RefCell<Vec<EditEvent<ZoneValues>>>>) {
    let edits = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&edits);
    let mut fixture = Fixture::new(move |ui| {
        let zones = ToneZone::CAMERA_RAW;
        let scales = zones.map(|_| ZoneScale::new(-100.0..=100.0, 200.0, 1.0, 0.0));
        let texts: Vec<Label> = ["0", "1", "2", "3", "4"].map(Label::from).to_vec();
        let rect = ui.max_rect();
        let out = ToneZones::new("Tone zones", &zones, &scales, &texts).value(Bind::given(start_values())).show_at(ui, rect);
        seen.borrow_mut().extend(out.events);
    });
    fixture.settle();
    (fixture, edits)
}

#[trial]
fn tone_zone_drag_is_one_gesture() {
    let (mut fixture, edits) = zone_rig();
    let zone = fixture.by_label("Shadows").expect("a slider per zone");
    let by = zone.rect.width() * 0.5;
    fixture.drag(&zone, vec2(by, 0.0)).settle();
    let events = edits.borrow();
    let begins = events.iter().filter(|event| matches!(event, EditEvent::Begin { .. } | EditEvent::Set { .. })).count();
    assert_eq!(begins, 1, "one gesture per drag: {events:?}");
    let start = start_values();
    let only_shadows = |values: &ZoneValues| (0..5).all(|at| at == 1 || values.0[at] == start.0[at]);
    assert!(events.iter().filter_map(|event| event.value()).all(only_shadows), "the press locks the zone: {events:?}");
    let last = events.iter().rev().find_map(|event| event.value()).expect("the drag reports values");
    assert!(last.0[1] > start.0[1], "a drag to the right raises Shadows from its value at the press: {events:?}");
}

#[trial]
fn video_scope_cells_stay_nearest_four_by_three_and_inside_the_area() {
    let wide = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 300.0));
    let tall = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 800.0));
    for area in [wide, tall] {
        for n in 0..=8 {
            let cells = video_scope_cells(area, n);
            assert_eq!(cells.len(), n);
            for (index, cell) in cells.iter().enumerate() {
                assert!(area.contains_rect(*cell));
                assert!(cells.iter().skip(index + 1).all(|other| cell.intersect(*other).area() <= 0.0));
            }
        }
    }
    let columns = |cells: &[Rect]| cells.iter().filter(|cell| cell.top() == cells[0].top()).count();
    assert!(columns(&video_scope_cells(wide, 6)) > columns(&video_scope_cells(tall, 6)));
}
