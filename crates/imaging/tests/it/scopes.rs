//! The scope panel and its parts: rows per view, the plot's levels and range, the three refresh paths, the clipping
//! buttons, the tone zones and the commands.

use craft_behavior::EditEvent;
use craft_imaging::ui::{
    ChannelColor, ClipWarningStyle, HistogramSet, LevelCodes, LevelFrame, LevelPlot, LevelScale, ScopeCells, ScopeChannel, ScopeTarget, ScopeWords,
    ToneZone, ToneZones, VectorscopeFrame, VectorscopeGraticule, VectorscopePlot, VideoScope, VideoScopeFrame, VideoScopes, ZoneScale, ZoneValues,
    video_scope_cells,
};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::env::{Label, Overrides, with_env};
use craft_ui::style::{Adjust, DataChannel};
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

/// Scopes with nothing to scope (no sequence) say so once, centred in their area, with no cell, caption or per-cell
/// no-data line, where the same scopes without a status letter each empty cell.
#[trial]
fn scopes_with_a_status_show_one_centred_line_in_place_of_their_cells() {
    let words = ScopeWords::default();
    let run = |status: Option<&'static str>| {
        let mut fixture = Fixture::new(move |ui| {
            let frame = VideoScopeFrame::new(LevelScale::percent((0.0, 1.0), LevelCodes::None));
            with_env(
                ui,
                |env| {
                    env.values.set(ScopeCells::Plot);
                },
                |ui| {
                    let scopes = VideoScopes::new("Scopes", &[VideoScope::Parade, VideoScope::VectorscopeYuv], &frame);
                    match status {
                        Some(status) => scopes.status(status),
                        None => scopes,
                    }
                    .show(ui)
                },
            );
        });
        fixture.room(egui::vec2(400.0, 300.0)).settle();
        let area = fixture.by_label("Scopes").expect("scopes").rect;
        let texts: Vec<(String, Rect)> = fixture.texts().iter().map(|run| (run.text.clone(), run.rect)).collect();
        (area, texts)
    };
    let (_, cells) = run(None);
    assert!(cells.iter().filter(|(text, _)| text == words.no_data.as_str()).count() >= 2, "each empty cell says so: {cells:?}");
    let (area, texts) = run(Some("(no sequence)"));
    let lines: Vec<&(String, Rect)> = texts.iter().filter(|(text, _)| !text.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "one line and nothing else: {texts:?}");
    let (text, rect) = lines[0];
    assert_eq!(text, "(no sequence)");
    let middle = Rect::from_center_size(area.center(), area.size() / 3.0);
    assert!(middle.contains(rect.center()), "the line stands in the area's middle: {rect:?} in {area:?}");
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

/// A level plot's grid lines and the parade's channel dividers stand on pixel centres, so each hairline covers one row
/// (or column) of pixels instead of smearing over two at half strength, at any plot height.
#[trial]
fn a_level_plots_grid_lines_stand_on_pixel_centres() {
    for height in [301.0, 317.3] {
        let mut fixture = Fixture::new(move |ui| {
            let counts = [1; 48];
            let frame = LevelFrame::new(&counts, 4, 4, 3, 0);
            LevelPlot::new("Scope", frame, LevelScale::percent((0.0, 1.0), LevelCodes::Bits8)).show(ui);
        });
        fixture.room(vec2(400.3, height)).settle();
        let rect = fixture.by_label(ScopeWords::default().parade.as_str()).expect("parade").rect;
        let mut lines = 0;
        for shape in fixture.frame_shapes().iter() {
            let points: &[egui::Pos2] = match shape {
                Shape::LineSegment { points, .. } => points,
                Shape::Path(path) => &path.points,
                _ => continue,
            };
            let [a, b] = points else { continue };
            let across = (a.y - b.y).abs() < 0.01 && (a.x - b.x).abs() > rect.width() * 0.5;
            let down = (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() > rect.height() * 0.5;
            let at = if across {
                a.y
            } else if down {
                a.x
            } else {
                continue;
            };
            lines += 1;
            assert!(((at - at.floor()) - 0.5).abs() < 0.01, "a grid line at {at} stands between two pixel rows (plot height {height})");
        }
        assert!(lines > 10, "the grid and the dividers are drawn: {lines}");
    }
}

/// The zone values the rig starts from: each zone at its index, in -100 to 100.
fn start_values() -> ZoneValues {
    ZoneValues::new(vec![0.0, 1.0, 2.0, 3.0, 4.0])
}

/// A fixture of the tone zones alone over a 200 by 100 plot at the origin, over values that start at
/// [`start_values`] and stay there, and the edits they report.
fn zone_rig() -> (Fixture, Rc<RefCell<Vec<EditEvent<ZoneValues>>>>) {
    zone_rig_in(|_| {})
}

/// [`zone_rig`] in the scope `scope` makes.
fn zone_rig_in(scope: fn(&mut Overrides)) -> (Fixture, Rc<RefCell<Vec<EditEvent<ZoneValues>>>>) {
    let edits = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&edits);
    let mut fixture = Fixture::new(move |ui| {
        let zones = ToneZone::CAMERA_RAW;
        let scales = zones.map(|_| ZoneScale::new(-100.0..=100.0, 200.0, 1.0, 0.0));
        let texts: Vec<Label> = ["0", "1", "2", "3", "4"].map(Label::from).to_vec();
        let rect = ui.max_rect();
        let out =
            with_env(ui, scope, |ui| ToneZones::new("Tone zones", &zones, &scales, &texts).value(Bind::given(start_values())).show_at(ui, rect));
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

/// The scale numbers a lone histogram cell paints under `cells`.
fn histogram_cell_numbers(cells: ScopeCells) -> Vec<String> {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(cells);
            },
            |ui| {
                let bins: Vec<u32> = (0..256).map(|level| level % 17 + 1).collect();
                let channels = [
                    ScopeChannel::new("red", "Red", ChannelColor::Channel(DataChannel::Red), &bins, true),
                    ScopeChannel::new("green", "Green", ChannelColor::Channel(DataChannel::Green), &bins, true),
                    ScopeChannel::new("blue", "Blue", ChannelColor::Channel(DataChannel::Blue), &bins, true),
                ];
                let set = HistogramSet::new(&channels);
                let frame = VideoScopeFrame::new(LevelScale::percent((0.0, 1.0), LevelCodes::Bits8)).histogram(&set);
                let _ = VideoScopes::new("Scopes", &[VideoScope::Histogram], &frame).show(ui);
            },
        )
    });
    fixture.settle();
    fixture.texts().iter().map(|text| text.text.clone()).filter(|text| text.parse::<u32>().is_ok()).collect()
}

/// An editor's histogram cell (`ScopeCells::Plot`) stands on the level graticule as its waveform does, labelled at
/// both sides (percent at the start, 8-bit codes at the end), as production's histogram is; the framed card keeps the
/// bare histogram.
#[trial]
fn an_editors_histogram_cell_is_labelled_on_the_level_scale_at_both_sides() {
    let plot = histogram_cell_numbers(ScopeCells::Plot);
    assert!(plot.iter().any(|text| text == "100") && plot.iter().any(|text| text == "255"), "both sides labelled: {plot:?}");
    assert!(histogram_cell_numbers(ScopeCells::Framed).is_empty(), "the framed card's histogram has no scale numbers");
}

/// The red-dominant outlines and filled circles a vectorscope paints with `targets`, its cloud empty.
fn vectorscope_reds(targets: Vec<ScopeTarget>) -> (usize, usize) {
    let mut fixture = Fixture::new(move |ui| {
        let counts = [0; 16];
        let frame = VectorscopeFrame::new(&counts, 4, 4, None).targets(&targets);
        VectorscopePlot::new("Vectorscope", &frame).show(ui);
    });
    fixture.settle();
    let red = |c: egui::Color32| c.a() > 0 && c.r() > 120 && c.g() < 90 && c.b() < 90;
    let shapes = fixture.frame_shapes();
    let outlines = shapes
        .iter()
        .filter(|shape| match shape {
            Shape::Rect(rect) => red(rect.stroke.color),
            Shape::Path(path) => path.closed && matches!(path.stroke.color, egui::epaint::ColorMode::Solid(c) if red(c)),
            _ => false,
        })
        .count();
    let dots = shapes.iter().filter(|shape| matches!(shape, Shape::Circle(circle) if red(circle.fill))).count();
    (outlines, dots)
}

/// The stroked rings, the straight lines, the filled dots and the hue letters of an empty vectorscope without targets
/// under `graticule`.
fn graticule_marks(graticule: VectorscopeGraticule) -> (usize, usize, usize, usize) {
    let mut fixture = Fixture::new(move |ui| {
        let counts = [0; 16];
        let frame = VectorscopeFrame::new(&counts, 4, 4, None);
        with_env(
            ui,
            |env| {
                env.values.set(graticule);
            },
            |ui| VectorscopePlot::new("Vectorscope", &frame).show(ui),
        );
    });
    fixture.room(egui::vec2(300.0, 300.0)).settle();
    let shapes = fixture.frame_shapes();
    let rings = shapes.iter().filter(|shape| matches!(shape, Shape::Circle(circle) if circle.stroke.width > 0.0 && circle.radius > 8.0)).count();
    let lines = shapes
        .iter()
        .filter(|shape| matches!(shape, Shape::LineSegment { .. }) || matches!(shape, Shape::Path(path) if !path.closed && path.points.len() == 2))
        .count();
    let dots = shapes.iter().filter(|shape| matches!(shape, Shape::Circle(circle) if circle.fill.a() > 0 && circle.radius < 8.0)).count();
    let letters = fixture.texts().iter().filter(|run| ["R", "Y", "G", "C", "B", "M"].contains(&run.text.as_str())).count();
    (rings, lines, dots, letters)
}

/// A video editor's graticule is the ticked outer ring and a half ring (fewer rings than the image editor's four), its
/// many degree ticks and two axes in place of six spokes, and its hue letters alone, with no spoke dots.
#[trial]
fn the_degrees_graticule_ticks_its_ring_and_writes_its_letters_without_dots() {
    let (rings, spokes, spoke_dots, _) = graticule_marks(VectorscopeGraticule::Rings);
    let (ticked, lines, dots, letters) = graticule_marks(VectorscopeGraticule::Degrees);
    assert!(ticked < rings, "fewer rings: {ticked} against {rings}");
    assert!(lines > spokes, "degree ticks and axes outnumber the spokes: {lines} against {spokes}");
    assert!(spoke_dots > 0 && dots == 0, "no spoke dots ({dots}) where the rings' spokes end in them ({spoke_dots})");
    assert!(letters >= 6, "the hues are lettered: {letters}");
}

/// The hue letters are words: an app that names its hues otherwise (a video editor's "Yl", "Mg", "Cy") overlays them
/// and the plot writes its words in place of the default letters.
#[trial]
fn the_hue_letters_are_the_words_an_app_overlays() {
    use craft_i18n::{Word, WordRows};
    use craft_ui::runtime::env::WordsOverride;
    let mut fixture = Fixture::new(|ui| {
        let counts = [0; 16];
        let frame = VectorscopeFrame::new(&counts, 4, 4, None);
        let rows = WordRows::new()
            .row(Word::keyed("scopes.hueYellow", "Y"), "Yl")
            .row(Word::keyed("scopes.hueCyan", "C"), "Cy")
            .row(Word::keyed("scopes.hueMagenta", "M"), "Mg");
        with_env(
            ui,
            |env| {
                env.values.set(VectorscopeGraticule::Degrees);
                env.words = Some(WordsOverride::Overlay(rows));
            },
            |ui| VectorscopePlot::new("Vectorscope", &frame).show(ui),
        );
    });
    fixture.room(egui::vec2(300.0, 300.0)).settle();
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    for overlaid in ["Yl", "Cy", "Mg"] {
        assert!(texts.iter().any(|text| text == overlaid), "{overlaid} is written: {texts:?}");
    }
    assert!(!texts.iter().any(|text| ["Y", "C", "M"].contains(&text.as_str())), "the default letters give way: {texts:?}");
    assert!(texts.iter().any(|text| text == "R"), "the words not overlaid keep their default: {texts:?}");
}

/// A target's box takes its hue, as production's colour-bar boxes do; with targets the boxes mark the hues, so the
/// spokes end in no dot of their own. Without targets the spokes keep their dots.
#[trial]
fn a_vectorscope_target_box_takes_its_hue_and_stands_for_the_spoke_dot() {
    let (boxes, dots) = vectorscope_reds(vec![ScopeTarget::new(0.0, 0.75, "R", true)]);
    assert!(boxes >= 1, "the red target's box is outlined in red");
    assert_eq!(dots, 0, "no spoke dot beside the target boxes");
    let (boxes, dots) = vectorscope_reds(Vec::new());
    assert_eq!(boxes, 0, "no target, no red box");
    assert!(dots >= 1, "without targets the red spoke ends in its dot");
}

/// Under `ScopeCells::Plot` (FilmCraft's) the scopes stand in one dark field: the area is filled whole, so the gaps
/// between the cells read as part of it, and each cell's edge is stroked over its plot.
#[trial]
fn plot_cells_stand_in_one_dark_field_set_apart_by_their_edges() {
    let mut fixture = Fixture::new(move |ui| {
        let frame = VideoScopeFrame::new(LevelScale::percent((0.0, 1.0), LevelCodes::None));
        with_env(
            ui,
            |env| {
                env.values.set(ScopeCells::Plot);
            },
            |ui| VideoScopes::new("Scopes", &[VideoScope::Parade, VideoScope::VectorscopeYuv], &frame).show(ui),
        );
    });
    fixture.room(egui::vec2(400.0, 300.0)).settle();
    let area = fixture.by_label("Scopes").expect("scopes").rect;
    let shapes = fixture.frame_shapes();
    fn walk<'a>(shapes: &'a [Shape], out: &mut Vec<&'a egui::epaint::RectShape>) {
        for shape in shapes {
            match shape {
                Shape::Vec(inner) => walk(inner, out),
                Shape::Rect(rect) => out.push(rect),
                _ => {}
            }
        }
    }
    let mut rects = Vec::new();
    walk(&shapes, &mut rects);
    let field = rects.iter().find(|rect| rect.fill.a() > 0 && rect.rect.contains_rect(area.shrink(0.5))).expect("one fill covers the area");
    let cells = video_scope_cells(area, 2);
    let edged = rects.iter().filter(|rect| rect.stroke.width > 0.0 && cells.iter().any(|cell| cell.contains_rect(rect.rect))).count();
    assert!(edged >= 2, "each cell's edge is stroked: {edged} over {:?}", field.rect);
}

/// The clipping warnings 30 points higher and wider.
static HIGH_WARNINGS: Adjust<ClipWarningStyle> = Adjust::new("test.high-warnings", |style, _| style.side += 30.0);

/// The zones start under the clipping warnings, also where an app makes those higher.
#[trial]
fn the_tone_zones_start_under_the_warnings_an_app_makes_higher() {
    let top = |scope: fn(&mut Overrides)| zone_rig_in(scope).0.by_label("Shadows").expect("a slider per zone").rect.top();
    let (shared, high) = (
        top(|_| {}),
        top(|scope| {
            scope.adjust(&HIGH_WARNINGS);
        }),
    );
    assert!((high - shared - 30.0).abs() < 0.5, "the zones start at {high} against {shared}");
}

/// A slow drag smaller than slop moves a zone's value by the drag, wherever in the zone it begins; one click leaves the
/// value alone, a slow one included. The second press of a double click resets it, however long it is held.
#[trial]
fn a_slow_small_drag_moves_a_tone_zone_and_a_slow_double_click_resets_it() {
    let (mut fixture, edits) = zone_rig();
    let at = fixture.by_label("Shadows").expect("a slider per zone").center();
    fixture.drag_at(at, vec2(2.0, 0.0)).settle();
    assert!(edits.borrow().is_empty(), "a click changes nothing: {:?}", edits.borrow());
    fixture.advance(1.0).drag_slowly_at(at, vec2(2.0, 0.0)).settle();
    let last = edits.borrow().iter().rev().find_map(|event| event.value().cloned()).expect("the drag reports values");
    assert!(last.0[1] > start_values().0[1], "{last:?}");

    edits.borrow_mut().clear();
    let beside = at + vec2(8.0, 0.0);
    fixture.advance(1.0).drag_slowly_at(beside, egui::Vec2::ZERO).settle();
    assert!(edits.borrow().is_empty(), "a slow click changes nothing: {:?}", edits.borrow());
    fixture.advance(1.0).drag_slowly_at(beside, vec2(2.0, 0.0)).settle();
    let again = edits.borrow().iter().rev().find_map(|event| event.value().cloned()).expect("the drag reports values");
    assert!((again.0[1] - last.0[1]).abs() < 0.01, "the value moves by the drag alone: {again:?} and {last:?}");

    edits.borrow_mut().clear();
    fixture.advance(1.0).click_at(at).drag_slowly_at(at, egui::Vec2::ZERO).settle();
    let sets: Vec<f32> =
        edits.borrow().iter().filter_map(|event| if let EditEvent::Set { after, .. } = event { Some(after.0[1]) } else { None }).collect();
    assert_eq!(sets, [0.0], "one reset of the zone: {:?}", edits.borrow());
}
